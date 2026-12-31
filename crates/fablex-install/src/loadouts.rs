//! Saved full-state mod loadouts (`FableExtMods/_loadouts/*.json`) with diff previews,
//! one-click undo, and compact shareable export/import codes (`FMM1:...`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use fablex_scene::{
    discover_mods_dir_with_options, LoadOrderFile, LoadOrderSolver, ManifestParseOptions,
    ModCandidate, SolveOptions,
};
use fablex_sdk::validate_mod_id;
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::InstallError;
use crate::load_order::{clear_load_order, read_load_order_ids, save_load_order, utc_rfc3339_now};
use crate::marker::read_install_marker;
use crate::source_link::{check_links, lenient_links, DroppedLink, SourceUrl};
use crate::state::{atomic_write, load_mods_state, save_mods_state, ModsState};

/// Subdirectory under `FableExtMods/` storing saved loadout snapshots.
pub const LOADOUTS_REL_DIR: &str = "_loadouts";

/// Current schema version for loadout JSON files.
pub const LOADOUT_SCHEMA_VERSION: u32 = 1;

/// Maximum length in characters for a loadout display name.
pub const MAX_LOADOUT_NAME_CHARS: usize = 80;

/// Prefix used for copy-pasteable shareable loadout codes.
pub const SHARE_CODE_PREFIX: &str = "FMM1:";

/// Maximum decoded byte size for an imported shareable loadout code (`256 KiB`).
const MAX_SHARE_CODE_BYTES: usize = 256 * 1024;

/// A saved full-state mod loadout snapshot stored in `FableExtMods/_loadouts/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loadout {
    /// Format version (`1`).
    pub schema_version: u32,
    /// Human-readable loadout name.
    pub name: String,
    /// Sorted set of `mod_id`s that are switched off in this loadout.
    pub off: BTreeSet<String>,
    /// Mod load order (ascending priority; later wins). Empty in loadouts of versions that saved it
    /// only once the player had changed it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub load_order: Vec<String>,
    /// Optional pinned mod versions captured at save time (`mod_id -> version`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pinned_versions: BTreeMap<String, String>,
    /// Optional per-mod player config snapshots (`mod_id -> _config/<mod_id>.toml`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub configs: BTreeMap<String, String>,
    /// Optional names of the mods (`mod_id -> name`), so that a missing one can be named. Older
    /// versions ignore this field.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mod_names: BTreeMap<String, String>,
    /// Optional web addresses the mods came from (`mod_id -> address`). Older versions ignore this
    /// field. In an imported loadout they were chosen by the code's author.
    #[serde(
        default,
        deserialize_with = "lenient_links",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub source_links: BTreeMap<String, SourceUrl>,
}

impl Default for Loadout {
    fn default() -> Self {
        Self {
            schema_version: LOADOUT_SCHEMA_VERSION,
            name: String::new(),
            off: BTreeSet::new(),
            load_order: Vec::new(),
            pinned_versions: BTreeMap::new(),
            configs: BTreeMap::new(),
            mod_names: BTreeMap::new(),
            source_links: BTreeMap::new(),
        }
    }
}

/// Complete rollback snapshot captured before applying a [`Loadout`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadoutUndoSnapshot {
    /// Previous `disabled_mods.toml` switch state.
    pub mods_state: ModsState,
    /// Previous raw `fablex_load_order.json` text, if the file existed.
    pub previous_load_order_json: Option<String>,
    /// Previous `_config/<mod_id>.toml` contents (`None` means the file did not exist before apply).
    pub previous_configs: BTreeMap<String, Option<String>>,
}

/// Preview of changes that applying a [`Loadout`] will make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadoutPreview {
    /// Target loadout name.
    pub name: String,
    /// Installed mods currently switched off that will be switched on.
    pub switch_on: Vec<String>,
    /// Installed mods currently switched on that will be switched off.
    pub switch_off: Vec<String>,
    /// Target `off` set written to `disabled_mods.toml` on apply.
    pub target_off: BTreeSet<String>,
    /// Target load order (empty means leave load order unchanged).
    pub target_load_order: Vec<String>,
    /// Whether applying this loadout will change the load order.
    pub order_changed: bool,
    /// The loadout does not say in which order its mods load, so the current order stays.
    pub without_order: bool,
    /// Target per-mod config overrides to apply.
    pub target_configs: BTreeMap<String, String>,
    /// Mod IDs whose `_config/<mod_id>.toml` differs from the loadout snapshot.
    pub config_changes: Vec<String>,
    /// Mods pinned in the loadout whose installed version differs: `(mod_id, pinned, installed)`.
    pub version_mismatches: Vec<(String, String, String)>,
    /// Mods pinned in the loadout that are not currently installed.
    pub missing_mods: Vec<String>,
    /// Pinned versions from the loadout.
    pub pinned_versions: BTreeMap<String, String>,
    /// Names of the mods from the loadout, which may be somebody else's.
    pub mod_names: BTreeMap<String, String>,
    /// Web addresses from the loadout, also for mods that are installed.
    pub source_links: BTreeMap<String, SourceUrl>,
}

impl LoadoutPreview {
    /// Returns `true` when applying this loadout would not change switches, load order, or configs.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.switch_on.is_empty()
            && self.switch_off.is_empty()
            && !self.order_changed
            && self.config_changes.is_empty()
    }
}

/// Path to `FableExtMods/_loadouts/`.
#[must_use]
pub fn loadouts_dir(mods_dir: &Path) -> PathBuf {
    mods_dir.join(LOADOUTS_REL_DIR)
}

/// Lists all readable saved loadouts under `FableExtMods/_loadouts/`, sorted by name.
#[must_use]
pub fn list_loadouts(mods_dir: &Path) -> Vec<Loadout> {
    let dir = loadouts_dir(mods_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut loadouts = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(mut loadout) = serde_json::from_str::<Loadout>(&raw) {
            let trimmed = loadout.name.trim().to_owned();
            if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
                continue;
            }
            loadout.name = trimmed;
            if loadout.schema_version == 0 {
                loadout.schema_version = LOADOUT_SCHEMA_VERSION;
            }
            loadouts.push(loadout);
        }
    }
    loadouts.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    loadouts
}

/// The order `candidates` load in without an order file, the same one FableExt picks. Mods that are
/// switched off have a place in it too.
pub(crate) fn automatic_order(candidates: &[ModCandidate], off: &BTreeSet<String>) -> Vec<String> {
    let solve = |excluded: BTreeSet<String>| {
        let options = SolveOptions { excluded_mods: excluded, ..SolveOptions::default() };
        LoadOrderSolver::solve(candidates, Vec::new(), &options).load_order_ids
    };
    let all = solve(BTreeSet::new());
    let on = solve(off.clone());
    if all.iter().filter(|id| !off.contains(*id)).eq(&on) {
        return all;
    }
    // A mod that is off would move the others. What loads now counts.
    on.into_iter().chain(all.into_iter().filter(|id| off.contains(id))).collect()
}

