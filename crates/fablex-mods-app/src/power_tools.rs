//! Offline Power Tools backend:
//! 1. **Downloads Shelf & Local Archive Scanner:** scan `FableExtMods/_downloads/` or any local
//!    folder for FableExt `.zip` archives and classify them as New / Update / Installed.
//! 2. **Save Snapshot & Backup Manager:** create named `.zip` snapshots of co-saves & save folders
//!    with one-click restore.
//! 3. **Security & Mod Integrity Auditor:** inspect Native DLL / Game Memory mods with SHA-256
//!    digests, Windows Mark-of-the-Web (MOTW) status, and file tamper verification.
//! 4. **Mod Scaffolding & Packaging Wizard:** scaffold valid `manifest.json` + Lua + TOML configs
//!    and pack a shareable `.zip`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use fablex_install::{
    count_zip_entries, extract_zip_prefix, peek_zip_manifest_json, utc_rfc3339_now,
    write_zip_entries, ModListEntry,
};
use fablex_scene::{ManifestParseOptions, ModManifest, ModTrustLevel};
use fablex_sdk::validate_mod_id;
use serde::{Deserialize, Serialize};

use crate::updater::{self, Version};

/// Relative directory under `FableExtMods/` storing optional local mod archives.
pub const DOWNLOADS_REL_DIR: &str = "_downloads";

/// Relative directory under `FableExtMods/` storing named save backups.
pub const SAVE_BACKUPS_REL_DIR: &str = "_save_backups";

/// Relative directory under `FableExtMods/` storing packaged mods from the Mod Creator wizard.
pub const EXPORTS_REL_DIR: &str = "_exports";

/// Relative path storing the recorded SHA-256 mod integrity baseline.
pub const INTEGRITY_BASELINE_REL: &str = "_runtime/fmm_integrity.json";

/// Comparison state between a scanned `.zip` archive and currently installed mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadStatus {
    /// Mod is not currently installed.
    New,
    /// Archive ships a strictly newer SemVer version than the installed mod.
    UpdateAvailable {
        /// Currently installed version string.
        installed_version: String,
    },
    /// Archive matches the installed version.
    InstalledSame,
    /// Archive version is older than or uncomparable with the installed version.
    OlderVersion {
        /// Currently installed version string.
        installed_version: String,
    },
}

/// One valid FableExt mod `.zip` archive discovered in a local downloads folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedArchive {
    /// Full path to the `.zip` file.
    pub archive_path: PathBuf,
    /// Archive file name.
    pub file_name: String,
    /// Archive size in bytes.
    pub size_bytes: u64,
    /// Primary `mod_id` read from `manifest.json` inside the archive.
    pub mod_id: String,
    /// Display name read from `manifest.json`.
    pub name: String,
    /// Version string read from `manifest.json`.
    pub version: String,
    /// Status relative to installed mods.
    pub status: DownloadStatus,
}

/// Scans `scan_dir` (non-recursively) for `.zip` archives containing a valid FableExt
/// `manifest.json` without extracting them to disk.
#[must_use]
pub fn scan_downloads_dir(
    scan_dir: &Path,
    installed_versions: &BTreeMap<String, String>,
) -> Vec<ScannedArchive> {
    let Ok(entries) = fs::read_dir(scan_dir) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file()
            || !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            continue;
        }
        let size_bytes = entry.metadata().map_or(0, |m| m.len());
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let Some((mod_id, name, version)) = peek_zip_manifest(&path) else {
            continue;
        };

        let status = match installed_versions.get(&mod_id) {
            None => DownloadStatus::New,
            Some(inst_ver) => match (Version::parse(&version), Version::parse(inst_ver)) {
                (Some(cand), Some(cur)) if cand.is_newer_than(cur) => {
                    DownloadStatus::UpdateAvailable {
                        installed_version: inst_ver.clone(),
                    }
                }
                (Some(cand), Some(cur)) if cand == cur => DownloadStatus::InstalledSame,
                _ if version == *inst_ver => DownloadStatus::InstalledSame,
                _ => DownloadStatus::OlderVersion {
                    installed_version: inst_ver.clone(),
                },
            },
        };

        results.push(ScannedArchive {
            archive_path: path,
            file_name,
            size_bytes,
            mod_id,
            name,
            version,
            status,
        });
    }
    results.sort_by_key(|a| a.file_name.to_ascii_lowercase());
    results
}

