//! Clean Vanilla Restore ("Nuclear Unmount") and one-click Re-mount Modded Setup.
//!
//! Guarantees a clean vanilla game state before or after official *Fable* patches without
//! deleting any installed mod folders or `_config/<mod_id>.toml` user settings.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use fablex_install::{
    clear_load_order, is_game_running, load_mods_state, save_mods_state, ModsState, INCOMING_DIR,
    MODS_STATE_SCHEMA_VERSION,
};
use fablex_scene::LoadOrderFile;
use serde::{Deserialize, Serialize};

use crate::bisector;
use crate::config_editor::atomic_write_text;
use crate::launcher::{self, LaunchMode};

const SNAPSHOT_REL: &str = "_runtime/fmm-vanilla-restore.json";

/// Saved snapshot enabling one-click re-mount after a Clean Vanilla Restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VanillaRestoreSnapshot {
    /// Whether `version.dll` was parked into `version.dll.fmm-disabled`.
    pub parked_proxy: bool,
    /// Player `disabled_mods.toml` state prior to unmount.
    pub previous_mods_state: ModsState,
    /// Raw `fablex_load_order.json` text prior to unmount, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_load_order_json: Option<String>,
    /// F10 exclusions from snapshots saved when they were a separate list. Only read, so that
    /// such a snapshot still restores in full.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub previous_f10_disabled: BTreeSet<String>,
}

/// Summary of cleanup actions performed by [`clean_vanilla_restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VanillaRestoreOutcome {
    /// Whether `version.dll` was parked as `version.dll.fmm-disabled`.
    pub parked_proxy: bool,
    /// Whether an active `fablex_load_order.json` was temporarily cleared.
    pub cleared_load_order: bool,
    /// Whether an active Crash Bisector state was cleared.
    pub cleared_bisect_state: bool,
    /// Number of stale `_incoming/` staging entries removed.
    pub cleaned_staging_entries: usize,
}

/// Path to `FableExtMods/_runtime/fmm-vanilla-restore.json`.
#[must_use]
pub fn snapshot_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join(SNAPSHOT_REL)
}

/// Returns `true` if a Clean Vanilla Restore snapshot is currently active and ready to re-mount.
#[must_use]
pub fn is_unmounted(mods_dir: &Path) -> bool {
    snapshot_path(mods_dir).is_file()
}

/// Snapshots the current modded setup and cleanly unmounts the game to a guaranteed vanilla state
/// without deleting any installed mods or mod configs.
pub fn clean_vanilla_restore(
    game_dir: &Path,
    mods_dir: &Path,
) -> Result<VanillaRestoreOutcome, String> {
    if is_game_running(mods_dir) {
        return Err("Close Fable before running Clean Vanilla Restore.".to_owned());
    }

    let (previous_mods_state, _) = load_mods_state(mods_dir);
    let lo_path = mods_dir.join("fablex_load_order.json");
    let previous_load_order_json = fs::read_to_string(&lo_path).ok();

    let parked_proxy = launcher::prepare_launch_mode(game_dir, LaunchMode::Vanilla)
        .map_err(|e| format!("Could not park version.dll: {e}"))?;

    // Save snapshot (preserve existing snapshot if already unmounted so we never lose original state).
    let snap_file = snapshot_path(mods_dir);
    if !snap_file.is_file() {
        let snapshot = VanillaRestoreSnapshot {
            parked_proxy: parked_proxy || launcher::is_vanilla_bypassed(game_dir),
            previous_mods_state,
            previous_load_order_json,
            previous_f10_disabled: BTreeSet::new(),
        };
        let json = serde_json::to_string_pretty(&snapshot).map_err(|e| e.to_string())?;
        atomic_write_text(&snap_file, &format!("{json}\n"))
            .map_err(|e| format!("Could not save restore snapshot: {e}"))?;
    }

    let cleared_load_order = clear_load_order(mods_dir).map_err(|e| e.to_string())?;

    let bisect_file = bisector::bisect_state_path(mods_dir);
    let cleared_bisect_state = if bisect_file.is_file() {
        fs::remove_file(&bisect_file).is_ok()
    } else {
        false
    };

    // Clean stale staging leftovers under `_incoming/` safely (skipping reparse points).
    let mut cleaned_staging_entries = 0usize;
    let incoming = mods_dir.join(INCOMING_DIR);
    if incoming.is_dir() && !is_reparse(&incoming) {
        if let Ok(entries) = fs::read_dir(&incoming) {
            for entry in entries.flatten() {
                let p = entry.path();
                if is_reparse(&p) {
                    continue;
                }
                let ok = if p.is_dir() {
                    fs::remove_dir_all(&p).is_ok()
                } else {
                    fs::remove_file(&p).is_ok()
                };
                if ok {
                    cleaned_staging_entries += 1;
                }
            }
        }
    }

    Ok(VanillaRestoreOutcome {
        parked_proxy,
        cleared_load_order,
        cleared_bisect_state,
        cleaned_staging_entries,
    })
}

