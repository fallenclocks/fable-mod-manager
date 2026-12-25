//! Guided Crash Bisector backend backed by `fablex_scene::BisectSessionState`.
//!
//! Performs dependency-aware DAG binary search (`O(log N)` probes) without ever orphaning
//! required dependencies, ranks prime suspects using trust level + recent runtime errors, and
//! persists session state to `FableExtMods/_runtime/bisect_state.json`.

use crate::wording::count;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fablex_install::{load_mods_state, save_mods_state, ModsState, MODS_STATE_SCHEMA_VERSION};
use fablex_scene::{
    check_mods_dir, BisectOutcome, BisectSessionState, BisectVerdict, SceneCheckOptions,
    BISECT_STATE_SCHEMA,
};

use crate::config_editor::atomic_write_text;
use crate::log_viewer::{self, LogLevel};

const BISECT_STATE_REL: &str = "_runtime/bisect_state.json";

/// Path to `FableExtMods/_runtime/bisect_state.json`.
#[must_use]
pub fn bisect_state_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join(BISECT_STATE_REL)
}

/// Loads an active bisection session from `FableExtMods/_runtime/bisect_state.json`, if present.
#[must_use]
pub fn load_session(mods_dir: &Path) -> Option<BisectSessionState> {
    let raw = fs::read_to_string(bisect_state_path(mods_dir)).ok()?;
    let state: BisectSessionState = serde_json::from_str(&raw).ok()?;
    (state.schema == BISECT_STATE_SCHEMA).then_some(state)
}

/// Starts a new dependency-aware Crash Bisector session over currently active mods, saves the
/// player's original switches, and applies the baseline probe to `disabled_mods.toml`.
pub fn start_session(mods_dir: &Path) -> Result<BisectSessionState, String> {
    let (mods_state, _) = load_mods_state(mods_dir);
    let check_opts = SceneCheckOptions {
        excluded_mods: mods_state.off.clone(),
        runtime_manifest_mode: true,
        ..SceneCheckOptions::default()
    };
    let outcome = check_mods_dir(mods_dir, &check_opts);
    if outcome.resolved_mods.is_empty() {
        return Err(
            "No mods are on. Switch on the mods you had when the game crashed, then start again."
                .to_owned(),
        );
    }

    let extra_evidence = collect_log_evidence(mods_dir);
    let original_off: Vec<String> = mods_state.off.iter().cloned().collect();
    let had_state_file = fablex_install::mods_state_path(mods_dir).is_file();

    let session = BisectSessionState::start(
        &outcome.resolved_mods,
        original_off,
        had_state_file,
        &extra_evidence,
    );

    persist_session(mods_dir, &session)?;
    apply_step_switches(mods_dir, &session)?;
    Ok(session)
}

/// Records a `Good` (worked) or `Bad` (crashed/reproduced) verdict, updates persistent state, and
/// stages the next probe subset in `disabled_mods.toml`.
pub fn record_verdict(
    mods_dir: &Path,
    session: &mut BisectSessionState,
    verdict: BisectVerdict,
) -> Result<BisectOutcome, String> {
    let outcome = session.record_verdict(verdict)?;
    persist_session(mods_dir, session)?;
    if matches!(outcome, BisectOutcome::InProgress { .. }) {
        apply_step_switches(mods_dir, session)?;
    }
    Ok(outcome)
}

/// Ends or cancels the active bisection session, restoring the player's original `disabled_mods.toml`
/// switches (optionally keeping `disable_culprit` switched OFF) and removing `bisect_state.json`.
pub fn finish_session(
    mods_dir: &Path,
    session: &BisectSessionState,
    disable_culprit: Option<&str>,
) -> Result<(), String> {
    let mut restored_off: BTreeSet<String> =
        session.original_disabled_mods.iter().cloned().collect();
    if let Some(culprit) = disable_culprit {
        restored_off.insert(culprit.to_owned());
    }
    let state = ModsState {
        schema_version: MODS_STATE_SCHEMA_VERSION,
        off: restored_off,
    };
    save_mods_state(mods_dir, &state).map_err(|e| e.to_string())?;
    let path = bisect_state_path(mods_dir);
    if path.is_file() {
        let _ = fs::remove_file(&path);
    }
    Ok(())
}