/// Whether the mods of `target` load in another order now.
fn order_differs(
    mods_dir: &Path,
    target: &[String],
    candidates: &[ModCandidate],
    off: &BTreeSet<String>,
) -> bool {
    if target.is_empty() {
        return false;
    }
    if let Some(current) = read_load_order_ids(mods_dir) {
        return current != target;
    }
    let listed: BTreeSet<&String> = target.iter().collect();
    !automatic_order(candidates, off).iter().filter(|id| listed.contains(id)).eq(target)
}

/// Saves the current switch state, load order, installed versions, and per-mod
/// `_config/<mod_id>.toml` overrides as a named full-state loadout.
pub fn save_loadout(mods_dir: &Path, name: &str) -> Result<Loadout, InstallError> {
    let clean = validate_loadout_name(name)?;
    let (state, _) = load_mods_state(mods_dir);
    let mut load_order = read_load_order_ids(mods_dir);

    let mut pinned_versions = BTreeMap::new();
    let mut configs = BTreeMap::new();
    let mut mod_names = BTreeMap::new();
    let mut source_links = BTreeMap::new();
    if mods_dir.is_dir() {
        let discovered =
            discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
                .unwrap_or_default();
        load_order.get_or_insert_with(|| automatic_order(&discovered.candidates, &state.off));
        for cand in discovered.candidates {
            let mod_id = cand.manifest.mod_id;
            pinned_versions.insert(mod_id.clone(), cand.manifest.version);
            mod_names.insert(mod_id.clone(), cand.manifest.name);
            if let Some(url) = source_url_of(cand.mod_dir.as_deref()) {
                source_links.insert(mod_id.clone(), url);
            }
            let cfg_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
            if let Ok(text) = fs::read_to_string(&cfg_path) {
                configs.insert(mod_id, text);
            }
        }
    }

    let loadout = Loadout {
        schema_version: LOADOUT_SCHEMA_VERSION,
        name: clean,
        off: state.off,
        load_order: load_order.unwrap_or_default(),
        pinned_versions,
        configs,
        mod_names,
        source_links,
    };

    write_loadout_file(mods_dir, &loadout)?;
    Ok(loadout)
}

/// Link in the install record of the mod in `mod_dir`.
fn source_url_of(mod_dir: Option<&Path>) -> Option<SourceUrl> {
    read_install_marker(mod_dir?)?.source_url
}

/// Persists an already-constructed [`Loadout`] (for example after importing a share code).
pub fn write_loadout_file(mods_dir: &Path, loadout: &Loadout) -> Result<(), InstallError> {
    let clean = validate_loadout_name(&loadout.name)?;
    let mut normalized = loadout.clone();
    normalized.name = clean.clone();
    normalized.schema_version = LOADOUT_SCHEMA_VERSION;

    let dir = loadouts_dir(mods_dir);
    fs::create_dir_all(&dir).map_err(|e| InstallError::io(&dir, e))?;
    let target =
        find_loadout_file(&dir, &clean).unwrap_or_else(|| dir.join(loadout_filename(&clean)));
    write_loadout_to(&target, &normalized)
}

pub(crate) fn write_loadout_to(target: &Path, loadout: &Loadout) -> Result<(), InstallError> {
    let mut bytes = serde_json::to_vec_pretty(loadout)?;
    bytes.push(b'\n');
    atomic_write(target, &bytes)
}

/// Deletes a saved loadout by display name. Returns `Ok(true)` if a file was removed.
pub fn delete_loadout(mods_dir: &Path, name: &str) -> Result<bool, InstallError> {
    let clean = validate_loadout_name(name)?;
    let dir = loadouts_dir(mods_dir);
    let Some(path) = find_loadout_file(&dir, &clean) else {
        return Ok(false);
    };
    fs::remove_file(&path).map_err(|e| InstallError::io(&path, e))?;
    Ok(true)
}

/// Computes which installed mods, load order, configs, and pinned versions differ when applying
/// `loadout`.
#[must_use]
pub fn preview_loadout(
    mods_dir: &Path,
    loadout: &Loadout,
    installed_mod_ids: &[String],
) -> LoadoutPreview {
    let (current, _) = load_mods_state(mods_dir);
    let mut switch_on = Vec::new();
    let mut switch_off = Vec::new();
    let installed_set: BTreeSet<&str> = installed_mod_ids.iter().map(String::as_str).collect();

    for mod_id in installed_mod_ids {
        let was_off = current.off.contains(mod_id);
        let will_be_off = loadout.off.contains(mod_id);
        match (was_off, will_be_off) {
            (true, false) => switch_on.push(mod_id.clone()),
            (false, true) => switch_off.push(mod_id.clone()),
            _ => {}
        }
    }

    switch_on.sort();
    switch_off.sort();

    let candidates = discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
        .unwrap_or_default()
        .candidates;
    let effective_target_order: Vec<String> = loadout
        .load_order
        .iter()
        .filter(|id| installed_set.contains(id.as_str()))
        .cloned()
        .collect();
    let order_changed =
        order_differs(mods_dir, &effective_target_order, &candidates, &current.off);

    let mut config_changes = Vec::new();
    for (mod_id, desired) in &loadout.configs {
        if !installed_set.contains(mod_id.as_str()) {
            continue;
        }
        let cfg_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
        let current_cfg = fs::read_to_string(&cfg_path).ok();
        if current_cfg.as_deref() != Some(desired.as_str()) {
            config_changes.push(mod_id.clone());
        }
    }

    let installed_versions: BTreeMap<String, String> =
        candidates.into_iter().map(|c| (c.manifest.mod_id, c.manifest.version)).collect();

    let mut version_mismatches = Vec::new();
    let mut missing_mods = Vec::new();
    for (mod_id, pinned) in &loadout.pinned_versions {
        match installed_versions.get(mod_id) {
            Some(installed) if installed != pinned => {
                version_mismatches.push((mod_id.clone(), pinned.clone(), installed.clone()));
            }
            None => missing_mods.push(mod_id.clone()),
            Some(_) => {}
        }
    }

    LoadoutPreview {
        name: loadout.name.clone(),
        switch_on,
        switch_off,
        target_off: loadout.off.clone(),
        target_load_order: effective_target_order,
        order_changed,
        without_order: loadout.load_order.is_empty() && loadout.pinned_versions.len() > 1,
        target_configs: loadout.configs.clone(),
        config_changes,
        version_mismatches,
        missing_mods,
        pinned_versions: loadout.pinned_versions.clone(),
        mod_names: loadout.mod_names.clone(),
        source_links: loadout.source_links.clone(),
    }
}

