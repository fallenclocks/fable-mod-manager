//! Local Change History & Time Machine timeline (`FableExtMods/_runtime/fmm_history.jsonl`).
//!
//! Records every mod toggle, bulk change, load-order update, install, removal, config save,
//! loadout apply, and game launch together with a lightweight rollback snapshot so players can
//! diagnose regressions and roll back to an earlier setup in one click.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use fablex_install::{
    clear_load_order, load_mods_state, read_load_order_ids, save_load_order, save_mods_state,
    utc_rfc3339_now, ModsState,
};
use serde::{Deserialize, Serialize};

/// Relative path under `FableExtMods/` storing the JSONL change history.
pub const HISTORY_REL_PATH: &str = "_runtime/fmm_history.jsonl";

/// Maximum number of history entries retained on disk.
const MAX_HISTORY_ENTRIES: usize = 200;

/// Category of an audited change event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKind {
    /// Single mod switch toggled on or off.
    ModToggle,
    /// Multiple mods switched at once.
    BulkToggle,
    /// Explicit load order updated, sorted, or reset.
    LoadOrder,
    /// Mod or ID table installed / updated.
    Install,
    /// Mod moved to Recycle Bin.
    Remove,
    /// Visual TOML mod settings saved.
    ConfigSave,
    /// Saved loadout applied or undone.
    LoadoutApply,
    /// Game launched (Modded or Vanilla).
    Launch,
    /// Clean Vanilla Restore or Re-mount performed.
    VanillaMount,
    /// Rolled back via Time Machine.
    Rollback,
}

impl HistoryKind {
    /// Short human-friendly pill label for UI display.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ModToggle => "Switch",
            Self::BulkToggle => "Bulk",
            Self::LoadOrder => "Order",
            Self::Install => "Install",
            Self::Remove => "Remove",
            Self::ConfigSave => "Config",
            Self::LoadoutApply => "Loadout",
            Self::Launch => "Launch",
            Self::VanillaMount => "Vanilla",
            Self::Rollback => "Rollback",
        }
    }
}

/// One recorded timeline event with optional rollback snapshot of switches and load order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Monotonic event timestamp (UTC RFC 3339).
    pub timestamp: String,
    /// Event category.
    pub kind: HistoryKind,
    /// Human-readable event description.
    pub summary: String,
    /// Snapshot of `disabled_mods.toml` `off` set *after* (or captured at) this event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_off: Option<BTreeSet<String>>,
    /// Snapshot of `fablex_load_order.json` IDs captured at this event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_load_order: Option<Vec<String>>,
}

/// Returns the path to `FableExtMods/_runtime/fmm_history.jsonl`.
#[must_use]
pub fn history_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join(HISTORY_REL_PATH)
}

/// Loads all valid history entries (newest first).
#[must_use]
pub fn load_history(mods_dir: &Path) -> Vec<HistoryEntry> {
    let path = history_path(mods_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut entries: Vec<HistoryEntry> = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<HistoryEntry>(line.trim()).ok())
        .collect();
    entries.reverse();
    entries
}

/// Appends a new history event capturing the current on-disk switches & load order so the user
/// can restore back to this point later.
pub fn record_event(mods_dir: &Path, kind: HistoryKind, summary: impl Into<String>) {
    if !mods_dir.is_dir() {
        return;
    }
    let (state, _) = load_mods_state(mods_dir);
    let order = read_load_order_ids(mods_dir);
    let entry = HistoryEntry {
        timestamp: utc_rfc3339_now(),
        kind,
        summary: summary.into(),
        snapshot_off: Some(state.off),
        snapshot_load_order: order,
    };

    let path = history_path(mods_dir);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut all: Vec<HistoryEntry> = fs::read_to_string(&path)
        .ok()
        .map(|raw| {
            raw.lines()
                .filter_map(|line| serde_json::from_str::<HistoryEntry>(line.trim()).ok())
                .collect()
        })
        .unwrap_or_default();
    all.push(entry);
    if all.len() > MAX_HISTORY_ENTRIES {
        let excess = all.len() - MAX_HISTORY_ENTRIES;
        all.drain(0..excess);
    }

    let mut out = String::new();
    for item in &all {
        if let Ok(line) = serde_json::to_string(item) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    let _ = fs::write(&path, out);
}

/// Restores mod switches and load order from a historical [`HistoryEntry`] snapshot.
pub fn rollback_to_entry(
    mods_dir: &Path,
    game_dir: Option<&Path>,
    entry: &HistoryEntry,
) -> Result<(), String> {
    if let Some(ref off) = entry.snapshot_off {
        let state = ModsState {
            off: off.clone(),
            ..ModsState::default()
        };
        save_mods_state(mods_dir, &state).map_err(|e| e.to_string())?;
    }
    match &entry.snapshot_load_order {
        Some(order) if !order.is_empty() => {
            save_load_order(mods_dir, order, game_dir, None).map_err(|e| e.to_string())?;
        }
        Some(_) | None => {
            let _ = clear_load_order(mods_dir);
        }
    }
    record_event(
        mods_dir,
        HistoryKind::Rollback,
        format!("Went back to the setup from {}", crate::dates::friendly_text(&entry.timestamp)),
    );
    Ok(())
}

/// Clears all recorded history entries.
pub fn clear_history(mods_dir: &Path) -> Result<(), String> {
    let path = history_path(mods_dir);
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_install::set_mod_enabled;
    use tempfile::TempDir;

    #[test]
    fn records_loads_and_rolls_back_history_snapshots() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(mods_dir.join("mod_a")).unwrap();
        fs::create_dir_all(mods_dir.join("mod_b")).unwrap();

        save_load_order(&mods_dir, &["mod_a".to_owned(), "mod_b".to_owned()], None, None).unwrap();
        record_event(&mods_dir, HistoryKind::LoadOrder, "Initial order");

        set_mod_enabled(&mods_dir, "mod_a", false).unwrap();
        save_load_order(&mods_dir, &["mod_b".to_owned(), "mod_a".to_owned()], None, None).unwrap();
        record_event(&mods_dir, HistoryKind::ModToggle, "Disabled mod_a");

        let entries = load_history(&mods_dir);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].summary, "Disabled mod_a");
        assert_eq!(entries[1].summary, "Initial order");

        // Roll back to the earlier snapshot ("Initial order").
        rollback_to_entry(&mods_dir, None, &entries[1]).unwrap();
        let (state, _) = load_mods_state(&mods_dir);
        assert!(!state.off.contains("mod_a"));
        assert_eq!(
            read_load_order_ids(&mods_dir).unwrap(),
            vec!["mod_a".to_owned(), "mod_b".to_owned()]
        );
    }
}
