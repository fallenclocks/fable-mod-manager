//! Per-file conflict and override analyzer plus reversible file hiding (`*.fmm-hidden`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

/// Suffix appended when hiding a single conflicting file without deleting it.
pub const HIDDEN_SUFFIX: &str = ".fmm-hidden";

const IGNORED_ROOT_FILES: &[&str] = &[
    "manifest.json",
    ".fablex-install.json",
    "config.defaults.toml",
    ".luarc.json",
    "readme.md",
    "readme.txt",
    "license",
    "license.txt",
    "license.md",
];

/// A single relative file discovered inside a mod folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModFileEntry {
    /// Forward-slash relative path inside the mod folder (without `.fmm-hidden` suffix when hidden).
    pub rel_path: String,
    /// `true` if the file is currently hidden (`*.fmm-hidden`).
    pub hidden: bool,
    /// File size in bytes.
    pub size_bytes: u64,
}

/// One relative file path contested by two or more enabled mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileConflict {
    /// Display relative path (normalized forward slashes).
    pub rel_path: String,
    /// Mod ID that wins under the effective load order (highest priority / loads last).
    pub winner: String,
    /// All enabled mod IDs providing this file, in ascending priority order.
    pub participants: Vec<String>,
}

/// Per-mod conflict & file inventory summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModConflictSummary {
    /// Distinct lower-priority mods that this mod overrides on at least one file.
    pub overrides_mods: BTreeSet<String>,
    /// Distinct higher-priority mods that override this mod on at least one file.
    pub overridden_by_mods: BTreeSet<String>,
    /// All contested files involving this mod.
    pub conflicts: Vec<FileConflict>,
    /// All non-metadata files (including hidden `*.fmm-hidden` files) inside this mod folder.
    pub files: Vec<ModFileEntry>,
}

/// Complete conflict analysis across a mod library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConflictReport {
    /// Per-mod conflict summaries keyed by `mod_id`.
    pub per_mod: BTreeMap<String, ModConflictSummary>,
    /// Global list of contested relative files across enabled mods.
    pub all_conflicts: Vec<FileConflict>,
}

/// Input descriptor for one installed mod in ascending priority order (later overrides earlier).
#[derive(Debug, Clone)]
pub struct ConflictScanMod {
    /// Mod identifier.
    pub mod_id: String,
    /// Directory path (`FableExtMods/<mod_id>`).
    pub path: PathBuf,
    /// Whether this mod is currently enabled (disabled mods are excluded from active collisions).
    pub enabled: bool,
}

/// Scans `mods` (ordered in ascending priority: later wins) and computes per-file collisions.
#[must_use]
pub fn analyze_conflicts(mods: &[ConflictScanMod]) -> ConflictReport {
    analyze_file_lists(
        mods.iter()
            .map(|item| (item.mod_id.clone(), item.enabled, collect_mod_files(&item.path))),
    )
}

/// Like [`analyze_conflicts`], for `(mod_id, enabled, files)` lists that were already collected.
pub(crate) fn analyze_file_lists(
    mods: impl IntoIterator<Item = (String, bool, Vec<ModFileEntry>)>,
) -> ConflictReport {
    let mut report = ConflictReport::default();
    // Map: normalized lowercase rel_path -> (display_rel_path, Vec<mod_id in ascending priority>)
    let mut active_owners: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();

    for (mod_id, enabled, files) in mods {
        if enabled {
            for entry in &files {
                if entry.hidden || is_mod_private_path(&entry.rel_path) {
                    continue;
                }
                let key = entry.rel_path.to_ascii_lowercase();
                let slot = active_owners
                    .entry(key)
                    .or_insert_with(|| (entry.rel_path.clone(), Vec::new()));
                if !slot.1.iter().any(|m| m == &mod_id) {
                    slot.1.push(mod_id.clone());
                }
            }
        }
        report.per_mod.insert(
            mod_id,
            ModConflictSummary {
                files,
                ..ModConflictSummary::default()
            },
        );
    }

    for (_, (display_path, participants)) in active_owners {
        if participants.len() < 2 {
            continue;
        }
        let winner = participants.last().cloned().unwrap_or_default();
        let conflict = FileConflict {
            rel_path: display_path,
            winner: winner.clone(),
            participants: participants.clone(),
        };
        for (idx, mod_id) in participants.iter().enumerate() {
            if let Some(summary) = report.per_mod.get_mut(mod_id) {
                for other in &participants[..idx] {
                    summary.overrides_mods.insert(other.clone());
                }
                for other in &participants[idx + 1..] {
                    summary.overridden_by_mods.insert(other.clone());
                }
                summary.conflicts.push(conflict.clone());
            }
        }
        report.all_conflicts.push(conflict);
    }

    report
}

/// Collects all regular content files (and hidden `*.fmm-hidden` files) under `mod_dir`.
#[must_use]
pub fn collect_mod_files(mod_dir: &Path) -> Vec<ModFileEntry> {
    let mut out = Vec::new();
    if !mod_dir.is_dir() {
        return out;
    }
    walk_dir(mod_dir, mod_dir, &mut out);
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path).then(a.hidden.cmp(&b.hidden)));
    out
}

