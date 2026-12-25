//! Pure-`std` operational intelligence for `Fable Mod Manager`:
//! - Disk storage footprint & stale `_incoming/` staging cleanup
//! - Markdown / Plain Text active modlist export for Discord & Nexus
//! - Prism-style crash & error log triage grouped by `mod_id`
//! - Pre-Flight Launch Readiness checklist (BG3MM / DMM style)
//! - In-session Undo history stack for toggles, bulk switches, and load-order changes

use crate::wording::{count, names};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fablex_install::old_copies::{list_old_copies, OldCopy};
use fablex_install::{
    clean_incoming, clear_load_order, list_loadouts, restore_full_snapshot, save_load_order,
    save_mods_state, set_mod_enabled, write_loadout_file, IncomingCleanup, Loadout,
    LoadoutUndoSnapshot, ModListEntry, ModsState, INCOMING_DIR, MODS_STATE_SCHEMA_VERSION,
};

use crate::bootstrap::InstallStatus;
use crate::fableext_setup::{FableExtStatus, InstalledState};
use crate::log_viewer::{LogEntry, LogLevel};
use crate::update_shield::GameUpdateStatus;

/// Disk usage summary across installed mods and the `_incoming/` staging area.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageSummary {
    /// Bytes used on disk by each `mod_id`.
    pub per_mod_bytes: BTreeMap<String, u64>,
    /// Combined size of all installed mod folders.
    pub total_mods_bytes: u64,
    /// Bytes sitting in `FableExtMods/_incoming/`.
    pub incoming_bytes: u64,
    /// Number of entries currently in `FableExtMods/_incoming/`.
    pub incoming_entries: usize,
    /// Old mod versions, backups and modpacks.
    pub old_copies: Vec<OldCopy>,
}

impl StorageSummary {
    /// Combined size of [`StorageSummary::old_copies`].
    #[must_use]
    pub fn old_copies_bytes(&self) -> u64 {
        self.old_copies.iter().map(|c| c.bytes).fold(0, u64::saturating_add)
    }
}

/// Computes exact disk footprint per mod and inside `_incoming/`, skipping reparse points.
#[must_use]
pub fn compute_storage_summary(mods_dir: &Path, mods: &[(String, PathBuf)]) -> StorageSummary {
    let mut summary = StorageSummary::default();
    for (id, path) in mods {
        let bytes = dir_size_bytes(path);
        summary.per_mod_bytes.insert(id.clone(), bytes);
        summary.total_mods_bytes = summary.total_mods_bytes.saturating_add(bytes);
    }

    summary.old_copies = list_old_copies(mods_dir);
    let incoming = mods_dir.join(INCOMING_DIR);
    if incoming.is_dir() && !is_reparse(&incoming) {
        if let Ok(entries) = fs::read_dir(&incoming) {
            for entry in entries.flatten() {
                let p = entry.path();
                if is_reparse(&p) {
                    continue;
                }
                summary.incoming_entries += 1;
                summary.incoming_bytes = summary.incoming_bytes.saturating_add(dir_size_bytes(&p));
            }
        }
    }
    summary
}

/// Removes stale files/folders inside `FableExtMods/_incoming/` (skipping reparse points), moving
/// old mod copies left by a crashed install to `_kept_mods/` instead of deleting them.
pub fn clean_incoming_staging(mods_dir: &Path) -> Result<IncomingCleanup, String> {
    clean_incoming(mods_dir).map_err(|e| format!("Could not clean _incoming/: {e}"))
}

