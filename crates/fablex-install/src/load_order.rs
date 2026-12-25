//! Explicit load-order persistence (`fablex_load_order.json`), collapsible category separators
//! (`_config/fmm_layout.json`), and one-click transitive dependency resolution.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fablex_scene::{
    discover_mods_dir_with_options, split_interface_name, LoadOrderEntry, LoadOrderFile,
    LoadOrderGenerator, ManifestParseOptions, LOAD_ORDER_SCHEMA_VERSION,
};
use fablex_sdk::validate_mod_id;
use serde::{Deserialize, Serialize};

use crate::error::InstallError;
use crate::state::{atomic_write, load_mods_state, save_mods_state};

/// Layout metadata file storing collapsible category dividers inside `FableExtMods/_config/`.
pub const LAYOUT_FILE: &str = "fmm_layout.json";

/// Schema version for [`ModLayout`].
pub const LAYOUT_SCHEMA_VERSION: u32 = 1;

/// A collapsible category divider shown in the mod list (MO2-style separator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategorySeparator {
    /// Stable identifier (slug).
    pub id: String,
    /// Display title shown in the divider header.
    pub title: String,
    /// Whether mods assigned to this category are currently collapsed in the UI.
    #[serde(default)]
    pub collapsed: bool,
    /// Optional accent color key (`"emerald"`, `"gold"`, `"blue"`, `"purple"`, `"coral"`, `"slate"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Persistent user pin forcing a mod toward the start or end of load order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadOrderPin {
    /// Keep near the top of load order (loads early, overridden by later mods).
    Top,
    /// Keep near the bottom of load order (loads late, wins file overrides).
    Bottom,
}

/// Custom user ordering rule: `mod_id` must load after `after_mod_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadOrderRule {
    /// Mod that must load later (higher priority).
    pub mod_id: String,
    /// Mod that must load earlier.
    pub after_mod_id: String,
}

/// Persistent UI category organization, favorites, personal mod notes, and load-order rules
/// (`FableExtMods/_config/fmm_layout.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModLayout {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Ordered category separators.
    pub separators: Vec<CategorySeparator>,
    /// Assignment from `mod_id` to `CategorySeparator.id`.
    pub mod_categories: BTreeMap<String, String>,
    /// Mod IDs starred as favorites by the user.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub favorites: BTreeSet<String>,
    /// Personal user notes attached to a `mod_id`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, String>,
    /// User-pinned top/bottom load-order anchors respected by Auto-Sort.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pinned_positions: BTreeMap<String, LoadOrderPin>,
    /// Custom user `mod_id must load after after_mod_id` rules respected by Auto-Sort.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_rules: Vec<LoadOrderRule>,
}

impl Default for ModLayout {
    fn default() -> Self {
        Self {
            schema_version: LAYOUT_SCHEMA_VERSION,
            separators: Vec::new(),
            mod_categories: BTreeMap::new(),
            favorites: BTreeSet::new(),
            notes: BTreeMap::new(),
            pinned_positions: BTreeMap::new(),
            after_rules: Vec::new(),
        }
    }
}

impl ModLayout {
    /// Starter category separators recommended for organizing large *Fable* mod lists.
    #[must_use]
    pub fn default_separators() -> Vec<CategorySeparator> {
        [
            ("core_frameworks", "Core Frameworks", "emerald"),
            ("gameplay", "Gameplay", "gold"),
            ("npcs_world", "NPCs & World", "blue"),
            ("ui", "UI", "purple"),
            ("visuals", "Visuals", "coral"),
        ]
        .into_iter()
        .map(|(id, title, color)| CategorySeparator {
            id: id.to_owned(),
            title: title.to_owned(),
            collapsed: false,
            color: Some(color.to_owned()),
        })
        .collect()
    }
}

/// Transitive dependency status for a single installed mod.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyResolution {
    /// Installed required dependencies (or interface providers) that are currently switched OFF.
    pub disabled_deps: Vec<String>,
    /// Required dependencies (or interface providers) that are not installed at all.
    pub missing_deps: Vec<String>,
}