fn apply_step_switches(mods_dir: &Path, session: &BisectSessionState) -> Result<(), String> {
    let disabled = session.disabled_mods_for_current_step();
    let state = ModsState {
        schema_version: MODS_STATE_SCHEMA_VERSION,
        off: disabled,
    };
    save_mods_state(mods_dir, &state).map_err(|e| e.to_string())
}

fn persist_session(mods_dir: &Path, session: &BisectSessionState) -> Result<(), String> {
    let json = serde_json::to_string_pretty(session).map_err(|e| e.to_string())?;
    atomic_write_text(&bisect_state_path(mods_dir), &format!("{json}\n"))
        .map_err(|e| format!("Could not save bisect session: {e}"))
}

fn collect_log_evidence(mods_dir: &Path) -> BTreeMap<String, (u32, Vec<String>)> {
    let entries = log_viewer::read_recent_entries(mods_dir, 500);
    let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for entry in entries {
        if let Some(mod_id) = entry.mod_id {
            let slot = counts.entry(mod_id).or_insert((0, 0));
            match entry.level {
                LogLevel::Error => slot.0 += 1,
                LogLevel::Warn => slot.1 += 1,
                _ => {}
            }
        }
    }
    let mut evidence = BTreeMap::new();
    for (mod_id, (errs, warns)) in counts {
        if errs == 0 && warns == 0 {
            continue;
        }
        let bonus = ((errs as u32) * 20).saturating_add((warns as u32) * 5).min(100);
        let mut reasons = Vec::new();
        if errs > 0 {
            reasons.push(format!("{} in the game log", count(errs, "error", "errors")));
        }
        if warns > 0 {
            reasons.push(format!("{} in the game log", count(warns, "warning", "warnings")));
        }
        evidence.insert(mod_id, (bonus, reasons));
    }
    evidence
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_mod(mods_dir: &Path, id: &str, deps: &[&str]) {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        let dep_list: Vec<String> = deps.iter().map(|d| format!(r#""{d}": "*""#)).collect();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0","dependencies":{{{}}}}}"#,
                dep_list.join(",")
            ),
        )
        .unwrap();
    }

    #[test]
    fn isolates_culprit_and_restores_original_switches_with_culprit_disabled() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        write_mod(&mods_dir, "base_lib", &[]);
        write_mod(&mods_dir, "good_mod", &["base_lib"]);
        write_mod(&mods_dir, "bad_mod", &["base_lib"]);
        write_mod(&mods_dir, "already_off", &[]);
        fablex_install::set_mod_enabled(&mods_dir, "already_off", false).unwrap();

        let mut session = start_session(&mods_dir).unwrap();
        assert!(load_session(&mods_dir).is_some());

        loop {
            match session.outcome() {
                BisectOutcome::InProgress { test_mods, .. } => {
                    let verdict = if test_mods.iter().any(|m| m == "bad_mod") {
                        BisectVerdict::Bad
                    } else {
                        BisectVerdict::Good
                    };
                    record_verdict(&mods_dir, &mut session, verdict).unwrap();
                }
                BisectOutcome::Isolated { culprit, .. } => {
                    assert_eq!(culprit, "bad_mod");
                    finish_session(&mods_dir, &session, Some(&culprit)).unwrap();
                    break;
                }
                other => panic!("unexpected outcome: {other:?}"),
            }
        }

        assert!(load_session(&mods_dir).is_none());
        let (final_state, _) = load_mods_state(&mods_dir);
        assert!(final_state.off.contains("already_off"));
        assert!(final_state.off.contains("bad_mod"));
        assert!(!final_state.off.contains("good_mod"));
        assert!(!final_state.off.contains("base_lib"));
    }
}