fn peek_zip_manifest(zip_path: &Path) -> Option<(String, String, String)> {
    let raw = peek_zip_manifest_json(zip_path)?;
    let mf = ModManifest::from_json_str_with_options(
        &raw,
        None,
        None,
        &ManifestParseOptions::runtime(),
    )
    .ok()?;
    Some((mf.mod_id, mf.name, mf.version))
}

/// Copies a mod `.zip` archive into `FableExtMods/_downloads/` so it can be reinstalled cleanly
/// later without re-downloading.
pub fn copy_archive_to_downloads_shelf(mods_dir: &Path, source_zip: &Path) -> Result<PathBuf, String> {
    if !source_zip.is_file() {
        return Err("Source archive does not exist.".to_owned());
    }
    let dir = mods_dir.join(DOWNLOADS_REL_DIR);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = source_zip
        .file_name()
        .ok_or_else(|| "Invalid archive filename.".to_owned())?;
    let target = dir.join(name);
    if target != source_zip {
        fs::copy(source_zip, &target).map_err(|e| e.to_string())?;
    }
    Ok(target)
}

// -----------------------------------------------------------------------------
// 2. Save Snapshot & Backup Manager
// -----------------------------------------------------------------------------

/// Metadata for one named save backup archive under `FableExtMods/_save_backups/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSnapshotInfo {
    /// Full path to the backup `.zip`.
    pub path: PathBuf,
    /// Archive filename.
    pub file_name: String,
    /// Size in bytes.
    pub size_bytes: u64,
    /// Number of files stored inside the snapshot.
    pub file_count: usize,
}

/// Lists existing save backup `.zip` archives under `FableExtMods/_save_backups/` (newest first).
#[must_use]
pub fn list_save_snapshots(mods_dir: &Path) -> Vec<SaveSnapshotInfo> {
    let dir = mods_dir.join(SAVE_BACKUPS_REL_DIR);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file()
            || !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            continue;
        }
        let size_bytes = entry.metadata().map_or(0, |m| m.len());
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        let file_count = count_zip_entries(&path);
        out.push(SaveSnapshotInfo {
            path,
            file_name,
            size_bytes,
            file_count,
        });
    }
    out.sort_by(|a, b| b.file_name.cmp(&a.file_name));
    out
}

/// Creates a named `.zip` backup snapshot of `FableExtMods/_cosave_vault/` (and optional extra
/// save directory) inside `FableExtMods/_save_backups/`.
pub fn create_save_snapshot(
    mods_dir: &Path,
    label: &str,
    extra_save_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let clean: String = label
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(36)
        .collect();
    let slug = clean.trim_matches('-');
    let slug = if slug.is_empty() { "snapshot" } else { slug };

    let backups_dir = mods_dir.join(SAVE_BACKUPS_REL_DIR);
    fs::create_dir_all(&backups_dir).map_err(|e| e.to_string())?;
    let stamp = utc_rfc3339_now().replace(':', "-");
    let zip_path = backups_dir.join(format!("{stamp}-{slug}.zip"));

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let vault = mods_dir.join("_cosave_vault");
    if vault.is_dir() {
        collect_dir_entries(&vault, "_cosave_vault", &mut entries);
    }
    if let Some(extra) = extra_save_dir {
        if extra.is_dir() {
            collect_dir_entries(extra, "saves", &mut entries);
        }
    }
    if entries.is_empty() {
        return Err(
            "No co-saves in _cosave_vault/ or save files found to snapshot yet.".to_owned(),
        );
    }
    write_zip_entries(&zip_path, &entries).map_err(|e| e.to_string())?;
    Ok(zip_path)
}