impl DependencyResolution {
    /// Returns `true` when every required dependency is installed and switched ON.
    #[must_use]
    pub fn is_satisfied(&self) -> bool {
        self.disabled_deps.is_empty() && self.missing_deps.is_empty()
    }
}

/// Path to `FableExtMods/fablex_load_order.json`.
#[must_use]
pub fn load_order_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join("fablex_load_order.json")
}

/// Reads the ordered list of `mod_id`s from `FableExtMods/fablex_load_order.json`, if present.
#[must_use]
pub fn read_load_order_ids(mods_dir: &Path) -> Option<Vec<String>> {
    let path = load_order_path(mods_dir);
    let mut file = LoadOrderFile::from_file(&path).ok()?;
    file.mods.sort_by_key(|e| e.priority);
    Some(file.mods.into_iter().map(|e| e.mod_id).collect())
}

/// Writes a strict schema-validated `FableExtMods/fablex_load_order.json` atomically.
///
/// Every entry is written with `enabled: true` so `FableExtMods/_config/disabled_mods.toml`
/// remains the single authoritative player on/off switch while this file controls priority order.
pub fn save_load_order(
    mods_dir: &Path,
    ordered_mod_ids: &[String],
    game_root: Option<&Path>,
    profile: Option<&str>,
) -> Result<LoadOrderFile, InstallError> {
    let mut seen = BTreeSet::new();
    let mut entries = Vec::with_capacity(ordered_mod_ids.len());
    for mod_id in ordered_mod_ids {
        if validate_mod_id(mod_id).is_err() || !seen.insert(mod_id.as_str()) {
            continue;
        }
        entries.push(LoadOrderEntry {
            mod_id: mod_id.clone(),
            enabled: true,
            priority: entries.len() as u64,
            staging_dir: None,
            real_path: None,
            source_mod_name: None,
        });
    }

    let doc = LoadOrderFile {
        schema_uri: None,
        schema_version: LOAD_ORDER_SCHEMA_VERSION,
        generated_by: LoadOrderGenerator::Standalone,
        generated_at: utc_rfc3339_now(),
        profile: profile
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        game_root: game_root.map(|p| p.display().to_string()),
        mods: entries,
    };

    doc.validate().map_err(|reason| InstallError::InvalidManifest {
        path: load_order_path(mods_dir),
        reason,
    })?;

    let mut bytes = serde_json::to_vec_pretty(&doc)?;
    bytes.push(b'\n');
    atomic_write(&load_order_path(mods_dir), &bytes)?;
    Ok(doc)
}

/// Removes `FableExtMods/fablex_load_order.json` so FableExt reverts to automatic solver order.
pub fn clear_load_order(mods_dir: &Path) -> Result<bool, InstallError> {
    let path = load_order_path(mods_dir);
    if !path.is_file() {
        return Ok(false);
    }
    fs::remove_file(&path).map_err(|e| InstallError::io(&path, e))?;
    Ok(true)
}

/// Loads `FableExtMods/_config/fmm_layout.json` (defaults cleanly when absent or unreadable).
#[must_use]
pub fn load_layout(mods_dir: &Path) -> ModLayout {
    let path = mods_dir.join("_config").join(LAYOUT_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return ModLayout::default();
    };
    serde_json::from_str::<ModLayout>(&raw).unwrap_or_default()
}

/// Saves `FableExtMods/_config/fmm_layout.json` atomically.
pub fn save_layout(mods_dir: &Path, layout: &ModLayout) -> Result<(), InstallError> {
    let mut normalized = layout.clone();
    normalized.schema_version = LAYOUT_SCHEMA_VERSION;
    let mut bytes = serde_json::to_vec_pretty(&normalized)?;
    bytes.push(b'\n');
    atomic_write(&mods_dir.join("_config").join(LAYOUT_FILE), &bytes)
}