/// Formats a byte count into a human-friendly short string (`420 B`, `14.2 KB`, `12.6 MB`).
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Exports the ordered modlist as a clean Markdown table for Discord / GitHub / Nexus posts.
#[must_use]
pub fn export_modlist_markdown(entries: &[ModListEntry], active_only: bool) -> String {
    let mut out = String::from("# Fable Modlist\n\n| # | Status | Name | Mod ID | Version |\n|---:|:---:|---|---|---|\n");
    let mut shown = 0usize;
    for (idx, m) in entries.iter().enumerate() {
        if active_only && m.player_off {
            continue;
        }
        shown += 1;
        let status = if m.player_off { "OFF" } else { "ON" };
        let ver = if m.version.is_empty() {
            "-"
        } else {
            m.version.as_str()
        };
        out.push_str(&format!(
            "| {} | {} | {} | `{}` | {} |\n",
            idx + 1,
            status,
            m.name.replace('|', "/"),
            m.mod_id,
            ver
        ));
    }
    if shown == 0 {
        out.push_str("| - | - | *(No mods)* | - | - |\n");
    }
    out
}

/// Exports the ordered modlist as concise plain text (`+` enabled, `-` disabled).
#[must_use]
pub fn export_modlist_plain(entries: &[ModListEntry], active_only: bool) -> String {
    let mut out = String::new();
    for (idx, m) in entries.iter().enumerate() {
        if active_only && m.player_off {
            continue;
        }
        let mark = if m.player_off { '-' } else { '+' };
        let ver = if m.version.is_empty() {
            String::new()
        } else {
            format!(" v{}", m.version)
        };
        out.push_str(&format!(
            "{:>3}. [{mark}] {} ({}){ver}\n",
            idx + 1,
            m.name,
            m.mod_id
        ));
    }
    out
}

/// Aggregated error/warning summary for a single mod in runtime logs (Prism-style crash triage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModLogTriage {
    /// Mod ID mentioned in the log entries.
    pub mod_id: String,
    /// Number of `ERROR` entries referencing this mod.
    pub errors: usize,
    /// Number of `WARN` entries referencing this mod.
    pub warnings: usize,
    /// Most recent error or warning message for quick context.
    pub latest_message: String,
}

/// Groups recent `ERROR` and `WARN` runtime log entries by `mod_id`, ranked worst-first.
#[must_use]
pub fn triage_log_entries(entries: &[LogEntry]) -> Vec<ModLogTriage> {
    let mut map: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    for entry in entries {
        if !matches!(entry.level, LogLevel::Error | LogLevel::Warn) {
            continue;
        }
        let Some(ref mod_id) = entry.mod_id else {
            continue;
        };
        let slot = map.entry(mod_id.clone()).or_insert_with(|| (0, 0, String::new()));
        match entry.level {
            LogLevel::Error => slot.0 += 1,
            LogLevel::Warn => slot.1 += 1,
            _ => {}
        }
        slot.2 = entry.message.clone();
    }
    let mut list: Vec<ModLogTriage> = map
        .into_iter()
        .map(|(mod_id, (errors, warnings, latest_message))| ModLogTriage {
            mod_id,
            errors,
            warnings,
            latest_message,
        })
        .collect();
    list.sort_by(|a, b| {
        b.errors
            .cmp(&a.errors)
            .then_with(|| b.warnings.cmp(&a.warnings))
            .then_with(|| a.mod_id.cmp(&b.mod_id))
    });
    list
}

/// Severity state of a single Pre-Flight Launch Readiness check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    /// Check passed cleanly.
    Pass,
    /// Non-blocking warning worth reviewing before launch.
    Warn,
    /// Blocking issue that should be resolved before modded launch.
    Fail,
}

/// Single line item in the Pre-Flight Launch Readiness checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessCheck {
    /// Stable identifier for inline quick-fix routing.
    pub id: &'static str,
    /// Short label shown in the checklist.
    pub title: String,
    /// Actionable one-line detail.
    pub detail: String,
    /// Pass / Warn / Fail status.
    pub state: CheckState,
}

