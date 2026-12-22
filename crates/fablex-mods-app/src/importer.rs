//! One-click MO2 (`modlist.txt`) and Vortex / external (`fablex_load_order.json`) profile importer.
//!
//! Maps an external manager's enabled/disabled switches, load order, and MO2 category separators
//! onto installed `FableExtMods/` entries without modifying or moving unmanaged mod folders.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fablex_install::{
    list_mods, load_layout, load_mods_state, save_layout, save_load_order, save_mods_state,
    CategorySeparator, LoadoutUndoSnapshot, ModLayout, ModsState, MODS_STATE_SCHEMA_VERSION,
};
use fablex_scene::LoadOrderFile;

/// Preview of importing an external MO2 or Vortex profile before applying any writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileImportPreview {
    /// Human-readable source description.
    pub source_kind: String,
    /// Installed `mod_id`s that will be enabled.
    pub matched_enabled: Vec<String>,
    /// Installed `mod_id`s that will be switched off.
    pub matched_disabled: Vec<String>,
    /// Resulting ascending priority load order for matched + remaining installed mods.
    pub ordered_mod_ids: Vec<String>,
    /// Category separators imported from MO2 (`*Name_separator`), if any.
    pub separators: Vec<CategorySeparator>,
    /// Category assignments (`mod_id -> separator_id`).
    pub mod_categories: BTreeMap<String, String>,
    /// Entries in the imported file that did not match any installed mod in `FableExtMods/`.
    pub unmatched_entries: Vec<String>,
}

/// Parses an MO2 `modlist.txt` or an external `fablex_load_order.json` and builds a preview
/// against the currently installed mods in `mods_dir`.
pub fn preview_import(mods_dir: &Path, source_path: &Path) -> Result<ProfileImportPreview, String> {
    let inv = list_mods(mods_dir).map_err(|e| e.to_string())?;
    let mut id_by_lower: BTreeMap<String, String> = BTreeMap::new();
    let mut id_by_name_lower: BTreeMap<String, String> = BTreeMap::new();
    let mut all_installed: Vec<String> = Vec::new();
    for entry in &inv.mods {
        id_by_lower.insert(entry.mod_id.to_ascii_lowercase(), entry.mod_id.clone());
        id_by_name_lower.insert(entry.name.to_ascii_lowercase(), entry.mod_id.clone());
        all_installed.push(entry.mod_id.clone());
    }

    let raw = fs::read_to_string(source_path)
        .map_err(|e| format!("Could not read '{}': {e}", source_path.display()))?;

    let is_json = source_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        || raw.trim_start().starts_with('{');

    if is_json {
        preview_load_order_json(&raw, &id_by_lower, &all_installed)
    } else {
        preview_mo2_modlist(&raw, &id_by_lower, &id_by_name_lower, &all_installed)
    }
}

/// Applies a [`ProfileImportPreview`] atomically (switches, load order, and optional MO2
/// separators), returning a [`LoadoutUndoSnapshot`] so the player can undo in one click.
pub fn apply_import(
    mods_dir: &Path,
    preview: &ProfileImportPreview,
) -> Result<LoadoutUndoSnapshot, String> {
    let (previous_state, _) = load_mods_state(mods_dir);
    let lo_path = mods_dir.join("fablex_load_order.json");
    let previous_load_order_json = fs::read_to_string(&lo_path).ok();

    let mut next_off = previous_state.off.clone();
    for id in &preview.matched_enabled {
        next_off.remove(id);
    }
    for id in &preview.matched_disabled {
        next_off.insert(id.clone());
    }

    save_mods_state(
        mods_dir,
        &ModsState {
            schema_version: MODS_STATE_SCHEMA_VERSION,
            off: next_off,
        },
    )
    .map_err(|e| e.to_string())?;

    if !preview.ordered_mod_ids.is_empty() {
        save_load_order(
            mods_dir,
            &preview.ordered_mod_ids,
            None,
            Some("Imported Profile"),
        )
        .map_err(|e| e.to_string())?;
    }

    if !preview.separators.is_empty() {
        let mut layout: ModLayout = load_layout(mods_dir);
        let existing_ids: BTreeSet<String> =
            layout.separators.iter().map(|s| s.id.clone()).collect();
        for sep in &preview.separators {
            if !existing_ids.contains(&sep.id) {
                layout.separators.push(sep.clone());
            }
        }
        for (mod_id, sep_id) in &preview.mod_categories {
            layout.mod_categories.insert(mod_id.clone(), sep_id.clone());
        }
        save_layout(mods_dir, &layout).map_err(|e| e.to_string())?;
    }

    Ok(LoadoutUndoSnapshot {
        mods_state: previous_state,
        previous_load_order_json,
        previous_configs: BTreeMap::new(),
    })
}