/// Computes transitive disabled and missing required dependencies for `mod_id`.
#[must_use]
pub fn inspect_mod_dependencies(mods_dir: &Path, mod_id: &str) -> DependencyResolution {
    let discovered =
        discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
            .unwrap_or_default();
    let (state, _) = load_mods_state(mods_dir);

    let mut by_id = BTreeMap::new();
    for cand in discovered.candidates {
        by_id.insert(cand.manifest.mod_id.clone(), cand.manifest);
    }

    let mut visited = BTreeSet::new();
    let mut stack = vec![mod_id.to_owned()];
    let mut disabled = BTreeSet::new();
    let mut missing = BTreeSet::new();

    while let Some(cur) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        let Some(mf) = by_id.get(&cur) else {
            continue;
        };

        let mut reqs: BTreeSet<String> = mf.dependencies.keys().cloned().collect();
        for iface in mf.requires_interfaces.keys() {
            if let Ok((provider, _)) = split_interface_name(iface) {
                if provider != cur {
                    reqs.insert(provider.to_owned());
                }
            }
        }

        for dep in reqs {
            if dep == mod_id {
                continue;
            }
            if by_id.contains_key(&dep) {
                if state.off.contains(&dep) {
                    disabled.insert(dep.clone());
                }
                stack.push(dep);
            } else {
                missing.insert(dep);
            }
        }
    }

    DependencyResolution {
        disabled_deps: disabled.into_iter().collect(),
        missing_deps: missing.into_iter().collect(),
    }
}

/// One-click dependency resolution: switches ON `mod_id` and all of its transitively required
/// installed dependencies in `FableExtMods/_config/disabled_mods.toml`.
///
/// Returns the sorted list of mod IDs that were newly switched ON.
pub fn enable_with_dependencies(mods_dir: &Path, mod_id: &str) -> Result<Vec<String>, InstallError> {
    let res = inspect_mod_dependencies(mods_dir, mod_id);
    let (mut state, _) = load_mods_state(mods_dir);
    let mut enabled_now = Vec::new();

    if state.off.remove(mod_id) {
        enabled_now.push(mod_id.to_owned());
    }
    for dep in res.disabled_deps {
        if state.off.remove(&dep) {
            enabled_now.push(dep);
        }
    }
    if !enabled_now.is_empty() {
        save_mods_state(mods_dir, &state)?;
    }
    enabled_now.sort();
    Ok(enabled_now)
}

/// Complete dependency relationship graph across all installed mods in `FableExtMods/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyGraph {
    /// Direct required dependencies (including interface providers) for each installed mod.
    pub requires: BTreeMap<String, Vec<String>>,
    /// Direct downstream mods that depend on each mod.
    pub required_by: BTreeMap<String, Vec<String>>,
}

impl DependencyGraph {
    /// Returns all currently enabled downstream mods that directly or transitively depend on
    /// `mod_id` (used for the Safe Disable Guard).
    #[must_use]
    pub fn active_dependents(
        &self,
        mod_id: &str,
        enabled_ids: &BTreeSet<String>,
    ) -> Vec<String> {
        let mut visited = BTreeSet::new();
        let mut stack = vec![mod_id.to_owned()];
        let mut affected = BTreeSet::new();

        while let Some(cur) = stack.pop() {
            if let Some(children) = self.required_by.get(&cur) {
                for child in children {
                    if child == mod_id || !visited.insert(child.clone()) {
                        continue;
                    }
                    if enabled_ids.contains(child) {
                        affected.insert(child.clone());
                    }
                    stack.push(child.clone());
                }
            }
        }
        affected.into_iter().collect()
    }

    /// Mods that `mod_id` itself requires and that are not installed.
    #[must_use]
    pub fn missing_for(&self, mod_id: &str) -> Vec<String> {
        let needed = self.requires.get(mod_id).into_iter().flatten();
        // Only installed mods have an entry of their own.
        needed.filter(|dep| !self.requires.contains_key(*dep)).cloned().collect()
    }