/// Applies `loadout`'s switches to `FableExtMods/_config/disabled_mods.toml` and returns the previous
/// [`ModsState`].
pub fn apply_loadout(mods_dir: &Path, loadout: &Loadout) -> Result<ModsState, InstallError> {
    let (previous, _) = load_mods_state(mods_dir);
    let next = ModsState {
        schema_version: crate::state::MODS_STATE_SCHEMA_VERSION,
        off: loadout.off.clone(),
    };
    save_mods_state(mods_dir, &next)?;
    Ok(previous)
}

/// Applies a full-state [`Loadout`] (switches + load order + per-mod configs) and returns a
/// [`LoadoutUndoSnapshot`] for one-click rollback.
pub fn apply_full_loadout(
    mods_dir: &Path,
    loadout: &Loadout,
    installed_mod_ids: &[String],
) -> Result<LoadoutUndoSnapshot, InstallError> {
    let (previous_state, _) = load_mods_state(mods_dir);
    let lo_path = mods_dir.join("fablex_load_order.json");
    let previous_load_order_json = fs::read_to_string(&lo_path).ok();

    let installed_set: BTreeSet<&str> = installed_mod_ids.iter().map(String::as_str).collect();
    let mut previous_configs = BTreeMap::new();
    for mod_id in loadout.configs.keys() {
        if installed_set.contains(mod_id.as_str()) && validate_mod_id(mod_id).is_ok() {
            let cfg_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
            previous_configs.insert(mod_id.clone(), fs::read_to_string(&cfg_path).ok());
        }
    }

    let next_state = ModsState {
        schema_version: crate::state::MODS_STATE_SCHEMA_VERSION,
        off: loadout.off.clone(),
    };
    save_mods_state(mods_dir, &next_state)?;

    if !loadout.load_order.is_empty() {
        let mut merged_order: Vec<String> = loadout
            .load_order
            .iter()
            .filter(|id| installed_set.contains(id.as_str()))
            .cloned()
            .collect();
        // Mods that already load in this order by themselves need no order file. One would keep mods
        // that are added to the folder later from loading.
        let candidates = discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
            .unwrap_or_default()
            .candidates;
        let already = previous_load_order_json.is_none()
            && !order_differs(mods_dir, &merged_order, &candidates, &loadout.off);
        let listed: BTreeSet<String> = merged_order.iter().cloned().collect();
        for id in installed_mod_ids {
            if !listed.contains(id) {
                merged_order.push(id.clone());
            }
        }
        if !already {
            save_load_order(mods_dir, &merged_order, None, Some(&loadout.name))?;
        }
    }

    for (mod_id, text) in &loadout.configs {
        if installed_set.contains(mod_id.as_str()) && validate_mod_id(mod_id).is_ok() {
            let cfg_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
            atomic_write(&cfg_path, text.as_bytes())?;
        }
    }

    Ok(LoadoutUndoSnapshot {
        mods_state: previous_state,
        previous_load_order_json,
        previous_configs,
    })
}

/// Restores a previously captured [`LoadoutUndoSnapshot`] (switches, load order, and configs).
pub fn restore_full_snapshot(
    mods_dir: &Path,
    snapshot: &LoadoutUndoSnapshot,
) -> Result<(), InstallError> {
    save_mods_state(mods_dir, &snapshot.mods_state)?;

    let lo_path = mods_dir.join("fablex_load_order.json");
    match &snapshot.previous_load_order_json {
        Some(raw) => {
            // Re-validate before writing back; if it was valid JSON before, write verbatim.
            if LoadOrderFile::from_json_str(raw, None).is_ok() {
                atomic_write(&lo_path, raw.as_bytes())?;
            }
        }
        None => {
            let _ = clear_load_order(mods_dir);
        }
    }

    for (mod_id, prev_cfg) in &snapshot.previous_configs {
        if validate_mod_id(mod_id).is_err() {
            continue;
        }
        let cfg_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
        match prev_cfg {
            Some(text) => atomic_write(&cfg_path, text.as_bytes())?,
            None => {
                if cfg_path.is_file() {
                    let _ = fs::remove_file(&cfg_path);
                }
            }
        }
    }
    Ok(())
}

/// Restores a previously captured [`ModsState`] (used by one-click loadout undo).
pub fn restore_mods_state(mods_dir: &Path, previous: &ModsState) -> Result<(), InstallError> {
    save_mods_state(mods_dir, previous)
}

/// Encodes `loadout` into a compact copy-pasteable share code (`FMM1:<base64url>`).
pub fn encode_loadout_code(loadout: &Loadout) -> Result<String, InstallError> {
    let mut normalized = loadout.clone();
    normalized.name = validate_loadout_name(&loadout.name)?;
    normalized.schema_version = LOADOUT_SCHEMA_VERSION;
    let json = serde_json::to_vec(&normalized)?;
    if json.len() > MAX_SHARE_CODE_BYTES {
        return Err(InstallError::InvalidShareCode(
            "Loadout exceeds maximum share code size (256 KiB).".to_owned(),
        ));
    }
    Ok(format!("{SHARE_CODE_PREFIX}{}", base64url_encode(&json)))
}

/// A decoded share code and what had to be left out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedShareCode {
    /// The loadout, holding only links that passed [`SourceUrl::parse`].
    pub loadout: Loadout,
    /// Links that were refused. The rest of the code is still usable.
    pub dropped_links: Vec<DroppedLink>,
}

/// Decodes and validates a shareable loadout code (`FMM1:<base64url>`).
///
/// Refused links are left out silently; [`decode_share_code`] also reports them.
pub fn decode_loadout_code(code: &str) -> Result<Loadout, InstallError> {
    decode_share_code(code).map(|decoded| decoded.loadout)
}

/// Decodes and validates a shareable loadout code, reporting links that were left out.
pub fn decode_share_code(code: &str) -> Result<DecodedShareCode, InstallError> {
    let trimmed = code.trim();
    let payload = trimmed.strip_prefix(SHARE_CODE_PREFIX).ok_or_else(|| {
        InstallError::InvalidShareCode(
            "This is not a share code. Share codes start with 'FMM1:'.".to_owned(),
        )
    })?;
    let bytes = base64url_decode(payload).map_err(InstallError::InvalidShareCode)?;
    if bytes.len() > MAX_SHARE_CODE_BYTES {
        return Err(InstallError::InvalidShareCode(
            "Share code payload exceeds maximum allowed size.".to_owned(),
        ));
    }
    parse_loadout(&bytes)
}

/// `raw` without line breaks and invisible characters that change how text reads, and not longer
/// than `max` characters. For names and versions from somebody else.
pub(crate) fn clean_text(raw: &str, max: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let kept: String = raw.chars().filter(|c| !hidden(*c)).take(max).collect();
    kept.trim().to_owned()
}