/// Input parameters for [`evaluate_launch_readiness`].
#[derive(Debug, Clone)]
pub struct ReadinessInput<'a> {
    /// Whether `Fable.exe` is in the game folder.
    pub has_exe: bool,
    /// Whether the loader is parked after a launch without mods.
    pub bypassed: bool,
    /// Current bootstrap install status.
    pub install_status: &'a InstallStatus,
    /// What the FableExt setup found, or `None` when the folder has no game to look at.
    pub fableext: Option<&'a FableExtStatus>,
    /// Whether the app is in Sample practice mode.
    pub in_sample_mode: bool,
    /// Whether Steam URI launch is enabled.
    pub launch_use_steam: bool,
    /// Whether Clean Vanilla Restore unmount is active.
    pub vanilla_unmounted: bool,
    /// Game-Update Shield status.
    pub game_update_status: &'a GameUpdateStatus,
    /// Current ID-table status summary.
    pub id_table_status: &'a str,
    /// Names of the mods that are on and need a mod that is off.
    pub disabled_dep_mods: &'a [String],
    /// Names of the mods that load before a mod they need.
    pub out_of_order_mods: &'a [String],
    /// Count of active file conflicts across enabled mods.
    pub conflict_count: usize,
    /// Count of recent `ERROR` entries in runtime logs.
    pub recent_log_errors: usize,
}

/// Why mods cannot load, in one sentence. A `version.dll` of another mod does not count as FableExt.
fn fableext_problem(input: &ReadinessInput<'_>) -> Option<&'static str> {
    let Some(status) = input.fableext else {
        let missing = match input.install_status {
            InstallStatus::Vanilla => true,
            InstallStatus::Incomplete { missing } => missing.iter().any(|m| m == "version.dll"),
            _ => false,
        };
        return missing.then_some("FableExt isn't fully installed, so mods will not load.");
    };
    problem_with_fableext(status)
}

/// Why FableExt in the state `status` cannot load mods, or `None` when it can.
pub(crate) fn problem_with_fableext(status: &FableExtStatus) -> Option<&'static str> {
    match status.state {
        InstalledState::Installed => None,
        _ if status.other_mod_loader => {
            Some("Another mod's version.dll is in FableExt's place, so your mods will not load.")
        }
        InstalledState::NotInstalled => Some("FableExt isn't installed, so mods will not load."),
        InstalledState::Incomplete => {
            Some("Some FableExt files are missing, so mods will not load.")
        }
        InstalledState::Interrupted => Some("The last FableExt install was interrupted."),
    }
}