    /// Detects mods in `ordered_ids` that appear *before* one or more of their installed
    /// dependencies (earlier index than a required dependency).
    #[must_use]
    pub fn out_of_order_mods(&self, ordered_ids: &[String]) -> BTreeMap<String, Vec<String>> {
        let positions: BTreeMap<&str, usize> = ordered_ids
            .iter()
            .enumerate()
            .map(|(idx, id)| (id.as_str(), idx))
            .collect();
        let mut issues = BTreeMap::new();
        for (idx, mod_id) in ordered_ids.iter().enumerate() {
            let Some(deps) = self.requires.get(mod_id) else {
                continue;
            };
            let late_deps: Vec<String> = deps
                .iter()
                .filter(|dep| positions.get(dep.as_str()).is_some_and(|&dep_idx| dep_idx > idx))
                .cloned()
                .collect();
            if !late_deps.is_empty() {
                issues.insert(mod_id.clone(), late_deps);
            }
        }
        issues
    }

    /// Computes a stable topological load order placing every installed dependency before its
    /// dependents while preserving the user's existing relative order for unrelated mods.
    #[must_use]
    pub fn topological_sort(&self, current_order: &[String]) -> Vec<String> {
        self.topological_sort_with_rules(current_order, &BTreeMap::new(), &[])
    }

    /// Computes a stable topological load order respecting hard manifest dependencies, custom
    /// user `after_rules`, and `Top` / `Bottom` pins (skipping any custom rule that would form a
    /// cycle against manifest dependencies).
    #[must_use]
    pub fn topological_sort_with_rules(
        &self,
        current_order: &[String],
        pins: &BTreeMap<String, LoadOrderPin>,
        after_rules: &[LoadOrderRule],
    ) -> Vec<String> {
        let pos: BTreeMap<String, usize> = current_order
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), i))
            .collect();
        let present: BTreeSet<&str> = current_order.iter().map(String::as_str).collect();

        let mut in_degree: BTreeMap<String, usize> =
            current_order.iter().map(|id| (id.clone(), 0usize)).collect();
        let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut edge_set: BTreeSet<(String, String)> = BTreeSet::new();

        // 1. Add hard manifest dependency edges (`dep -> mod_id`).
        for mod_id in current_order {
            if let Some(deps) = self.requires.get(mod_id) {
                for dep in deps {
                    if dep != mod_id
                        && present.contains(dep.as_str())
                        && edge_set.insert((dep.clone(), mod_id.clone()))
                    {
                        adj.entry(dep.clone()).or_default().push(mod_id.clone());
                        *in_degree.entry(mod_id.clone()).or_default() += 1;
                    }
                }
            }
        }

        // 2. Add user `after_rules` (`after_mod_id -> mod_id`) only if they do not create a cycle.
        for rule in after_rules {
            if rule.mod_id == rule.after_mod_id
                || !present.contains(rule.mod_id.as_str())
                || !present.contains(rule.after_mod_id.as_str())
            {
                continue;
            }
            if edge_set.contains(&(rule.after_mod_id.clone(), rule.mod_id.clone())) {
                continue;
            }
            if is_reachable(&adj, &rule.mod_id, &rule.after_mod_id) {
                continue;
            }
            edge_set.insert((rule.after_mod_id.clone(), rule.mod_id.clone()));
            adj.entry(rule.after_mod_id.clone())
                .or_default()
                .push(rule.mod_id.clone());
            *in_degree.entry(rule.mod_id.clone()).or_default() += 1;
        }

        let pin_tier = |id: &str| -> u8 {
            match pins.get(id) {
                Some(LoadOrderPin::Top) => 0,
                None => 1,
                Some(LoadOrderPin::Bottom) => 2,
            }
        };

        let mut ready: BTreeSet<(u8, usize, String)> = in_degree
            .iter()
            .filter(|(_, &deg)| deg == 0)
            .map(|(id, _)| (pin_tier(id), pos[id], id.clone()))
            .collect();

        let mut sorted = Vec::with_capacity(current_order.len());
        while let Some((_, _, next)) = ready.pop_first() {
            sorted.push(next.clone());
            if let Some(dependents) = adj.get(&next) {
                for child in dependents {
                    if let Some(deg) = in_degree.get_mut(child) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            ready.insert((pin_tier(child), pos[child], child.clone()));
                        }
                    }
                }
            }
        }

        // Preserve any cyclic nodes in their original order so no mod is ever dropped.
        if sorted.len() < current_order.len() {
            let placed: BTreeSet<String> = sorted.iter().cloned().collect();
            for id in current_order {
                if !placed.contains(id) {
                    sorted.push(id.clone());
                }
            }
        }
        sorted
    }
}

