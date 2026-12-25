//! Dry-run update diff analyzer comparing an installed mod folder against a staged update inside
//! [`fablex_install::PlannedModInstall`] before committing.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fablex_install::PlannedModInstall;
use fablex_scene::{ManifestParseOptions, ModManifest};

use crate::config_editor;

/// Detailed dry-run diff between an installed mod and its staged replacement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModUpdateDiff {
    /// Files newly introduced by the update.
    pub added_files: Vec<String>,
    /// Files present in the current install that the update removes.
    pub removed_files: Vec<String>,
    /// Files whose contents changed in the update.
    pub modified_files: Vec<String>,
    /// Added or changed native binaries (`plugins/`, or `.dll`, `.exe` and `.asi` files).
    pub changed_native_files: Vec<String>,
    /// Newly added configuration keys in `config.defaults.toml`.
    pub new_config_keys: Vec<String>,
    /// Newly added required dependencies in `manifest.json`.
    pub added_dependencies: Vec<String>,
    /// Removed required dependencies from `manifest.json`.
    pub removed_dependencies: Vec<String>,
}

impl ModUpdateDiff {
    /// Returns `true` when there are no detected file, config, or dependency differences.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added_files.is_empty()
            && self.removed_files.is_empty()
            && self.modified_files.is_empty()
            && self.new_config_keys.is_empty()
            && self.added_dependencies.is_empty()
            && self.removed_dependencies.is_empty()
    }
}

/// Computes a dry-run diff for an update item in [`fablex_install::InstallPlan`].
///
/// Returns `None` if the mod is a fresh install (`!item.already_installed`).
#[must_use]
pub fn compute_update_diff(item: &PlannedModInstall) -> Option<ModUpdateDiff> {
    if !item.already_installed || !item.target_dir.is_dir() {
        return None;
    }

    let old_files = collect_files(&item.target_dir);
    let new_files = collect_files(&item.staged_dir);

    let mut diff = ModUpdateDiff::default();

    for (rel, new_bytes) in &new_files {
        match old_files.get(rel) {
            None => {
                diff.added_files.push(rel.clone());
                if is_native_path(rel) {
                    diff.changed_native_files.push(rel.clone());
                }
            }
            Some(old_bytes) if old_bytes != new_bytes => {
                diff.modified_files.push(rel.clone());
                if is_native_path(rel) {
                    diff.changed_native_files.push(rel.clone());
                }
            }
            Some(_) => {}
        }
    }

    for rel in old_files.keys() {
        if !new_files.contains_key(rel) {
            diff.removed_files.push(rel.clone());
        }
    }

    // Compare `config.defaults.toml` keys.
    let old_cfg = fs::read_to_string(item.target_dir.join("config.defaults.toml"))
        .map(|s| {
            config_editor::parse_defaults_toml(&s)
                .into_iter()
                .map(|f| f.qualified_key())
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    if let Ok(new_raw) = fs::read_to_string(item.staged_dir.join("config.defaults.toml")) {
        for field in config_editor::parse_defaults_toml(&new_raw) {
            let q = field.qualified_key();
            if !old_cfg.contains(&q) {
                diff.new_config_keys.push(q);
            }
        }
    }

    // Compare required dependencies in `manifest.json`.
    let old_deps: BTreeSet<String> = ModManifest::from_file_with_options(
        &item.target_dir.join("manifest.json"),
        Some(&item.manifest.mod_id),
        &ManifestParseOptions::runtime(),
    )
    .map(|m| m.dependencies.into_keys().collect())
    .unwrap_or_default();
    let new_deps: BTreeSet<String> = item.manifest.dependencies.keys().cloned().collect();

    for dep in &new_deps {
        if !old_deps.contains(dep) {
            diff.added_dependencies.push(dep.clone());
        }
    }
    for dep in &old_deps {
        if !new_deps.contains(dep) {
            diff.removed_dependencies.push(dep.clone());
        }
    }

    Some(diff)
}

fn is_native_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.starts_with("plugins/") || fablex_install::is_program_file(Path::new(rel))
}

fn collect_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk(root, &path, out);
        } else if meta.is_file() {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if rel_str.eq_ignore_ascii_case(".fablex-install.json") {
                continue;
            }
            if let Ok(bytes) = fs::read(&path) {
                out.insert(rel_str, bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_scene::ModTrustLevel;
    use tempfile::TempDir;

    #[test]
    fn computes_file_native_config_and_dependency_diffs() {
        let tmp = TempDir::new().unwrap();
        let old_dir = tmp.path().join("old_mod");
        let new_dir = tmp.path().join("new_mod");
        fs::create_dir_all(old_dir.join("scripts")).unwrap();
        fs::create_dir_all(new_dir.join("scripts")).unwrap();
        fs::create_dir_all(new_dir.join("plugins")).unwrap();

        fs::write(
            old_dir.join("manifest.json"),
            r#"{"schema_version":1,"mod_id":"demo","name":"Demo","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(old_dir.join("scripts/init.lua"), "-- v1").unwrap();
        fs::write(old_dir.join("scripts/old.lua"), "-- removed").unwrap();
        fs::write(old_dir.join("config.defaults.toml"), "speed = 1.0\n").unwrap();

        let new_manifest_json = r#"{"schema_version":1,"mod_id":"demo","name":"Demo","version":"2.0.0","dependencies":{"core_lib":"*"}}"#;
        fs::write(new_dir.join("manifest.json"), new_manifest_json).unwrap();
        fs::write(new_dir.join("scripts/init.lua"), "-- v2").unwrap();
        fs::write(new_dir.join("plugins/hook.dll"), b"MZ").unwrap();
        fs::write(
            new_dir.join("config.defaults.toml"),
            "speed = 1.0\ngod_mode = false\n",
        )
        .unwrap();

        let manifest = ModManifest::from_file_with_options(
            &new_dir.join("manifest.json"),
            Some("demo"),
            &ManifestParseOptions::runtime(),
        )
        .unwrap();

        let item = PlannedModInstall {
            manifest,
            staged_dir: new_dir,
            target_dir: old_dir,
            archive_name: "demo-2.0.zip".to_owned(),
            sha256: "abc".to_owned(),
            trust_level: ModTrustLevel::Native,
            has_native_files: true,
            program_files: Default::default(),
            existing_version: Some("1.0.0".to_owned()),
            already_installed: true,
            existing_has_marker: true,
            source_url: None,
            origin: None,
        };

        let diff = compute_update_diff(&item).unwrap();
        assert!(diff.added_files.contains(&"plugins/hook.dll".to_owned()));
        assert!(diff.removed_files.contains(&"scripts/old.lua".to_owned()));
        assert!(diff.modified_files.contains(&"scripts/init.lua".to_owned()));
        assert_eq!(diff.changed_native_files, vec!["plugins/hook.dll"]);
        assert_eq!(diff.new_config_keys, vec!["god_mode"]);
        assert_eq!(diff.added_dependencies, vec!["core_lib"]);
    }
}
