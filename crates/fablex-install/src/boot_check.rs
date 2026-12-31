//! Which mods load at the next game start, worked out the way FableExt does it.
//!
//! One check is not enough. FableExt leaves out the mods an error names and checks again until
//! nothing changes, so a mod that needs one of them is left out too. When two mods cannot be used
//! together, only the one that loads later is left out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fablex_scene::solver::mods_to_disable;
use fablex_scene::{check_mods_dir, Diagnostic, ResolvedMod, SceneCheckOptions};

/// Why FableExt leaves a mod out.
#[derive(Debug, Clone)]
pub struct LeftOut {
    /// The error that names the mod.
    pub diagnostic: Diagnostic,
    /// When two mods cannot be used together: the one that stays on.
    pub kept: Option<String>,
}

/// The result of [`check_next_start`].
#[derive(Debug, Clone, Default)]
pub struct NextStart {
    /// The mods that load, in load order.
    pub loaded: Vec<ResolvedMod>,
    /// The mods that errors keep from loading. Mods the player switched off are not in it.
    pub left_out: BTreeMap<String, LeftOut>,
    /// Everything the checks reported, each message once.
    pub diagnostics: Vec<Diagnostic>,
}

/// Works out which mods in `mods_dir` load when those in `off` are switched off. Only reads.
#[must_use]
pub fn check_next_start(mods_dir: &Path, off: &BTreeSet<String>) -> NextStart {
    let mut options = SceneCheckOptions {
        excluded_mods: off.clone(),
        runtime_manifest_mode: true,
        ..SceneCheckOptions::default()
    };
    let mut result = NextStart::default();
    let mut said = BTreeSet::new();
    // Every round leaves out at least one more mod, so this ends.
    loop {
        let outcome = check_mods_dir(mods_dir, &options);
        let found = mods_to_disable(
            &outcome.report.diagnostics,
            &outcome.report.load_order,
            &options.excluded_mods,
        );
        let before = options.excluded_mods.len();
        let mut excluded = options.excluded_mods.clone();
        for item in found {
            if excluded.insert(item.mod_id.clone()) {
                let left_out = LeftOut {
                    diagnostic: item.diagnostic.clone(),
                    kept: item.kept.map(str::to_owned),
                };
                result.left_out.insert(item.mod_id, left_out);
            }
        }
        let new = outcome
            .report
            .diagnostics
            .into_iter()
            .filter(|d| said.insert((d.code.as_str(), d.what.clone())));
        result.diagnostics.extend(new);
        options.excluded_mods = excluded;
        if options.excluded_mods.len() == before {
            result.loaded = outcome.resolved_mods;
            return result;
        }
    }
}
