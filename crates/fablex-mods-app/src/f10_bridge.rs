//! F10 in-game exclusion manager (`_config/disabled_mods.toml`) and runtime status bridge
//! (`_config/fablex.toml`, running-game check, recent runtime errors).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use fablex_install::{is_game_running, load_mods_state, save_mods_state, InstallError, ModsState};
use fablex_scene::ensure_default_fablex_toml;

use crate::config_editor::{self, atomic_write_text, ConfigValue};
use crate::log_viewer::{self, LogLevel};

/// Snapshot of runtime flags, live game state, and F10 exclusions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeBridgeStatus {
    /// Whether *Fable* is running with FableExt loaded.
    pub game_running: bool,
    /// Mods currently excluded via FableExt's in-game F10 overlay (`_config/disabled_mods.toml`).
    pub f10_disabled: BTreeSet<String>,
    /// Whether `FableExtMods/_config/fablex.toml` exists on disk.
    pub fablex_toml_present: bool,
    /// Value of `[ui].overlay_enabled` in `fablex.toml`, if readable.
    pub overlay_enabled: Option<bool>,
    /// Value of `[fablex].recon` in `fablex.toml`, if readable.
    pub recon_enabled: Option<bool>,
    /// Number of recent `ERROR` entries in `fablex.jsonl`.
    pub recent_errors: usize,
    /// Number of recent `WARN` entries in `fablex.jsonl`.
    pub recent_warnings: usize,
}

/// Reads the F10 exclusion list, which is the same list as the library switches.
#[must_use]
pub fn load_f10_disabled(mods_dir: &Path) -> BTreeSet<String> {
    load_mods_state(mods_dir).0.off
}

/// Atomically writes `disabled` to `FableExtMods/_config/disabled_mods.toml`.
pub fn save_f10_disabled(mods_dir: &Path, disabled: &BTreeSet<String>) -> Result<(), InstallError> {
    let state = ModsState {
        off: disabled.clone(),
        ..ModsState::default()
    };
    save_mods_state(mods_dir, &state)
}

/// Inspects live game state, `fablex.toml` toggles, F10 exclusions, and recent error counts.
#[must_use]
pub fn inspect_runtime_bridge(mods_dir: &Path) -> RuntimeBridgeStatus {
    let game_running = is_game_running(mods_dir);
    let f10_disabled = load_f10_disabled(mods_dir);

    let toml_path = mods_dir.join("_config").join("fablex.toml");
    let fablex_toml_present = toml_path.is_file();
    let (overlay_enabled, recon_enabled) = if let Ok(raw) = fs::read_to_string(&toml_path) {
        let kv = config_editor::parse_key_values(&raw);
        let overlay = match kv.get(&(Some("ui".to_owned()), "overlay_enabled".to_owned())) {
            Some(ConfigValue::Bool(b)) => Some(*b),
            _ => None,
        };
        let recon = match kv.get(&(Some("fablex".to_owned()), "recon".to_owned())) {
            Some(ConfigValue::Bool(b)) => Some(*b),
            _ => None,
        };
        (overlay, recon)
    } else {
        (None, None)
    };

    let entries = log_viewer::read_recent_entries(mods_dir, 200);
    let recent_errors = entries
        .iter()
        .filter(|e| e.level == LogLevel::Error)
        .count();
    let recent_warnings = entries
        .iter()
        .filter(|e| e.level == LogLevel::Warn)
        .count();

    RuntimeBridgeStatus {
        game_running,
        f10_disabled,
        fablex_toml_present,
        overlay_enabled,
        recon_enabled,
        recent_errors,
        recent_warnings,
    }
}

/// Ensures `FableExtMods/_config/fablex.toml` exists and updates `[ui].overlay_enabled` or
/// `[fablex].recon` while preserving all comments and unrelated settings.
pub fn set_runtime_flag(
    mods_dir: &Path,
    section: &str,
    key: &str,
    enabled: bool,
) -> io::Result<()> {
    let _ = ensure_default_fablex_toml(mods_dir)?;
    let path = mods_dir.join("_config").join("fablex.toml");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let field = config_editor::ConfigField {
        section: Some(section.to_owned()),
        key: key.to_owned(),
        label: None,
        kind: None,
        description: None,
        default_value: ConfigValue::Bool(!enabled),
        saved_value: ConfigValue::Bool(!enabled),
        current_value: ConfigValue::Bool(enabled),
    };
    let merged = config_editor::merge_toml_preserving_comments(&existing, &[field], "fablex");
    atomic_write_text(&path, &merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn roundtrips_f10_exclusions_and_runtime_toml_flags() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();

        let mut excluded = BTreeSet::new();
        excluded.insert("mod_alpha".to_owned());
        excluded.insert("mod_beta".to_owned());
        save_f10_disabled(&mods_dir, &excluded).unwrap();
        assert_eq!(load_f10_disabled(&mods_dir), excluded);

        set_runtime_flag(&mods_dir, "ui", "overlay_enabled", true).unwrap();
        set_runtime_flag(&mods_dir, "fablex", "recon", true).unwrap();

        let status = inspect_runtime_bridge(&mods_dir);
        assert!(status.fablex_toml_present);
        assert_eq!(status.overlay_enabled, Some(true));
        assert_eq!(status.recon_enabled, Some(true));
        assert_eq!(status.f10_disabled, excluded);
    }
}