/// Evaluates the live Pre-Flight Launch Readiness checklist for Modded play.
#[must_use]
pub fn evaluate_launch_readiness(input: &ReadinessInput<'_>) -> Vec<ReadinessCheck> {
    let mut checks = Vec::with_capacity(6);

    // 1. Game executable / launcher
    let has_exe = input.has_exe;
    if input.in_sample_mode {
        checks.push(ReadinessCheck {
            id: "exe",
            title: "Practice library".to_owned(),
            detail: "Launching is off in the practice library.".to_owned(),
            state: CheckState::Pass,
        });
    } else if has_exe || input.launch_use_steam {
        checks.push(ReadinessCheck {
            id: "exe",
            title: "Game launcher".to_owned(),
            detail: if input.launch_use_steam {
                "The game starts through Steam.".to_owned()
            } else {
                "Fable.exe was found.".to_owned()
            },
            state: CheckState::Pass,
        });
    } else {
        checks.push(ReadinessCheck {
            id: "exe",
            title: "Game launcher".to_owned(),
            detail: "Fable.exe was not found. Choose another folder, or start through Steam in Settings.".to_owned(),
            state: CheckState::Fail,
        });
    }

    // 2. Proxy DLL / mount state
    if input.in_sample_mode {
        checks.push(ReadinessCheck {
            id: "proxy",
            title: "Mods".to_owned(),
            detail: "Practice library.".to_owned(),
            state: CheckState::Pass,
        });
    } else if input.vanilla_unmounted {
        checks.push(ReadinessCheck {
            id: "proxy",
            title: "Mods are off".to_owned(),
            detail: "All mods are turned off.".to_owned(),
            state: CheckState::Warn,
        });
    } else if let Some(problem) = fableext_problem(input) {
        checks.push(ReadinessCheck {
            id: "proxy",
            title: "FableExt".to_owned(),
            detail: problem.to_owned(),
            state: CheckState::Fail,
        });
    } else if input.fableext.is_some_and(|f| f.bypassed)
        || input.bypassed
    {
        checks.push(ReadinessCheck {
            id: "proxy",
            title: "FableExt".to_owned(),
            detail: "Mods are off because the game was last started without them.".to_owned(),
            state: CheckState::Warn,
        });
    } else {
        checks.push(ReadinessCheck {
            id: "proxy",
            title: "FableExt".to_owned(),
            detail: "FableExt is installed.".to_owned(),
            state: CheckState::Pass,
        });
    }

    if !input.in_sample_mode
        && matches!(
            input.install_status,
            InstallStatus::Incomplete { missing } if !missing.iter().any(|m| m == "version.dll")
        )
    {
        checks.push(ReadinessCheck {
            id: "folders",
            title: "Mod folders".to_owned(),
            detail: "Some folders that FableExt uses are missing.".to_owned(),
            state: CheckState::Warn,
        });
    }

    // 3. Game build & ID table
    if matches!(input.game_update_status, GameUpdateStatus::GameUpdated { .. }) {
        checks.push(ReadinessCheck {
            id: "id_table",
            title: "Game version".to_owned(),
            detail: "The game was updated. Some mods may not work until FableExt supports the new version."
                .to_owned(),
            state: CheckState::Warn,
        });
    } else if input.id_table_status.starts_with("Mismatch") {
        checks.push(ReadinessCheck {
            id: "id_table",
            title: "Game support data".to_owned(),
            detail: format!(
                "The game support data does not fit this game version ({}).",
                input.id_table_status
            ),
            state: CheckState::Fail,
        });
    } else {
        checks.push(ReadinessCheck {
            id: "id_table",
            title: "Game support data".to_owned(),
            detail: input.id_table_status.to_owned(),
            state: CheckState::Pass,
        });
    }

    // 4. Dependencies & Load Order
    if !input.disabled_dep_mods.is_empty() {
        checks.push(ReadinessCheck {
            id: "deps",
            title: "Needed mods".to_owned(),
            detail: match input.disabled_dep_mods {
                [one] => format!("{one} needs another mod that is switched off."),
                all => format!("{} need other mods that are switched off.", names(all)),
            },
            state: CheckState::Fail,
        });
    } else if !input.out_of_order_mods.is_empty() {
        checks.push(ReadinessCheck {
            id: "order",
            title: "Load order".to_owned(),
            detail: match input.out_of_order_mods {
                [one] => format!("{one} loads before a mod it needs."),
                all => format!("{} load before mods they need.", names(all)),
            },
            state: CheckState::Warn,
        });
    } else {
        checks.push(ReadinessCheck {
            id: "deps",
            title: "Needed mods and order".to_owned(),
            detail: "Every needed mod is on and in the right order.".to_owned(),
            state: CheckState::Pass,
        });
    }

    // 5. Active file conflicts
    if input.conflict_count > 0 {
        checks.push(ReadinessCheck {
            id: "conflicts",
            title: "File conflicts".to_owned(),
            detail: match input.conflict_count {
                1 => "1 file is changed by more than one mod.".to_owned(),
                n => format!("{n} files are changed by more than one mod."),
            },
            state: CheckState::Warn,
        });
    } else {
        checks.push(ReadinessCheck {
            id: "conflicts",
            title: "File conflicts".to_owned(),
            detail: "No two active mods change the same file.".to_owned(),
            state: CheckState::Pass,
        });
    }

    // 6. Runtime logs
    if input.recent_log_errors > 0 {
        checks.push(ReadinessCheck {
            id: "logs",
            title: "Game log".to_owned(),
            detail: format!(
                "The last game log has {}.",
                count(input.recent_log_errors, "error", "errors")
            ),
            state: CheckState::Warn,
        });
    }

    checks
}