/// Reads and checks a loadout that somebody else made.
pub(crate) fn parse_loadout(bytes: &[u8]) -> Result<DecodedShareCode, InstallError> {
    /// Second look at the links alone, because [`Loadout`] drops refused ones without a word.
    #[derive(Deserialize)]
    struct RawLinks {
        #[serde(default)]
        source_links: serde_json::Value,
    }

    let mut loadout: Loadout = serde_json::from_slice(bytes)?;
    loadout.name = validate_loadout_name(&loadout.name)?;
    loadout.pinned_versions.retain(|id, _| validate_mod_id(id).is_ok());
    for version in loadout.pinned_versions.values_mut() {
        *version = clean_text(version, 40);
    }
    loadout.mod_names.retain(|id, _| validate_mod_id(id).is_ok());
    for name in loadout.mod_names.values_mut() {
        *name = clean_text(name, 80);
    }
    loadout.schema_version = LOADOUT_SCHEMA_VERSION;

    for id in &loadout.off {
        if validate_mod_id(id).is_err() {
            return Err(InstallError::InvalidShareCode(format!(
                "Share code contains invalid mod_id '{id}'."
            )));
        }
    }
    for id in &loadout.load_order {
        if validate_mod_id(id).is_err() {
            return Err(InstallError::InvalidShareCode(format!(
                "Share code contains invalid load-order mod_id '{id}'."
            )));
        }
    }
    for id in loadout.configs.keys() {
        if validate_mod_id(id).is_err() {
            return Err(InstallError::InvalidShareCode(format!(
                "Share code contains invalid config mod_id '{id}'."
            )));
        }
    }
    let raw: RawLinks = serde_json::from_slice(bytes)?;
    Ok(DecodedShareCode {
        loadout,
        dropped_links: check_links(&raw.source_links).1,
    })
}

/// A share code saved as a new loadout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedLoadout {
    /// The loadout as saved, under the name it was saved as.
    pub loadout: Loadout,
    /// Links that were refused. The rest of the code is still usable.
    pub dropped_links: Vec<DroppedLink>,
    /// Name in the code, when it was already in use and the loadout got another one.
    pub renamed_from: Option<String>,
}

/// Decodes a share code and saves it into `FableExtMods/_loadouts/`.
///
/// Never replaces a saved loadout: a name already in use gets a number, such as "Name (2)".
pub fn import_loadout_code(mods_dir: &Path, code: &str) -> Result<ImportedLoadout, InstallError> {
    let DecodedShareCode {
        mut loadout,
        dropped_links,
    } = decode_share_code(code)?;
    let dir = loadouts_dir(mods_dir);
    fs::create_dir_all(&dir).map_err(|e| InstallError::io(&dir, e))?;
    let free = free_loadout_name(mods_dir, &loadout.name);
    let original = std::mem::replace(&mut loadout.name, free);
    write_loadout_to(&dir.join(loadout_filename(&loadout.name)), &loadout)?;
    Ok(ImportedLoadout {
        renamed_from: (original != loadout.name).then_some(original),
        loadout,
        dropped_links,
    })
}

/// `name`, or `name (2)`, `name (3)`… when it is taken, shortened to stay within the limit.
///
/// A name is taken if a saved loadout has it in any letter case, or if its file already exists,
/// even one that can't be read as a loadout.
pub(crate) fn free_loadout_name(mods_dir: &Path, name: &str) -> String {
    let dir = loadouts_dir(mods_dir);
    let used: BTreeSet<String> = list_loadouts(mods_dir)
        .iter()
        .map(|l| l.name.to_lowercase())
        .collect();
    let is_free = |candidate: &str| {
        !used.contains(&candidate.to_lowercase())
            && fs::symlink_metadata(dir.join(loadout_filename(candidate))).is_err()
    };
    let mut candidate = name.to_owned();
    let mut number = 2_u32;
    while !is_free(&candidate) {
        let suffix = format!(" ({number})");
        let base: String = name
            .chars()
            .take(MAX_LOADOUT_NAME_CHARS - suffix.len())
            .collect();
        candidate = format!("{}{suffix}", base.trim_end());
        number += 1;
    }
    candidate
}

/// Exports a timestamped backup `.zip` of `FableExtMods/_config/`, `_loadouts/`, and
/// `fablex_load_order.json` into `FableExtMods/_backups/`.
///
/// Never modifies or deletes any installed mod folders; skips symlinks and files over 16 MiB.
pub fn export_config_backup_zip(mods_dir: &Path) -> Result<PathBuf, InstallError> {
    const MAX_BACKUP_FILE_BYTES: u64 = 16 * 1024 * 1024;

    let backups_dir = mods_dir.join("_backups");
    fs::create_dir_all(&backups_dir).map_err(|e| InstallError::io(&backups_dir, e))?;

    let stamp = utc_rfc3339_now().replace(':', "-");
    let zip_path = backups_dir.join(format!("fmm-config-backup-{stamp}.zip"));
    let file = File::create(&zip_path).map_err(|e| InstallError::io(&zip_path, e))?;
    let mut writer = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let lo_file = mods_dir.join("fablex_load_order.json");
    if lo_file.is_file() {
        if let Ok(bytes) = fs::read(&lo_file) {
            if (bytes.len() as u64) <= MAX_BACKUP_FILE_BYTES {
                let _ = writer.start_file("fablex_load_order.json", opts);
                let _ = writer.write_all(&bytes);
            }
        }
    }

    for folder in ["_config", LOADOUTS_REL_DIR] {
        let dir = mods_dir.join(folder);
        if !dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_BACKUP_FILE_BYTES
            {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Ok(bytes) = fs::read(&path) {
                let entry_name = format!("{folder}/{name}");
                if writer.start_file(entry_name, opts).is_ok() {
                    let _ = writer.write_all(&bytes);
                }
            }
        }
    }

    writer
        .finish()
        .map_err(|e| InstallError::io(&zip_path, std::io::Error::other(e.to_string())))?;
    Ok(zip_path)
}

/// Side-by-side comparison between two saved [`Loadout`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadoutDiff {
    /// Left loadout name.
    pub left_name: String,
    /// Right loadout name.
    pub right_name: String,
    /// Mods enabled in `left` but disabled in `right`.
    pub only_enabled_in_left: Vec<String>,
    /// Mods enabled in `right` but disabled in `left`.
    pub only_enabled_in_right: Vec<String>,
    /// `true` if explicit load orders differ.
    pub order_changed: bool,
    /// Mod IDs whose saved config snapshots differ between `left` and `right`.
    pub config_diffs: Vec<String>,
    /// Pinned version differences: `(mod_id, left_ver, right_ver)`.
    pub version_diffs: Vec<(String, String, String)>,
}

impl LoadoutDiff {
    /// Returns `true` when both loadouts are identical across switches, order, configs, and pins.
    #[must_use]
    pub fn is_identical(&self) -> bool {
        self.only_enabled_in_left.is_empty()
            && self.only_enabled_in_right.is_empty()
            && !self.order_changed
            && self.config_diffs.is_empty()
            && self.version_diffs.is_empty()
    }
}