/// Restores `_cosave_vault/` entries from a previously created save snapshot `.zip`.
pub fn restore_save_snapshot(mods_dir: &Path, snapshot_zip: &Path) -> Result<usize, String> {
    let vault_root = mods_dir.join("_cosave_vault");
    extract_zip_prefix(snapshot_zip, "_cosave_vault/", &vault_root).map_err(|e| e.to_string())
}

fn collect_dir_entries(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
    const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let entry_name = format!("{prefix}/{name}");
        if meta.is_dir() {
            collect_dir_entries(&path, &entry_name, out);
        } else if meta.is_file() && meta.len() <= MAX_FILE_BYTES {
            if let Ok(bytes) = fs::read(&path) {
                out.push((entry_name, bytes));
            }
        }
    }
}

// -----------------------------------------------------------------------------
// 3. Security & Mod Integrity Auditor
// -----------------------------------------------------------------------------

/// Audit record for one native binary file (`.dll`, `.exe`, `.asi`) inside a mod folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeBinaryAudit {
    /// Relative path inside the mod folder.
    pub rel_path: String,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Streaming SHA-256 hex digest.
    pub sha256: String,
    /// `true` if Windows Mark-of-the-Web (`:Zone.Identifier`) Alternate Data Stream is present.
    pub has_motw: bool,
}

/// Security audit summary for a single installed mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModSecurityAudit {
    /// Mod ID.
    pub mod_id: String,
    /// Display name.
    pub name: String,
    /// Resolved trust tier (`Sandboxed`, `GameMemoryAccess`, or `Native`).
    pub trust_level: ModTrustLevel,
    /// Native binaries discovered inside this mod folder.
    pub native_binaries: Vec<NativeBinaryAudit>,
    /// Total file count inside the mod folder.
    pub total_files: usize,
}

/// Persisted SHA-256 baseline snapshot across all installed mods.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IntegrityBaseline {
    /// Timestamp when the baseline was captured.
    pub recorded_at: String,
    /// Map of `<mod_id>/<rel_path>` -> lowercase SHA-256 hex.
    pub files: BTreeMap<String, String>,
}

/// Result of comparing current installed mod files against a recorded [`IntegrityBaseline`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrityReport {
    /// Timestamp of the baseline being checked.
    pub baseline_timestamp: String,
    /// Count of verified matching files.
    pub verified_ok: usize,
    /// Files whose SHA-256 differs from baseline.
    pub modified: Vec<String>,
    /// Files present in baseline that are now missing.
    pub missing: Vec<String>,
    /// New files not present in baseline.
    pub added: Vec<String>,
}

impl IntegrityReport {
    /// Returns `true` when zero files were modified, missing, or added since baseline.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.modified.is_empty() && self.missing.is_empty() && self.added.is_empty()
    }
}

/// Audits every installed mod for elevated trust levels, native binaries, SHA-256 hashes, and MOTW.
#[must_use]
///
/// Reads every native binary in full; the background scan uses [`audit_installed_mods_with`].
pub fn audit_installed_mods(entries: &[ModListEntry]) -> Vec<ModSecurityAudit> {
    audit_installed_mods_with(entries, &mut updater::sha256_file_hex)
}