/// Reversible user action stored on the in-session Undo stack (`Ctrl+Z` / Toast Undo).
#[derive(Debug, Clone)]
pub enum UndoEntry {
    /// Reverts a single mod on/off toggle.
    ModSwitch {
        /// Affected mod ID.
        mod_id: String,
        /// Enabled state prior to the action.
        previous_enabled: bool,
        /// Human-readable description of what gets undone.
        label: String,
    },
    /// Reverts a multi-mod bulk switch or Safe Disable Guard action.
    BulkSwitches {
        /// Complete `off` set prior to the bulk action.
        previous_off: BTreeSet<String>,
        /// Human-readable description.
        label: String,
    },
    /// Reverts a load-order change (reorder, auto-sort, or reset).
    LoadOrder {
        /// Explicit load order before the change (`None` means automatic order).
        previous_order: Option<Vec<String>>,
        /// Human-readable description.
        label: String,
    },
    /// Brings back a loadout that was deleted, or saved over.
    Loadout {
        /// The loadout as it was.
        previous: Box<Loadout>,
        /// Whether one of the same name took its place.
        replaced: bool,
        /// Human-readable description.
        label: String,
    },
    /// Goes back to the switches, order and settings from before a loadout was applied.
    Setup {
        /// Everything the loadout changed, as it was.
        previous: Box<LoadoutUndoSnapshot>,
        /// Name of the loadout.
        applied: String,
    },
}

impl UndoEntry {
    /// Applies the undo operation against `mods_dir` and returns a confirmation summary.
    pub fn apply(self, mods_dir: &Path, game_dir: Option<&Path>) -> Result<String, String> {
        match self {
            Self::ModSwitch {
                mod_id,
                previous_enabled,
                label,
            } => {
                set_mod_enabled(mods_dir, &mod_id, previous_enabled)
                    .map_err(|e| e.to_string())?;
                Ok(format!("Undid {label}."))
            }
            Self::BulkSwitches {
                previous_off,
                label,
            } => {
                let state = ModsState {
                    schema_version: MODS_STATE_SCHEMA_VERSION,
                    off: previous_off,
                };
                save_mods_state(mods_dir, &state).map_err(|e| e.to_string())?;
                Ok(format!("Undid {label}."))
            }
            Self::LoadOrder {
                previous_order,
                label,
            } => {
                match previous_order {
                    Some(order) => {
                        save_load_order(mods_dir, &order, game_dir, None)
                            .map_err(|e| e.to_string())?;
                    }
                    None => {
                        clear_load_order(mods_dir).map_err(|e| e.to_string())?;
                    }
                }
                Ok(format!("Undid {label}."))
            }
            Self::Loadout {
                previous,
                replaced,
                label,
            } => {
                let taken = list_loadouts(mods_dir)
                    .iter()
                    .any(|l| l.name.eq_ignore_ascii_case(&previous.name));
                if taken && !replaced {
                    return Err(format!("there is a new loadout '{}'", previous.name));
                }
                write_loadout_file(mods_dir, &previous).map_err(|e| e.to_string())?;
                Ok(format!("Undid {label}."))
            }
            Self::Setup { previous, applied } => {
                restore_full_snapshot(mods_dir, &previous).map_err(|e| e.to_string())?;
                Ok(format!("Went back to the setup before '{applied}'."))
            }
        }
    }
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if is_reparse_meta(&meta) {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // On Windows this comes with the listing, without opening each file.
            let Ok(m) = entry.metadata() else {
                continue;
            };
            if is_reparse_meta(&m) {
                continue;
            }
            if m.is_file() {
                total = total.saturating_add(m.len());
            } else if m.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn is_reparse(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| is_reparse_meta(&m))
}

fn is_reparse_meta(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn storage_summary_formats_bytes_and_cleans_incoming() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        let mod_a = mods_dir.join("mod_a");
        fs::create_dir_all(&mod_a).unwrap();
        fs::write(mod_a.join("data.bin"), vec![1u8; 2048]).unwrap();
        fs::create_dir_all(mods_dir.join("_incoming/stale")).unwrap();
        fs::write(mods_dir.join("_incoming/stale/tmp.bin"), vec![2u8; 512]).unwrap();

        let summary = compute_storage_summary(&mods_dir, &[("mod_a".to_owned(), mod_a)]);
        assert_eq!(summary.per_mod_bytes.get("mod_a"), Some(&2048));
        assert_eq!(summary.total_mods_bytes, 2048);
        assert_eq!(summary.incoming_entries, 1);
        assert_eq!(summary.incoming_bytes, 512);
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");

        let cleaned = clean_incoming_staging(&mods_dir).unwrap();
        assert_eq!(cleaned.removed, 1);
        assert!(cleaned.rescued.is_empty());
        assert!(!mods_dir.join("_incoming/stale").exists());
    }