fn is_reachable(adj: &BTreeMap<String, Vec<String>>, start: &str, target: &str) -> bool {
    let mut visited = BTreeSet::new();
    let mut stack = vec![start.to_owned()];
    while let Some(cur) = stack.pop() {
        if cur == target {
            return true;
        }
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(nexts) = adj.get(&cur) {
            for n in nexts {
                if !visited.contains(n) {
                    stack.push(n.clone());
                }
            }
        }
    }
    false
}

/// Builds the full [`DependencyGraph`] (upstream `requires` and downstream `required_by`) for all
/// mods discovered under `mods_dir`.
#[must_use]
pub fn compute_dependency_graph(mods_dir: &Path) -> DependencyGraph {
    let discovered =
        discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
            .unwrap_or_default();

    let mut requires_sets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut required_by_sets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for cand in discovered.candidates {
        let id = cand.manifest.mod_id;
        let mut deps: BTreeSet<String> = cand.manifest.dependencies.keys().cloned().collect();
        for iface in cand.manifest.requires_interfaces.keys() {
            if let Ok((provider, _)) = split_interface_name(iface) {
                if provider != id {
                    deps.insert(provider.to_owned());
                }
            }
        }
        deps.remove(&id);
        for dep in &deps {
            required_by_sets
                .entry(dep.clone())
                .or_default()
                .insert(id.clone());
        }
        requires_sets.insert(id, deps);
    }

    DependencyGraph {
        requires: requires_sets
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect(),
        required_by: required_by_sets
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect(),
    }
}