/// Compares two [`Loadout`] snapshots across switches, load order, configs, and pinned versions.
#[must_use]
pub fn diff_loadouts(left: &Loadout, right: &Loadout, installed_ids: &[String]) -> LoadoutDiff {
    let mut universe: BTreeSet<String> = installed_ids.iter().cloned().collect();
    universe.extend(left.off.iter().cloned());
    universe.extend(right.off.iter().cloned());
    universe.extend(left.load_order.iter().cloned());
    universe.extend(right.load_order.iter().cloned());
    universe.extend(left.pinned_versions.keys().cloned());
    universe.extend(right.pinned_versions.keys().cloned());

    let mut only_enabled_in_left = Vec::new();
    let mut only_enabled_in_right = Vec::new();
    for id in &universe {
        let l_off = left.off.contains(id);
        let r_off = right.off.contains(id);
        if !l_off && r_off {
            only_enabled_in_left.push(id.clone());
        } else if l_off && !r_off {
            only_enabled_in_right.push(id.clone());
        }
    }

    let order_changed = left.load_order != right.load_order;

    let mut all_cfg_ids: BTreeSet<&str> = left.configs.keys().map(String::as_str).collect();
    all_cfg_ids.extend(right.configs.keys().map(String::as_str));
    let mut config_diffs = Vec::new();
    for id in all_cfg_ids {
        if left.configs.get(id) != right.configs.get(id) {
            config_diffs.push(id.to_owned());
        }
    }

    let mut all_ver_ids: BTreeSet<&str> = left.pinned_versions.keys().map(String::as_str).collect();
    all_ver_ids.extend(right.pinned_versions.keys().map(String::as_str));
    let mut version_diffs = Vec::new();
    for id in all_ver_ids {
        let lv = left
            .pinned_versions
            .get(id)
            .map(String::as_str)
            .unwrap_or("—");
        let rv = right
            .pinned_versions
            .get(id)
            .map(String::as_str)
            .unwrap_or("—");
        if lv != rv {
            version_diffs.push((id.to_owned(), lv.to_owned(), rv.to_owned()));
        }
    }

    LoadoutDiff {
        left_name: left.name.clone(),
        right_name: right.name.clone(),
        only_enabled_in_left,
        only_enabled_in_right,
        order_changed,
        config_diffs,
        version_diffs,
    }
}

/// Returns the first saved [`Loadout`] whose switches, load order, and config overrides match the
/// active `FableExtMods/` state with zero pending changes.
#[must_use]
pub fn find_matching_loadout<'a>(
    mods_dir: &Path,
    loadouts: &'a [Loadout],
    installed_ids: &[String],
) -> Option<&'a Loadout> {
    loadouts
        .iter()
        .find(|lo| preview_loadout(mods_dir, lo, installed_ids).is_empty())
}

/// Writes a `.fmmpack.zip` as earlier versions of the app did.
///
/// The app no longer makes these, because they hold other people's mods and every saved loadout.
/// It still opens them, and the tests need some to open. Use [`export_setup_backup`] instead.
#[doc(hidden)]
pub fn export_portable_modpack_zip(
    mods_dir: &Path,
    pack_name: &str,
    include_sandboxed_mods: bool,
    include_source_links: bool,
) -> Result<PathBuf, InstallError> {
    write_setup_zip(mods_dir, pack_name, include_sandboxed_mods, include_source_links, false)
        .map(|backup| backup.path)
}

/// A backup that [`export_setup_backup`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupBackup {
    /// The file.
    pub path: PathBuf,
    /// Folders in the library that are not in it, because they can't be read as a mod.
    pub left_out: Vec<String>,
}

/// Puts the player's whole setup into one private file in `FableExtMods/_backups/`: every mod,
/// also those with DLLs, which are on, their order, settings and links, and all saved loadouts.
///
/// [`crate::prepare_modpack`] opens it again. The file is for the player's own PCs. It holds other
/// people's mods, so its name and a note inside say not to pass it on.
pub fn export_setup_backup(mods_dir: &Path) -> Result<SetupBackup, InstallError> {
    let today = utc_rfc3339_now().chars().take(10).collect::<String>();
    write_setup_zip(mods_dir, &format!("My setup {today}"), true, true, true)
}

fn write_setup_zip(
    mods_dir: &Path,
    pack_name: &str,
    include_mods: bool,
    include_source_links: bool,
    is_backup: bool,
) -> Result<SetupBackup, InstallError> {
    let clean_name = validate_loadout_name(pack_name)?;
    let backups_dir = mods_dir.join("_backups");
    fs::create_dir_all(&backups_dir).map_err(|e| InstallError::io(&backups_dir, e))?;

    let (state, _) = load_mods_state(mods_dir);
    let discovered =
        discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
            .unwrap_or_default();
    let load_order = read_load_order_ids(mods_dir)
        .or_else(|| is_backup.then(|| automatic_order(&discovered.candidates, &state.off)))
        .unwrap_or_default();

    let mut pinned_versions = BTreeMap::new();
    let mut configs = BTreeMap::new();
    let mut mod_names = BTreeMap::new();
    let mut source_links = BTreeMap::new();
    let mut mod_dirs_to_pack: Vec<(String, PathBuf)> = Vec::new();
    for cand in discovered.candidates {
        let mod_id = cand.manifest.mod_id.clone();
        pinned_versions.insert(mod_id.clone(), cand.manifest.version.clone());
        mod_names.insert(mod_id.clone(), cand.manifest.name.clone());
        if include_source_links {
            if let Some(url) = source_url_of(cand.mod_dir.as_deref()) {
                source_links.insert(mod_id.clone(), url);
            }
        }
        let cfg_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
        if let Ok(text) = fs::read_to_string(&cfg_path) {
            configs.insert(mod_id.clone(), text);
        }
        if !include_mods || (!is_backup && cand.manifest.has_native_plugins()) {
            continue;
        }
        if let Some(dir) = cand.mod_dir {
            let programs = || !crate::find_program_files(&dir, Some(&cand.manifest)).is_empty();
            if is_backup || !(programs() || crate::archive::has_files_under_plugins_dir(&dir)) {
                mod_dirs_to_pack.push((mod_id, dir));
            }
        }
    }
    let left_out = if is_backup {
        folders_except(mods_dir, &mod_dirs_to_pack)
    } else {
        Vec::new()
    };

    let loadout = Loadout {
        schema_version: LOADOUT_SCHEMA_VERSION,
        name: clean_name.clone(),
        off: state.off,
        load_order,
        pinned_versions,
        configs,
        mod_names,
        source_links,
    };
    // The settings of many mods do not fit in a share code. The pack has them anyway.
    let share_code = encode_loadout_code(&loadout).unwrap_or_default();

    let slug: String = clean_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "modpack" } else { slug };
    let stamp = utc_rfc3339_now().replace(':', "-");
    let file_name = if is_backup {
        format!("private-setup-{stamp}{}", crate::modpack::SETUP_BACKUP_ENDING)
    } else {
        format!("{slug}-{stamp}{}", crate::modpack::MODPACK_ENDING)
    };
    let zip_path = backups_dir.join(&file_name);
    let manifest_json = serde_json::json!({
        "schema_version": crate::modpack::MODPACK_SCHEMA_VERSION,
        "pack_name": clean_name,
        "exported_at": utc_rfc3339_now(),
        "includes_sandboxed_mods": include_mods,
        "share_code": share_code,
        "loadout": loadout,
    });
    let bytes = serde_json::to_vec_pretty(&manifest_json)?;
    crate::modpack::check_description_size(&bytes)?;

    // Under a hidden name until it is complete, so half a backup never looks like a whole one.
    let unfinished = backups_dir.join(format!(".{file_name}"));
    let result = (|| {
        let failed = |e: std::io::Error| InstallError::io(&unfinished, e);
        let mut writer = ZipWriter::new(File::create(&unfinished).map_err(failed)?);
        crate::modpack::add_file(&mut writer, crate::modpack::MODPACK_FILE, &bytes)
            .map_err(failed)?;
        if is_backup {
            let note = crate::modpack::BACKUP_NOTE.as_bytes();
            crate::modpack::add_file(&mut writer, crate::modpack::BACKUP_NOTE_FILE, note)
                .map_err(failed)?;
        }
        let order_file = mods_dir.join("fablex_load_order.json");
        if order_file.is_file() {
            let bytes = fs::read(&order_file).map_err(|e| InstallError::io(&order_file, e))?;
            crate::modpack::add_file(&mut writer, "fablex_load_order.json", &bytes)
                .map_err(failed)?;
        }
        let mut folders = vec![
            ("_config".to_owned(), mods_dir.join("_config")),
            (LOADOUTS_REL_DIR.to_owned(), mods_dir.join(LOADOUTS_REL_DIR)),
        ];
        folders.retain(|(_, dir)| dir.is_dir());
        folders.extend(mod_dirs_to_pack.into_iter().map(|(id, dir)| (format!("mods/{id}"), dir)));
        for (folder, dir) in folders {
            // Without one of its files it would not be the same mod, so any failure ends it all.
            crate::modpack::add_folder(&mut writer, &dir, &folder, include_source_links)?;
        }
        writer.finish().map_err(|e| failed(std::io::Error::other(e.to_string())))?;
        fs::rename(&unfinished, &zip_path).map_err(|e| InstallError::io(&zip_path, e))
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&unfinished);
        return Err(err);
    }
    Ok(SetupBackup { path: zip_path, left_out })
}