/// Like [`audit_installed_mods`], but hashes native binaries with `hash`.
pub fn audit_installed_mods_with(
    entries: &[ModListEntry],
    hash: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> Vec<ModSecurityAudit> {
    let mut audits = Vec::with_capacity(entries.len());
    for entry in entries {
        let mut native_binaries = Vec::new();
        let mut total_files = 0usize;
        collect_mod_security(
            &entry.path,
            &entry.path,
            hash,
            &mut total_files,
            &mut native_binaries,
        );
        native_binaries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        audits.push(ModSecurityAudit {
            mod_id: entry.mod_id.clone(),
            name: entry.name.clone(),
            trust_level: entry.trust_level,
            native_binaries,
            total_files,
        });
    }
    // Rank highest-privilege mods first (`Native`, then `GameMemoryAccess`, then `Sandboxed`).
    audits.sort_by(|a, b| {
        let rank = |t: ModTrustLevel| match t {
            ModTrustLevel::Native => 0u8,
            ModTrustLevel::GameMemoryAccess => 1,
            ModTrustLevel::Sandboxed => 2,
        };
        rank(a.trust_level)
            .cmp(&rank(b.trust_level))
            .then_with(|| a.mod_id.cmp(&b.mod_id))
    });
    audits
}

fn collect_mod_security(
    root: &Path,
    cur: &Path,
    hash: &mut dyn FnMut(&Path) -> io::Result<String>,
    total_files: &mut usize,
    natives: &mut Vec<NativeBinaryAudit>,
) {
    let Ok(rd) = fs::read_dir(cur) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_mod_security(root, &path, hash, total_files, natives);
        } else if meta.is_file() {
            *total_files += 1;
            let lower_ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let is_native = matches!(lower_ext.as_deref(), Some("dll" | "exe" | "asi"));
            if is_native {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let sha256 = hash(&path).unwrap_or_else(|_| "error".to_owned());
                let has_motw = check_has_motw(&path);
                natives.push(NativeBinaryAudit {
                    rel_path: rel,
                    size_bytes: meta.len(),
                    sha256,
                    has_motw,
                });
            }
        }
    }
}

fn check_has_motw(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut ads = path.as_os_str().to_os_string();
        ads.push(":Zone.Identifier");
        fs::metadata(Path::new(&ads)).is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Computes and saves a SHA-256 baseline of every installed mod's files into
/// `FableExtMods/_runtime/fmm_integrity.json`.
pub fn record_integrity_baseline(
    mods_dir: &Path,
    entries: &[ModListEntry],
) -> Result<IntegrityBaseline, String> {
    let files = hash_all_mod_files(entries);
    let baseline = IntegrityBaseline {
        recorded_at: utc_rfc3339_now(),
        files,
    };
    let path = mods_dir.join(INTEGRITY_BASELINE_REL);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(&baseline).map_err(|e| e.to_string())?;
    fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(baseline)
}

/// Verifies every installed mod's files against the previously saved [`IntegrityBaseline`].
pub fn verify_integrity_baseline(
    mods_dir: &Path,
    entries: &[ModListEntry],
) -> Result<IntegrityReport, String> {
    let path = mods_dir.join(INTEGRITY_BASELINE_REL);
    let raw = fs::read_to_string(&path)
        .map_err(|_| "No integrity baseline recorded yet. Click 'Record baseline' first.".to_owned())?;
    let baseline: IntegrityBaseline =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid baseline JSON: {e}"))?;
    let current = hash_all_mod_files(entries);

    let mut verified_ok = 0usize;
    let mut modified = Vec::new();
    let mut missing = Vec::new();
    let mut added = Vec::new();

    for (k, expected_hash) in &baseline.files {
        match current.get(k) {
            Some(actual) if actual == expected_hash => verified_ok += 1,
            Some(_) => modified.push(k.clone()),
            None => missing.push(k.clone()),
        }
    }
    for k in current.keys() {
        if !baseline.files.contains_key(k) {
            added.push(k.clone());
        }
    }

    Ok(IntegrityReport {
        baseline_timestamp: baseline.recorded_at,
        verified_ok,
        modified,
        missing,
        added,
    })
}

fn hash_all_mod_files(entries: &[ModListEntry]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for entry in entries {
        collect_file_hashes(&entry.mod_id, &entry.path, &entry.path, &mut out);
    }
    out
}

fn collect_file_hashes(
    mod_id: &str,
    root: &Path,
    cur: &Path,
    out: &mut BTreeMap<String, String>,
) {
    let Ok(rd) = fs::read_dir(cur) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_file_hashes(mod_id, root, &path, out);
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if let Ok(hash) = updater::sha256_file_hex(&path) {
                out.insert(format!("{mod_id}/{rel}"), hash);
            }
        }
    }
}