/// Formats the current UTC system clock as an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`) without
/// external date-time crate dependencies.
#[must_use]
pub fn utc_rfc3339_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil_from_days algorithm (exact Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Days from 1970 to a date of the Gregorian calendar (Howard Hinnant's algorithm).
#[must_use]
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Reads `2026-12-25T04:25:17Z`, also with `-` in the time as used in file names. Anything after
/// the seconds is ignored. The result is in seconds since 1970.
#[must_use]
pub fn parse_utc(text: &str) -> Option<i64> {
    let digits = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok())?
    };
    let marks = [(4, "-"), (7, "-"), (10, "T")];
    if marks.iter().any(|(at, mark)| text.get(*at..at + 1) != Some(mark)) {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 7)?, digits(8, 10)?);
    let (hour, minute, second) = (digits(11, 13)?, digits(14, 16)?, digits(17, 19)?);
    let valid = (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    valid.then(|| days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::set_mod_enabled;
    use tempfile::TempDir;

    fn write_manifest(mods_dir: &Path, id: &str, deps: &[&str]) {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        let dep_entries: Vec<String> = deps.iter().map(|d| format!(r#""{d}": "*""#)).collect();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0","dependencies":{{{}}}}}"#,
                dep_entries.join(",")
            ),
        )
        .unwrap();
    }

    #[test]
    fn saves_valid_load_order_and_layout_categories() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();

        let saved = save_load_order(
            &mods_dir,
            &["mod_b".to_owned(), "mod_a".to_owned()],
            Some(tmp.path()),
            Some("Default"),
        )
        .unwrap();
        assert_eq!(saved.mods.len(), 2);
        assert_eq!(saved.mods[0].mod_id, "mod_b");
        assert_eq!(saved.mods[0].priority, 0);
        assert_eq!(saved.mods[1].mod_id, "mod_a");
        assert_eq!(saved.mods[1].priority, 1);

        assert_eq!(
            read_load_order_ids(&mods_dir).unwrap(),
            vec!["mod_b".to_owned(), "mod_a".to_owned()]
        );

        let mut layout = ModLayout {
            separators: ModLayout::default_separators(),
            ..ModLayout::default()
        };
        layout
            .mod_categories
            .insert("mod_a".to_owned(), "gameplay".to_owned());
        save_layout(&mods_dir, &layout).unwrap();
        assert_eq!(load_layout(&mods_dir), layout);

        assert!(clear_load_order(&mods_dir).unwrap());
        assert!(read_load_order_ids(&mods_dir).is_none());
    }

    #[test]
    fn resolves_and_enables_transitive_dependencies() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        write_manifest(&mods_dir, "core_lib", &[]);
        write_manifest(&mods_dir, "mid_lib", &["core_lib"]);
        write_manifest(&mods_dir, "leaf_mod", &["mid_lib", "missing_dep"]);

        set_mod_enabled(&mods_dir, "core_lib", false).unwrap();
        set_mod_enabled(&mods_dir, "mid_lib", false).unwrap();

        let res = inspect_mod_dependencies(&mods_dir, "leaf_mod");
        assert_eq!(res.disabled_deps, vec!["core_lib", "mid_lib"]);
        assert_eq!(res.missing_deps, vec!["missing_dep"]);

        let enabled = enable_with_dependencies(&mods_dir, "leaf_mod").unwrap();
        assert_eq!(enabled, vec!["core_lib", "mid_lib"]);

        let after = inspect_mod_dependencies(&mods_dir, "leaf_mod");
        assert!(after.disabled_deps.is_empty());
        assert_eq!(after.missing_deps, vec!["missing_dep"]);
    }

    #[test]
    fn dependency_graph_detects_out_of_order_active_dependents_and_toposorts() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        write_manifest(&mods_dir, "core_lib", &[]);
        write_manifest(&mods_dir, "mid_lib", &["core_lib"]);
        write_manifest(&mods_dir, "leaf_mod", &["mid_lib"]);
        write_manifest(&mods_dir, "standalone", &[]);

        let graph = compute_dependency_graph(&mods_dir);
        let enabled: BTreeSet<String> = ["core_lib", "mid_lib", "leaf_mod", "standalone"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            graph.active_dependents("core_lib", &enabled),
            vec!["leaf_mod".to_owned(), "mid_lib".to_owned()]
        );

        let scrambled = vec![
            "standalone".to_owned(),
            "leaf_mod".to_owned(),
            "mid_lib".to_owned(),
            "core_lib".to_owned(),
        ];
        let ooo = graph.out_of_order_mods(&scrambled);
        assert_eq!(ooo.get("leaf_mod").unwrap(), &vec!["mid_lib".to_owned()]);
        assert_eq!(ooo.get("mid_lib").unwrap(), &vec!["core_lib".to_owned()]);

        let sorted = graph.topological_sort(&scrambled);
        assert!(graph.out_of_order_mods(&sorted).is_empty());
        let idx = |name: &str| sorted.iter().position(|id| id == name).unwrap();
        assert!(idx("core_lib") < idx("mid_lib"));
        assert!(idx("mid_lib") < idx("leaf_mod"));
        // Unrelated `standalone` retains its early position.
        assert_eq!(sorted[0], "standalone");

        // User pins & after_rules are honored while respecting hard dependencies!
        let mut pins = BTreeMap::new();
        pins.insert("standalone".to_owned(), LoadOrderPin::Bottom);
        let rules = vec![LoadOrderRule {
            mod_id: "standalone".to_owned(),
            after_mod_id: "leaf_mod".to_owned(),
        }];
        let with_rules = graph.topological_sort_with_rules(&scrambled, &pins, &rules);
        assert_eq!(with_rules.last().map(String::as_str), Some("standalone"));
        assert!(graph.out_of_order_mods(&with_rules).is_empty());
    }
}