/// Folders for mods in the library that are not in `packed`.
fn folders_except(mods_dir: &Path, packed: &[(String, PathBuf)]) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(mods_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !packed.iter().any(|(_, dir)| dir == path))
        .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .filter(|name| !name.starts_with(['_', '.']))
        .collect();
    names.sort();
    names
}

/// A loadout file or install record without its links, or `None` if it is not a JSON object.
pub(crate) fn without_links(json: &[u8]) -> Option<Vec<u8>> {
    let mut value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let fields = value.as_object_mut()?;
    fields.remove("source_links");
    fields.remove("source_url");
    serde_json::to_vec_pretty(&value).ok()
}

fn validate_loadout_name(raw: &str) -> Result<String, InstallError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(InstallError::InvalidLoadoutName(
            "Enter a name for the loadout.".to_owned(),
        ));
    }
    if trimmed.chars().count() > MAX_LOADOUT_NAME_CHARS {
        return Err(InstallError::InvalidLoadoutName(format!(
            "Loadout name cannot exceed {MAX_LOADOUT_NAME_CHARS} characters."
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(InstallError::InvalidLoadoutName(
            "Loadout name cannot contain control characters.".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn find_loadout_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(loadout) = serde_json::from_str::<Loadout>(&raw) {
            if loadout.name.trim().eq_ignore_ascii_case(name) {
                return Some(path);
            }
        }
    }
    None
}

pub(crate) fn loadout_filename(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    // FNV-1a 64-bit hash prevents collisions for Unicode names and avoids Windows reserved names.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.to_ascii_lowercase().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    if slug.is_empty() {
        format!("loadout-{hash:08x}.json")
    } else {
        format!("{slug}-{hash:08x}.json")
    }
}

const B64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(crate) fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

pub(crate) fn base64url_decode(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    if clean.len() % 4 == 1 {
        return Err("Malformed share code length.".to_owned());
    }
    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    for chunk in clean.chunks(4) {
        let mut vals = [0u32; 4];
        for (i, &b) in chunk.iter().enumerate() {
            vals[i] = match b {
                b'A'..=b'Z' => u32::from(b - b'A'),
                b'a'..=b'z' => u32::from(b - b'a' + 26),
                b'0'..=b'9' => u32::from(b - b'0' + 52),
                b'-' | b'+' => 62,
                b'_' | b'/' => 63,
                _ => return Err("Share code contains invalid base64 character.".to_owned()),
            };
        }
        let triple = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push(((triple >> 16) & 0xff) as u8);
        if chunk.len() > 2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if chunk.len() > 3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::set_mod_enabled;
    use tempfile::TempDir;

    #[test]
    fn saves_previews_applies_and_undoes_loadout() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(mods_dir.join("mod_a")).unwrap();
        fs::create_dir_all(mods_dir.join("mod_b")).unwrap();

        let saved = save_loadout(&mods_dir, "Exploration").unwrap();
        assert_eq!(saved.name, "Exploration");
        assert!(saved.off.is_empty());

        set_mod_enabled(&mods_dir, "mod_a", false).unwrap();
        let list = list_loadouts(&mods_dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Exploration");

        let installed = vec!["mod_a".to_owned(), "mod_b".to_owned()];
        let preview = preview_loadout(&mods_dir, &list[0], &installed);
        assert_eq!(preview.switch_on, vec!["mod_a"]);
        assert!(preview.switch_off.is_empty());

        let undo = apply_loadout(&mods_dir, &list[0]).unwrap();
        assert!(undo.off.contains("mod_a"));
        let (after, _) = load_mods_state(&mods_dir);
        assert!(!after.off.contains("mod_a"));

        restore_mods_state(&mods_dir, &undo).unwrap();
        let (restored, _) = load_mods_state(&mods_dir);
        assert!(restored.off.contains("mod_a"));

        assert!(delete_loadout(&mods_dir, "Exploration").unwrap());
        assert!(list_loadouts(&mods_dir).is_empty());
    }

    #[test]
    fn encodes_decodes_and_applies_full_state_share_code_with_undo() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        for (id, ver) in [("mod_a", "1.0.0"), ("mod_b", "2.1.0")] {
            fs::create_dir_all(mods_dir.join(id)).unwrap();
            fs::write(
                mods_dir.join(id).join("manifest.json"),
                format!(
                    r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"{ver}"}}"#
                ),
            )
            .unwrap();
        }
        fs::create_dir_all(mods_dir.join("_config")).unwrap();
        fs::write(mods_dir.join("_config/mod_a.toml"), "god_mode = true\n").unwrap();
        save_load_order(&mods_dir, &["mod_b".to_owned(), "mod_a".to_owned()], None, None).unwrap();

        let saved = save_loadout(&mods_dir, "Hero Build").unwrap();
        assert_eq!(saved.load_order, vec!["mod_b", "mod_a"]);
        assert_eq!(saved.pinned_versions.get("mod_b").map(String::as_str), Some("2.1.0"));
        assert_eq!(
            saved.configs.get("mod_a").map(String::as_str),
            Some("god_mode = true\n")
        );

        let code = encode_loadout_code(&saved).unwrap();
        assert!(code.starts_with(SHARE_CODE_PREFIX));
        let decoded = decode_loadout_code(&code).unwrap();
        assert_eq!(decoded, saved);

        // Mutate state, then restore via full-state apply and undo.
        fs::write(mods_dir.join("_config/mod_a.toml"), "god_mode = false\n").unwrap();
        set_mod_enabled(&mods_dir, "mod_a", false).unwrap();
        save_load_order(&mods_dir, &["mod_a".to_owned(), "mod_b".to_owned()], None, None).unwrap();

        let installed = vec!["mod_a".to_owned(), "mod_b".to_owned()];
        let preview = preview_loadout(&mods_dir, &decoded, &installed);
        assert!(preview.order_changed);
        assert_eq!(preview.config_changes, vec!["mod_a"]);

        let snap = apply_full_loadout(&mods_dir, &decoded, &installed).unwrap();
        assert_eq!(
            fs::read_to_string(mods_dir.join("_config/mod_a.toml")).unwrap(),
            "god_mode = true\n"
        );
        assert_eq!(
            read_load_order_ids(&mods_dir).unwrap(),
            vec!["mod_b".to_owned(), "mod_a".to_owned()]
        );

        restore_full_snapshot(&mods_dir, &snap).unwrap();
        assert_eq!(
            fs::read_to_string(mods_dir.join("_config/mod_a.toml")).unwrap(),
            "god_mode = false\n"
        );
        assert_eq!(
            read_load_order_ids(&mods_dir).unwrap(),
            vec!["mod_a".to_owned(), "mod_b".to_owned()]
        );
    }

    /// A library of mods, each with the mod it needs, if any.
    fn library(tmp: &TempDir, name: &str, mods: &[(&str, &str)]) -> PathBuf {
        let mods_dir = tmp.path().join(name);
        for (id, needs) in mods {
            let mut manifest = serde_json::json!({
                "schema_version": 1, "mod_id": id, "name": id, "version": "1.0.0",
            });
            if !needs.is_empty() {
                manifest["dependencies"] = serde_json::json!({ *needs: "*" });
            }
            fs::create_dir_all(mods_dir.join(id)).unwrap();
            fs::write(mods_dir.join(id).join("manifest.json"), manifest.to_string()).unwrap();
        }
        mods_dir
    }

    fn owned(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_loadout_brings_back_an_order_that_was_never_changed_by_hand() {
        let tmp = TempDir::new().unwrap();
        // `alpha` needs `zeta`, so this is not the order of the alphabet.
        let mods_dir = library(&tmp, "mine", &[("alpha", "zeta"), ("mid", ""), ("zeta", "")]);
        let ids = owned(&["alpha", "mid", "zeta"]);
        set_mod_enabled(&mods_dir, "mid", false).unwrap();
        let saved = save_loadout(&mods_dir, "Start").unwrap();
        assert_eq!(saved.load_order, ["mid", "zeta", "alpha"], "also the mod that is off");
        let list = [saved.clone()];
        assert!(find_matching_loadout(&mods_dir, &list, &ids).is_some(), "in use right away");

        // Only a switch changed. The order stays automatic.
        set_mod_enabled(&mods_dir, "mid", true).unwrap();
        let preview = preview_loadout(&mods_dir, &saved, &ids);
        assert!(!preview.is_empty() && !preview.order_changed && !preview.without_order);
        apply_full_loadout(&mods_dir, &saved, &ids).unwrap();
        assert!(read_load_order_ids(&mods_dir).is_none());

        let changed = owned(&["zeta", "alpha", "mid"]);
        save_load_order(&mods_dir, &changed, None, None).unwrap();
        assert!(find_matching_loadout(&mods_dir, &list, &ids).is_none());
        assert!(preview_loadout(&mods_dir, &saved, &ids).order_changed);
        let undo = apply_full_loadout(&mods_dir, &saved, &ids).unwrap();
        assert_eq!(read_load_order_ids(&mods_dir).unwrap(), saved.load_order);
        assert!(find_matching_loadout(&mods_dir, &list, &ids).is_some());
        restore_full_snapshot(&mods_dir, &undo).unwrap();
        assert_eq!(read_load_order_ids(&mods_dir).unwrap(), changed);
    }

    #[test]
    fn a_mod_that_is_off_does_not_change_the_saved_order_of_the_others() {
        let tmp = TempDir::new().unwrap();
        // With `bravo` on, `alpha` has to wait for it and for `zeta`.
        let mods_dir =
            library(&tmp, "mine", &[("alpha", "bravo"), ("bravo", "zeta"), ("mid", ""), ("zeta", "")]);
        set_mod_enabled(&mods_dir, "bravo", false).unwrap();
        let saved = save_loadout(&mods_dir, "Start").unwrap();
        assert_eq!(saved.load_order, ["alpha", "mid", "zeta", "bravo"]);
    }

    #[test]
    fn share_codes_carry_the_order_and_older_ones_leave_yours_alone() {
        let tmp = TempDir::new().unwrap();
        let theirs = library(&tmp, "theirs", &[("alpha", "zeta"), ("zeta", "")]);
        let sent = save_loadout(&theirs, "Theirs").unwrap();
        let mine = library(&tmp, "mine", &[("alpha", "zeta"), ("own", ""), ("zeta", "")]);
        let ids = owned(&["alpha", "own", "zeta"]);

        // The mods load like that here too. A mod the code does not know makes no difference.
        let code = encode_loadout_code(&sent).unwrap();
        let got = import_loadout_code(&mine, &code).unwrap().loadout;
        assert_eq!(got.load_order, ["zeta", "alpha"]);
        assert!(!preview_loadout(&mine, &got, &ids).order_changed);
        let changed = owned(&["alpha", "own", "zeta"]);
        save_load_order(&mine, &changed, None, None).unwrap();
        assert!(preview_loadout(&mine, &got, &ids).order_changed);
        apply_full_loadout(&mine, &got, &ids).unwrap();
        assert_eq!(read_load_order_ids(&mine).unwrap(), ["zeta", "alpha", "own"]);

        let old = Loadout { name: "Old".to_owned(), load_order: Vec::new(), ..sent };
        let got = import_loadout_code(&mine, &encode_loadout_code(&old).unwrap()).unwrap().loadout;
        save_load_order(&mine, &changed, None, None).unwrap();
        let preview = preview_loadout(&mine, &got, &ids);
        assert!(preview.without_order && !preview.order_changed);
        apply_full_loadout(&mine, &got, &ids).unwrap();
        assert_eq!(read_load_order_ids(&mine).unwrap(), changed);
    }

    #[test]
    fn handles_unicode_and_reserved_names_safely() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();

        save_loadout(&mods_dir, "CON").unwrap();
        save_loadout(&mods_dir, "日本語プロファイル").unwrap();
        assert!(save_loadout(&mods_dir, "   ").is_err());

        let list = list_loadouts(&mods_dir);
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn exports_config_and_loadouts_backup_zip() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(mods_dir.join("_config")).unwrap();
        fs::write(mods_dir.join("_config/mod_a.toml"), "speed = 2.0\n").unwrap();
        save_load_order(&mods_dir, &["mod_a".to_owned()], None, None).unwrap();
        save_loadout(&mods_dir, "Main").unwrap();

        let zip_path = export_config_backup_zip(&mods_dir).unwrap();
        assert!(zip_path.is_file());
        let file = File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert!(names.contains(&"fablex_load_order.json".to_owned()));
        assert!(names.contains(&"_config/mod_a.toml".to_owned()));
        assert!(names.iter().any(|n| n.starts_with(LOADOUTS_REL_DIR)));
    }

    #[test]
    fn diffs_loadouts_matches_active_and_exports_portable_modpack() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        for (id, ver) in [("mod_a", "1.0.0"), ("mod_b", "2.0.0")] {
            let dir = mods_dir.join(id);
            fs::create_dir_all(dir.join("scripts")).unwrap();
            fs::write(
                dir.join("manifest.json"),
                format!(
                    r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"{ver}"}}"#
                ),
            )
            .unwrap();
            fs::write(dir.join("scripts/init.lua"), "-- ok\n").unwrap();
        }
        fs::create_dir_all(mods_dir.join("_config")).unwrap();
        fs::write(mods_dir.join("_config/mod_a.toml"), "speed = 1.5\n").unwrap();
        let lo1 = save_loadout(&mods_dir, "Full").unwrap();
        set_mod_enabled(&mods_dir, "mod_b", false).unwrap();
        fs::write(mods_dir.join("_config/mod_a.toml"), "speed = 2.0\n").unwrap();
        let lo2 = save_loadout(&mods_dir, "Lite").unwrap();

        let installed = vec!["mod_a".to_owned(), "mod_b".to_owned()];
        let diff = diff_loadouts(&lo1, &lo2, &installed);
        assert_eq!(diff.only_enabled_in_left, vec!["mod_b".to_owned()]);
        assert!(diff.only_enabled_in_right.is_empty());
        assert_eq!(diff.config_diffs, vec!["mod_a".to_owned()]);

        let list = list_loadouts(&mods_dir);
        let matched = find_matching_loadout(&mods_dir, &list, &installed).unwrap();
        assert_eq!(matched.name, "Lite");

        let pack_zip = export_portable_modpack_zip(&mods_dir, "My Albion Pack", true, true).unwrap();
        assert!(pack_zip.is_file());
        let file = File::open(&pack_zip).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert!(names.contains(&"fmm-modpack.json".to_owned()));
        assert!(names.contains(&"mods/mod_a/manifest.json".to_owned()));
    }

    fn code_named(name: &str, off: &str) -> String {
        encode_loadout_code(&Loadout {
            schema_version: LOADOUT_SCHEMA_VERSION,
            name: name.to_owned(),
            off: BTreeSet::from([off.to_owned()]),
            load_order: Vec::new(),
            pinned_versions: BTreeMap::new(),
            mod_names: BTreeMap::new(),
            configs: BTreeMap::new(),
            source_links: BTreeMap::new(),
        })
        .unwrap()
    }

    fn saved_names(mods_dir: &Path) -> Vec<String> {
        list_loadouts(mods_dir).into_iter().map(|l| l.name).collect()
    }

    #[test]
    fn importing_never_replaces_a_saved_loadout() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let mine = save_loadout(dir, "Exploration").unwrap();

        // The second name differs only in case, the third also has spaces around it.
        for (name, saved_as) in [
            ("Exploration", "Exploration (2)"),
            ("EXPLORATION", "EXPLORATION (3)"),
            ("  exploration ", "exploration (4)"),
        ] {
            let imported = import_loadout_code(dir, &code_named(name, "theirs")).unwrap();
            assert_eq!(imported.loadout.name, saved_as);
        }
        let saved = list_loadouts(dir);
        assert_eq!(saved.len(), 4);
        assert!(saved.contains(&mine));

        let free = import_loadout_code(dir, &code_named("Combat", "theirs")).unwrap();
        assert_eq!(free.loadout.name, "Combat");
    }

    #[test]
    fn importing_treats_names_that_differ_only_in_accented_case_as_taken() {
        let tmp = TempDir::new().unwrap();
        save_loadout(tmp.path(), "\u{c9}t\u{e9}").unwrap();
        let imported =
            import_loadout_code(tmp.path(), &code_named("\u{e9}t\u{e9}", "theirs")).unwrap();
        assert_eq!(imported.loadout.name, "\u{e9}t\u{e9} (2)");
        assert_eq!(saved_names(tmp.path()).len(), 2);
    }

    #[test]
    fn importing_does_not_replace_a_file_it_cannot_read_as_a_loadout() {
        let tmp = TempDir::new().unwrap();
        let dir = loadouts_dir(tmp.path());
        fs::create_dir_all(&dir).unwrap();
        let damaged = dir.join(loadout_filename("Exploration"));
        fs::write(&damaged, "{ damaged").unwrap();
        let imported =
            import_loadout_code(tmp.path(), &code_named("Exploration", "theirs")).unwrap();
        assert_eq!(imported.loadout.name, "Exploration (2)");
        assert_eq!(fs::read_to_string(&damaged).unwrap(), "{ damaged");
    }

    #[test]
    fn importing_shortens_a_long_name_to_fit_the_number() {
        let tmp = TempDir::new().unwrap();
        let long = "\u{e9}".repeat(MAX_LOADOUT_NAME_CHARS);
        save_loadout(tmp.path(), &long).unwrap();
        let imported = import_loadout_code(tmp.path(), &code_named(&long, "theirs")).unwrap();
        let want = format!("{} (2)", "\u{e9}".repeat(MAX_LOADOUT_NAME_CHARS - 4));
        assert_eq!(imported.loadout.name, want);
        assert_eq!(saved_names(tmp.path()).len(), 2);
    }
}