/// Hides a single file inside `mod_dir` by renaming `rel_path` -> `<rel_path>.fmm-hidden`.
pub fn hide_mod_file(mod_dir: &Path, rel_path: &str) -> io::Result<PathBuf> {
    let target = resolve_safe_relative(mod_dir, rel_path)?;
    reject_reparse(&target)?;
    if !target.is_file() {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            format!("File not found: {}", target.display()),
        ));
    }
    let hidden_path = append_hidden_suffix(&target);
    if hidden_path.exists() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!("Hidden backup already exists: {}", hidden_path.display()),
        ));
    }
    fs::rename(&target, &hidden_path)?;
    Ok(hidden_path)
}

/// Restores a previously hidden file (`<rel_path>.fmm-hidden` -> `rel_path`).
pub fn restore_mod_file(mod_dir: &Path, rel_path: &str) -> io::Result<PathBuf> {
    let live_path = resolve_safe_relative(mod_dir, rel_path)?;
    let hidden_path = append_hidden_suffix(&live_path);
    reject_reparse(&hidden_path)?;
    if !hidden_path.is_file() {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            format!("Hidden file not found: {}", hidden_path.display()),
        ));
    }
    if live_path.exists() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!("Cannot restore: {} already exists.", live_path.display()),
        ));
    }
    fs::rename(&hidden_path, &live_path)?;
    Ok(live_path)
}

fn is_mod_private_path(rel_path: &str) -> bool {
    // Only `assets/` replaces files that mods share. FableExt reads patches, scripts, plugins and
    // settings from each mod's own folder, so the same name in two mods means nothing there.
    !rel_path.get(..7).is_some_and(|start| start.eq_ignore_ascii_case("assets/"))
}

fn append_hidden_suffix(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(HIDDEN_SUFFIX);
    PathBuf::from(os)
}

fn resolve_safe_relative(root: &Path, rel_path: &str) -> io::Result<PathBuf> {
    let rel = Path::new(rel_path);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("Invalid relative mod file path: {rel_path}"),
        ));
    }
    Ok(root.join(rel))
}

fn reject_reparse(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = meta.is_symlink();
    if linked {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("Refusing to modify linked path: {}", path.display()),
        ));
    }
    Ok(())
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<ModFileEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // On Windows this comes with the listing, without opening each file.
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        #[cfg(windows)]
        let linked = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let linked = meta.is_symlink();
        if linked {
            continue;
        }
        if meta.is_dir() {
            walk_dir(root, &path, out);
        } else if meta.is_file() {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let lower = rel_str.to_ascii_lowercase();
            if IGNORED_ROOT_FILES.contains(&lower.as_str()) {
                continue;
            }
            if let Some(stripped) = rel_str.strip_suffix(HIDDEN_SUFFIX) {
                out.push(ModFileEntry {
                    rel_path: stripped.to_owned(),
                    hidden: true,
                    size_bytes: meta.len(),
                });
            } else {
                out.push(ModFileEntry {
                    rel_path: rel_str,
                    hidden: false,
                    size_bytes: meta.len(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "fmm-conf-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn detects_case_insensitive_file_conflicts_and_hides_restores_safely() {
        let scratch = Scratch::new();
        let mod_a = scratch.0.join("mod_a");
        let mod_b = scratch.0.join("mod_b");
        fs::create_dir_all(mod_a.join("assets/textures")).unwrap();
        fs::create_dir_all(mod_b.join("assets/Textures")).unwrap();
        fs::write(mod_a.join("manifest.json"), "{}").unwrap();
        fs::write(mod_b.join("manifest.json"), "{}").unwrap();
        fs::write(mod_a.join("assets/textures/hero.dds"), b"a").unwrap();
        fs::write(mod_b.join("assets/Textures/Hero.dds"), b"b").unwrap();

        // These belong to each mod alone, so they are no conflict.
        for dir in [&mod_a, &mod_b] {
            fs::create_dir_all(dir.join("patches")).unwrap();
            fs::write(dir.join("patches/main.patch.json"), "{}").unwrap();
            fs::write(dir.join("config.ui.toml"), "").unwrap();
        }

        let mods = vec![
            ConflictScanMod {
                mod_id: "mod_a".to_owned(),
                path: mod_a.clone(),
                enabled: true,
            },
            ConflictScanMod {
                mod_id: "mod_b".to_owned(),
                path: mod_b.clone(),
                enabled: true,
            },
        ];

        let report = analyze_conflicts(&mods);
        assert_eq!(report.all_conflicts.len(), 1);
        assert_eq!(report.all_conflicts[0].winner, "mod_b");
        assert!(report.per_mod["mod_a"].overridden_by_mods.contains("mod_b"));
        assert!(report.per_mod["mod_b"].overrides_mods.contains("mod_a"));

        // Hide mod_b's copy -> conflict vanishes!
        hide_mod_file(&mod_b, "assets/Textures/Hero.dds").unwrap();
        let after_hide = analyze_conflicts(&mods);
        assert!(after_hide.all_conflicts.is_empty());
        assert!(after_hide.per_mod["mod_b"].files.iter().any(|f| f.hidden));

        // Restore mod_b's copy -> conflict returns!
        restore_mod_file(&mod_b, "assets/Textures/Hero.dds").unwrap();
        let after_restore = analyze_conflicts(&mods);
        assert_eq!(after_restore.all_conflicts.len(), 1);
    }
}