// -----------------------------------------------------------------------------
// 4. Mod Scaffolding & Packaging Wizard ("Create / Pack Mod")
// -----------------------------------------------------------------------------

/// Inputs for the offline Mod Scaffolding & Packaging Wizard.
#[derive(Debug, Clone)]
pub struct ScaffoldModRequest {
    /// Lowercase `mod_id` slug (validated via `fablex_sdk::validate_mod_id`).
    pub mod_id: String,
    /// Human-readable display name.
    pub name: String,
    /// Initial SemVer version (e.g. `"0.1.0"`).
    pub version: String,
    /// Mod author.
    pub author: String,
    /// Short description.
    pub description: String,
    /// Whether to include a starter `scripts/init.lua`.
    pub include_lua: bool,
    /// Whether to include a starter `config.defaults.toml`.
    pub include_config: bool,
    /// Whether to also install the scaffolded mod directly into `FableExtMods/<mod_id>/`.
    pub install_into_library: bool,
}

/// Output paths produced by [`scaffold_and_pack_mod`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaffoldModResult {
    /// Path to the shareable packaged `.zip` under `FableExtMods/_exports/`.
    pub zip_path: PathBuf,
    /// Optional installed folder path under `FableExtMods/<mod_id>/`.
    pub installed_dir: Option<PathBuf>,
}

