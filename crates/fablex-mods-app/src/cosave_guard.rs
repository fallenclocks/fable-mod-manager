//! Save-Game & Co-Save Dependency Guard (`FableExtMods/_cosave_vault` and standalone `.fxcs`
//! co-save inspection) backed by `fablex_sdk::CoSaveStore`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use fablex_install::{
    list_mods, load_mods_state, save_mods_state, ModsState, MODS_STATE_SCHEMA_VERSION,
};
use fablex_sdk::CoSaveStore;

/// Readiness of one mod referenced inside a co-save snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveModStatus {
    /// Installed and currently enabled.
    Ready,
    /// Installed locally, but currently switched OFF in `disabled_mods.toml`.
    Disabled,
    /// Referenced by the co-save, but not currently installed in `FableExtMods/`.
    Missing,
}

/// Summary of one mod referenced by a co-save file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveModReference {
    /// Mod identifier stored in the co-save ledger/entries.
    pub mod_id: String,
    /// Co-save schema version recorded for this mod (0 if unrecorded).
    pub schema_version: u32,
    /// Whether this mod's data was parked in the co-save.
    pub parked: bool,
    /// Current local status in the player's `FableExtMods/` folder.
    pub status: SaveModStatus,
}

/// Inspection report for one `.fxcs` co-save file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoSaveReport {
    /// Path to the `.fxcs` file.
    pub path: PathBuf,
    /// Display filename.
    pub file_name: String,
    /// Co-save checkpoint number.
    pub checkpoint: u64,
    /// Lineage identifier (32-char hex).
    pub lineage: String,
    /// Referenced mods and their current local status.
    pub mods: Vec<SaveModReference>,
}

impl CoSaveReport {
    /// Number of referenced mods that are currently switched OFF locally.
    #[must_use]
    pub fn disabled_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.status == SaveModStatus::Disabled)
            .count()
    }

    /// Number of referenced mods that are not installed locally.
    #[must_use]
    pub fn missing_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.status == SaveModStatus::Missing)
            .count()
    }

    /// Returns `true` when every mod referenced by this save is installed and switched ON.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.disabled_count() == 0 && self.missing_count() == 0
    }
}

/// Scans `FableExtMods/_cosave_vault/` for `.fxcs` co-save snapshots and compares them against the
/// currently installed & enabled mod list.
#[must_use]
pub fn scan_cosave_vault(mods_dir: &Path) -> Vec<CoSaveReport> {
    let vault = mods_dir.join("_cosave_vault");
    if !vault.is_dir() {
        return Vec::new();
    }
    let mut files = Vec::new();
    collect_fxcs(&vault, &mut files);
    files.sort();

    files
        .into_iter()
        .filter_map(|p| inspect_cosave_file(mods_dir, &p).ok())
        .collect()
}

/// Inspects a single `.fxcs` co-save file against `mods_dir`.
pub fn inspect_cosave_file(mods_dir: &Path, cosave_path: &Path) -> Result<CoSaveReport, String> {
    let header = CoSaveStore::read_header_from_file(cosave_path)
        .map_err(|e| format!("Could not read co-save header '{}': {e}", cosave_path.display()))?;
    let store = CoSaveStore::load_from_file(cosave_path)
        .map_err(|e| format!("Could not load co-save '{}': {e}", cosave_path.display()))?;

    let installed: BTreeSet<String> = list_mods(mods_dir)
        .map(|rep| rep.mods.into_iter().map(|m| m.mod_id).collect())
        .unwrap_or_default();
    let (mods_state, _) = load_mods_state(mods_dir);

    let mut all_mods: BTreeSet<String> = store.mods_with_data();
    all_mods.extend(store.mod_ledger().keys().cloned());

    let mut refs = Vec::with_capacity(all_mods.len());
    for mod_id in all_mods {
        let ledger = store.mod_ledger().get(&mod_id).copied().unwrap_or_default();
        let status = if !installed.contains(&mod_id) {
            SaveModStatus::Missing
        } else if mods_state.off.contains(&mod_id) {
            SaveModStatus::Disabled
        } else {
            SaveModStatus::Ready
        };
        refs.push(SaveModReference {
            mod_id,
            schema_version: ledger.schema_version,
            parked: ledger.parked,
            status,
        });
    }

    let file_name = cosave_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("cosave.fxcs")
        .to_owned();

    Ok(CoSaveReport {
        path: cosave_path.to_path_buf(),
        file_name,
        checkpoint: header.checkpoint,
        lineage: format!("{:032x}", header.lineage),
        mods: refs,
    })
}

/// Restores the switches required by `report` (enabling all installed referenced mods, and
/// optionally switching off extra installed mods not in the save), returning the previous
/// [`ModsState`] for one-click undo.
pub fn restore_save_loadout(
    mods_dir: &Path,
    report: &CoSaveReport,
    disable_extra_mods: bool,
) -> Result<(ModsState, usize), String> {
    let (previous, _) = load_mods_state(mods_dir);
    let mut next_off = previous.off.clone();

    let referenced: BTreeSet<&str> = report.mods.iter().map(|m| m.mod_id.as_str()).collect();
    let mut changed = 0usize;

    for m in &report.mods {
        if m.status == SaveModStatus::Disabled && next_off.remove(&m.mod_id) {
            changed += 1;
        }
    }

    if disable_extra_mods {
        if let Ok(inv) = list_mods(mods_dir) {
            for entry in inv.mods {
                if !referenced.contains(entry.mod_id.as_str()) && next_off.insert(entry.mod_id) {
                    changed += 1;
                }
            }
        }
    }

    let next_state = ModsState {
        schema_version: MODS_STATE_SCHEMA_VERSION,
        off: next_off,
    };
    save_mods_state(mods_dir, &next_state).map_err(|e| e.to_string())?;
    Ok((previous, changed))
}

fn collect_fxcs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_fxcs(&p, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("fxcs"))
        {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_install::set_mod_enabled;
    use tempfile::TempDir;

    #[test]
    fn inspects_cosave_dependencies_and_restores_disabled_mods() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        for id in ["mod_alpha", "mod_extra"] {
            let dir = mods_dir.join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("manifest.json"),
                format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0"}}"#),
            )
            .unwrap();
        }
        set_mod_enabled(&mods_dir, "mod_alpha", false).unwrap();

        let vault = mods_dir.join("_cosave_vault");
        fs::create_dir_all(&vault).unwrap();
        let fxcs = vault.join("slot1.fxcs");
        let mut store = CoSaveStore::new();
        store.set_mod_schema_version("mod_alpha", 1).unwrap();
        store.set_mod_schema_version("mod_missing", 1).unwrap();
        store.save_to_file(&fxcs).unwrap();

        let reports = scan_cosave_vault(&mods_dir);
        assert_eq!(reports.len(), 1);
        let rep = &reports[0];
        assert_eq!(rep.disabled_count(), 1);
        assert_eq!(rep.missing_count(), 1);

        let (prev, changed) = restore_save_loadout(&mods_dir, rep, true).unwrap();
        assert!(prev.off.contains("mod_alpha"));
        assert_eq!(changed, 2);

        let (after, _) = load_mods_state(&mods_dir);
        assert!(!after.off.contains("mod_alpha"));
        assert!(after.off.contains("mod_extra"));
    }
}