    #[test]
    fn triages_log_entries_ranked_by_errors_then_warnings() {
        let entries = vec![
            LogEntry {
                timestamp: None,
                level: LogLevel::Warn,
                mod_id: Some("mod_b".to_owned()),
                code: None,
                message: "Slow tick".to_owned(),
            },
            LogEntry {
                timestamp: None,
                level: LogLevel::Error,
                mod_id: Some("mod_a".to_owned()),
                code: Some("FX-E012".to_owned()),
                message: "Crash in init.lua".to_owned(),
            },
            LogEntry {
                timestamp: None,
                level: LogLevel::Info,
                mod_id: Some("mod_a".to_owned()),
                code: None,
                message: "Loaded".to_owned(),
            },
        ];

        let triage = triage_log_entries(&entries);
        assert_eq!(triage.len(), 2);
        assert_eq!(triage[0].mod_id, "mod_a");
        assert_eq!(triage[0].errors, 1);
        assert_eq!(triage[1].mod_id, "mod_b");
        assert_eq!(triage[1].warnings, 1);
    }

    #[test]
    fn undo_entry_reverts_mod_switch_and_load_order() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(mods_dir.join("mod_a")).unwrap();
        fs::create_dir_all(mods_dir.join("mod_b")).unwrap();

        set_mod_enabled(&mods_dir, "mod_a", false).unwrap();
        let entry = UndoEntry::ModSwitch {
            mod_id: "mod_a".to_owned(),
            previous_enabled: true,
            label: "switch mod_a OFF".to_owned(),
        };
        entry.apply(&mods_dir, None).unwrap();
        assert!(!fablex_install::load_mods_state(&mods_dir).0.off.contains("mod_a"));

        save_load_order(&mods_dir, &["mod_b".to_owned(), "mod_a".to_owned()], None, None).unwrap();
        UndoEntry::LoadOrder {
            previous_order: None,
            label: "reorder".to_owned(),
        }
        .apply(&mods_dir, None)
        .unwrap();
        assert!(fablex_install::read_load_order_ids(&mods_dir).is_none());
    }

    #[test]
    fn only_a_real_and_active_fableext_counts_as_ready() {
        let check = |fableext: &FableExtStatus| {
            let checks = evaluate_launch_readiness(&ReadinessInput {
                has_exe: false,
                bypassed: false,
                // A version.dll exists, whoever it belongs to.
                install_status: &InstallStatus::ModdedReady,
                fableext: Some(fableext),
                in_sample_mode: false,
                launch_use_steam: true,
                vanilla_unmounted: false,
                game_update_status: &GameUpdateStatus::NoExecutable,
                id_table_status: "",
                disabled_dep_mods: &[],
                out_of_order_mods: &[],
                conflict_count: 0,
                recent_log_errors: 0,
            });
            checks.into_iter().find(|c| c.id == "proxy").unwrap()
        };
        let mut status = FableExtStatus {
            other_mod_loader: true,
            ..Default::default()
        };
        let blocked = check(&status);
        assert_eq!(blocked.state, CheckState::Fail);
        assert!(blocked.detail.contains("Another mod's version.dll"));
        status.other_mod_loader = false;
        for state in [
            InstalledState::NotInstalled,
            InstalledState::Incomplete,
            InstalledState::Interrupted,
        ] {
            status.state = state;
            assert_eq!(check(&status).state, CheckState::Fail);
        }
        status.state = InstalledState::Installed;
        assert_eq!(check(&status).state, CheckState::Pass);
        status.bypassed = true;
        assert_eq!(check(&status).state, CheckState::Warn);
    }
}