/// Restores `version.dll`, mod switches, and load order from the saved Clean
/// Vanilla Restore snapshot in one click.
pub fn remount_modded_setup(game_dir: &Path, mods_dir: &Path) -> Result<(), String> {
    if is_game_running(mods_dir) {
        return Err("Close Fable before re-mounting your modded setup.".to_owned());
    }

    let snap_file = snapshot_path(mods_dir);
    let raw = fs::read_to_string(&snap_file)
        .map_err(|e| format!("Could not read vanilla restore snapshot: {e}"))?;
    let snapshot: VanillaRestoreSnapshot =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid restore snapshot: {e}"))?;

    if snapshot.parked_proxy || launcher::is_vanilla_bypassed(game_dir) {
        launcher::prepare_launch_mode(game_dir, LaunchMode::Modded)
            .map_err(|e| format!("Could not restore version.dll: {e}"))?;
    }

    let mut state = snapshot.previous_mods_state;
    state.schema_version = MODS_STATE_SCHEMA_VERSION;
    state.off.extend(snapshot.previous_f10_disabled);
    save_mods_state(mods_dir, &state).map_err(|e| e.to_string())?;

    if let Some(ref lo_raw) = snapshot.previous_load_order_json {
        if LoadOrderFile::from_json_str(lo_raw, None).is_ok() {
            atomic_write_text(&mods_dir.join("fablex_load_order.json"), lo_raw)
                .map_err(|e| format!("Could not restore fablex_load_order.json: {e}"))?;
        }
    }

    let _ = fs::remove_file(&snap_file);
    Ok(())
}

fn is_reparse(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_install::{read_load_order_ids, save_load_order, set_mod_enabled};
    use tempfile::TempDir;

    #[test]
    fn clean_vanilla_restore_parks_proxy_cleans_staging_and_remounts_identically() {
        let tmp = TempDir::new().unwrap();
        let game_dir = tmp.path().join("Fable");
        let mods_dir = game_dir.join("FableExtMods");
        fs::create_dir_all(mods_dir.join("mod_a")).unwrap();
        fs::create_dir_all(mods_dir.join("mod_b")).unwrap();
        fs::create_dir_all(mods_dir.join("_incoming/stale_stage")).unwrap();
        fs::write(game_dir.join("Fable.exe"), b"MZ").unwrap();
        fs::write(game_dir.join("version.dll"), b"proxy").unwrap();

        set_mod_enabled(&mods_dir, "mod_a", false).unwrap();
        save_load_order(&mods_dir, &["mod_b".to_owned(), "mod_a".to_owned()], None, None).unwrap();

        let outcome = clean_vanilla_restore(&game_dir, &mods_dir).unwrap();
        assert!(outcome.parked_proxy);
        assert!(outcome.cleared_load_order);
        assert_eq!(outcome.cleaned_staging_entries, 1);
        assert!(is_unmounted(&mods_dir));
        assert!(launcher::is_vanilla_bypassed(&game_dir));
        assert!(read_load_order_ids(&mods_dir).is_none());
        // Mod folders and switches remain completely untouched!
        assert!(load_mods_state(&mods_dir).0.off.contains("mod_a"));
        assert!(mods_dir.join("mod_a").is_dir());
        assert!(mods_dir.join("mod_b").is_dir());

        remount_modded_setup(&game_dir, &mods_dir).unwrap();
        assert!(!is_unmounted(&mods_dir));
        assert!(!launcher::is_vanilla_bypassed(&game_dir));
        assert_eq!(
            read_load_order_ids(&mods_dir).unwrap(),
            vec!["mod_b".to_owned(), "mod_a".to_owned()]
        );
        assert!(load_mods_state(&mods_dir).0.off.contains("mod_a"));
    }
}