/// Scaffolds a valid FableExt mod, validates its manifest with `fablex-scene`, packs a shareable
/// `.zip` into `FableExtMods/_exports/`, and optionally installs it directly into `FableExtMods/`.
pub fn scaffold_and_pack_mod(
    mods_dir: &Path,
    req: &ScaffoldModRequest,
) -> Result<ScaffoldModResult, String> {
    let mod_id = req.mod_id.trim();
    validate_mod_id(mod_id).map_err(|e| format!("Invalid mod_id '{mod_id}': {e}"))?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err("Enter a display name for the mod.".to_owned());
    }
    let version = req.version.trim();
    if Version::parse(version).is_none() {
        return Err("Enter a valid SemVer version like 0.1.0 or 1.0.0.".to_owned());
    }
    let author = req.author.trim();
    let description = req.description.trim();

    let mut manifest_obj = serde_json::json!({
        "schema_version": 1,
        "mod_id": mod_id,
        "name": name,
        "version": version,
    });
    if !author.is_empty() {
        manifest_obj["author"] = serde_json::Value::String(author.to_owned());
    }
    if !description.is_empty() {
        manifest_obj["description"] = serde_json::Value::String(description.to_owned());
    }
    let manifest_json = format!(
        "{}\n",
        serde_json::to_string_pretty(&manifest_obj).map_err(|e| e.to_string())?
    );

    // Validate generated manifest strictly against fablex-scene runtime rules.
    ModManifest::from_json_str_with_options(
        &manifest_json,
        Some(mod_id),
        None,
        &ManifestParseOptions::runtime(),
    )
    .map_err(|diag| format!("Manifest validation failed ({}): {}", diag.code, diag.what))?;

    let lua_src = format!(
        "-- {name} ({mod_id}) v{version}\n-- Sandboxed FableExt Lua 5.4 entry script.\n\nlocal mod = ...\n\nreturn {{\n    on_init = function()\n        -- Called when FableExt initializes this mod.\n    end,\n}}\n"
    );
    let config_src = format!(
        "# Default settings for {name}\n# Players can customize these visually in Fable Mod Manager.\n\nenabled_feature = true\nmultiplier = 1.0\n"
    );

    // Pack shareable ZIP under FableExtMods/_exports/
    let exports_dir = mods_dir.join(EXPORTS_REL_DIR);
    let zip_path = exports_dir.join(format!("{mod_id}-v{version}.zip"));
    let mut entries = vec![(
        format!("{mod_id}/manifest.json"),
        manifest_json.into_bytes(),
    )];
    if req.include_lua {
        entries.push((format!("{mod_id}/scripts/init.lua"), lua_src.into_bytes()));
    }
    if req.include_config {
        entries.push((
            format!("{mod_id}/config.defaults.toml"),
            config_src.into_bytes(),
        ));
    }
    write_zip_entries(&zip_path, &entries).map_err(|e| e.to_string())?;

    let installed_dir = if req.install_into_library {
        let plan = fablex_install::prepare_install(
            mods_dir,
            &zip_path,
            &fablex_install::ArchiveLimits::default(),
        )
        .map_err(|e| e.to_string())?;
        fablex_install::commit_install(plan, fablex_install::CommitOptions::default())
            .map_err(|e| e.to_string())?;
        Some(mods_dir.join(mod_id))
    } else {
        None
    };

    Ok(ScaffoldModResult {
        zip_path,
        installed_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn scaffolds_packs_scans_downloads_and_audits_integrity() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();

        // 1. Scaffold & pack + install a brand-new mod.
        let res = scaffold_and_pack_mod(
            &mods_dir,
            &ScaffoldModRequest {
                mod_id: "albion_tweaks".to_owned(),
                name: "Albion Tweaks".to_owned(),
                version: "1.0.0".to_owned(),
                author: "Hero".to_owned(),
                description: "Starter tweak mod".to_owned(),
                include_lua: true,
                include_config: true,
                install_into_library: true,
            },
        )
        .unwrap();
        assert!(res.zip_path.is_file());
        assert!(mods_dir.join("albion_tweaks/scripts/init.lua").is_file());

        // 2. Copy packaged zip to Downloads shelf & scan -> classifies InstalledSame.
        copy_archive_to_downloads_shelf(&mods_dir, &res.zip_path).unwrap();
        let mut installed = BTreeMap::new();
        installed.insert("albion_tweaks".to_owned(), "1.0.0".to_owned());
        let scanned = scan_downloads_dir(&mods_dir.join(DOWNLOADS_REL_DIR), &installed);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].status, DownloadStatus::InstalledSame);

        // If installed version were 0.9.0, scanner flags UpdateAvailable!
        installed.insert("albion_tweaks".to_owned(), "0.9.0".to_owned());
        let scanned_upd = scan_downloads_dir(&mods_dir.join(DOWNLOADS_REL_DIR), &installed);
        assert_eq!(
            scanned_upd[0].status,
            DownloadStatus::UpdateAvailable {
                installed_version: "0.9.0".to_owned()
            }
        );

        // 3. Integrity baseline records clean, then detects tampering!
        let rep = fablex_install::list_mods(&mods_dir).unwrap();
        record_integrity_baseline(&mods_dir, &rep.mods).unwrap();
        let clean = verify_integrity_baseline(&mods_dir, &rep.mods).unwrap();
        assert!(clean.is_clean());
        assert!(clean.verified_ok >= 3);

        fs::write(mods_dir.join("albion_tweaks/scripts/init.lua"), "-- tampered\n").unwrap();
        let tampered = verify_integrity_baseline(&mods_dir, &rep.mods).unwrap();
        assert!(!tampered.is_clean());
        assert_eq!(
            tampered.modified,
            vec!["albion_tweaks/scripts/init.lua".to_owned()]
        );

        // 4. Save snapshot creates & restores co-save vault cleanly!
        let vault = mods_dir.join("_cosave_vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(vault.join("slot1.fxcs"), b"save-v1").unwrap();
        let snap_zip = create_save_snapshot(&mods_dir, "Before Boss", None).unwrap();
        assert_eq!(list_save_snapshots(&mods_dir).len(), 1);

        fs::write(vault.join("slot1.fxcs"), b"corrupted").unwrap();
        let restored_n = restore_save_snapshot(&mods_dir, &snap_zip).unwrap();
        assert_eq!(restored_n, 1);
        assert_eq!(fs::read(vault.join("slot1.fxcs")).unwrap(), b"save-v1");
    }
}