fn preview_load_order_json(
    raw: &str,
    id_by_lower: &BTreeMap<String, String>,
    all_installed: &[String],
) -> Result<ProfileImportPreview, String> {
    let mut doc =
        LoadOrderFile::from_json_str(raw, None).map_err(|d| format!("{}: {}", d.code, d.what))?;
    doc.mods.sort_by_key(|m| m.priority);

    let mut matched_enabled = Vec::new();
    let mut matched_disabled = Vec::new();
    let mut ordered = Vec::new();
    let mut unmatched = Vec::new();
    let mut seen = BTreeSet::new();

    for entry in doc.mods {
        if let Some(local_id) = id_by_lower.get(&entry.mod_id.to_ascii_lowercase()) {
            if seen.insert(local_id.clone()) {
                ordered.push(local_id.clone());
                if entry.enabled {
                    matched_enabled.push(local_id.clone());
                } else {
                    matched_disabled.push(local_id.clone());
                }
            }
        } else {
            unmatched.push(entry.mod_id);
        }
    }

    for id in all_installed {
        if seen.insert(id.clone()) {
            ordered.push(id.clone());
        }
    }

    Ok(ProfileImportPreview {
        source_kind: "Vortex / External Load Order (fablex_load_order.json)".to_owned(),
        matched_enabled,
        matched_disabled,
        ordered_mod_ids: ordered,
        separators: Vec::new(),
        mod_categories: BTreeMap::new(),
        unmatched_entries: unmatched,
    })
}

fn preview_mo2_modlist(
    raw: &str,
    id_by_lower: &BTreeMap<String, String>,
    id_by_name_lower: &BTreeMap<String, String>,
    all_installed: &[String],
) -> Result<ProfileImportPreview, String> {
    // MO2 `modlist.txt` lists highest priority FIRST and lowest priority LAST; reverse to obtain
    // ascending priority order (where later wins LWW).
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();

    let mut matched_enabled = Vec::new();
    let mut matched_disabled = Vec::new();
    let mut ordered = Vec::new();
    let mut unmatched = Vec::new();
    let mut separators = Vec::new();
    let mut mod_categories = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut current_sep_id: Option<String> = None;

    for line in lines.into_iter().rev() {
        let Some(first) = line.chars().next() else {
            continue;
        };
        let rest = line[first.len_utf8()..].trim();
        if rest.is_empty() {
            continue;
        }
        if first == '*' || rest.ends_with("_separator") {
            let title = rest.trim_end_matches("_separator").trim();
            if !title.is_empty() {
                let sep_id = slugify(title);
                if !separators.iter().any(|s: &CategorySeparator| s.id == sep_id) {
                    separators.push(CategorySeparator {
                        id: sep_id.clone(),
                        title: title.to_owned(),
                        collapsed: false,
                        color: None,
                    });
                }
                current_sep_id = Some(sep_id);
            }
            continue;
        }
        let enabled = match first {
            '+' => true,
            '-' => false,
            _ => continue,
        };
        let lower = rest.to_ascii_lowercase();
        let matched = id_by_lower
            .get(&lower)
            .or_else(|| id_by_name_lower.get(&lower))
            .cloned();
        if let Some(mod_id) = matched {
            if seen.insert(mod_id.clone()) {
                ordered.push(mod_id.clone());
                if enabled {
                    matched_enabled.push(mod_id.clone());
                } else {
                    matched_disabled.push(mod_id.clone());
                }
                if let Some(ref sep_id) = current_sep_id {
                    mod_categories.insert(mod_id, sep_id.clone());
                }
            }
        } else {
            unmatched.push(rest.to_owned());
        }
    }

    for id in all_installed {
        if seen.insert(id.clone()) {
            ordered.push(id.clone());
        }
    }

    Ok(ProfileImportPreview {
        source_kind: "Mod Organizer 2 (modlist.txt)".to_owned(),
        matched_enabled,
        matched_disabled,
        ordered_mod_ids: ordered,
        separators,
        mod_categories,
        unmatched_entries: unmatched,
    })
}

fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut last_us = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_us = false;
        } else if !last_us && !out.is_empty() {
            out.push('_');
            last_us = true;
        }
    }
    let clean = out.trim_matches('_');
    if clean.is_empty() {
        "category".to_owned()
    } else {
        clean.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_install::read_load_order_ids;
    use tempfile::TempDir;

    #[test]
    fn imports_mo2_modlist_with_reversed_priority_and_separators() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        for (id, name) in [("core_lib", "Core Library"), ("hero_boost", "Hero Boost")] {
            let dir = mods_dir.join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("manifest.json"),
                format!(
                    r#"{{"schema_version":1,"mod_id":"{id}","name":"{name}","version":"1.0.0"}}"#
                ),
            )
            .unwrap();
        }

        // MO2 top = highest priority (loads last); bottom = lowest priority (loads first).
        let modlist = tmp.path().join("modlist.txt");
        fs::write(
            &modlist,
            "# MO2 modlist\n-Hero Boost\n+Unknown Mod\n+Core Library\n-Gameplay_separator\n",
        )
        .unwrap();

        let preview = preview_import(&mods_dir, &modlist).unwrap();
        assert_eq!(preview.matched_enabled, vec!["core_lib"]);
        assert_eq!(preview.matched_disabled, vec!["hero_boost"]);
        assert_eq!(preview.ordered_mod_ids, vec!["core_lib", "hero_boost"]);
        assert_eq!(preview.unmatched_entries, vec!["Unknown Mod"]);
        assert_eq!(preview.separators.len(), 1);
        assert_eq!(preview.separators[0].title, "Gameplay");

        let _undo = apply_import(&mods_dir, &preview).unwrap();
        let (state, _) = load_mods_state(&mods_dir);
        assert!(state.off.contains("hero_boost"));
        assert!(!state.off.contains("core_lib"));
        assert_eq!(
            read_load_order_ids(&mods_dir).unwrap(),
            vec!["core_lib".to_owned(), "hero_boost".to_owned()]
        );
    }
}
