//! Global Mod Settings Search Index across every installed mod's `config.defaults.toml` and
//! `_config/<mod_id>.toml` overrides.
//!
//! Powers instant setting lookup inside the Spotlight Command Palette (`Ctrl+K`) so players can
//! type `"stamina"`, `"god_mode"`, or `"fov"` and jump straight to the exact mod setting.

use std::path::Path;

use fablex_install::ModListEntry;

use crate::config_editor::{self, ConfigValue};

/// One searchable configuration option discovered across installed mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalConfigHit {
    /// Owning mod ID.
    pub mod_id: String,
    /// Owning mod display name.
    pub mod_name: String,
    /// Section-qualified key (e.g. `combat.damage_multiplier` or `god_mode`).
    pub qualified_key: String,
    /// What the setting is called on screen.
    pub label: String,
    /// Optional description comment from `config.defaults.toml`.
    pub description: Option<String>,
    /// Compact formatted current value for display in Spotlight results.
    pub current_display: String,
    /// `true` if the current value differs from the mod's default.
    pub is_overridden: bool,
}

/// Scans every installed mod in `entries` for `config.defaults.toml` fields.
#[must_use]
pub fn build_global_config_index(mods_dir: &Path, entries: &[ModListEntry]) -> Vec<GlobalConfigHit> {
    let mut hits = Vec::new();
    for entry in entries {
        let Ok(Some(doc)) = config_editor::load_mod_config(mods_dir, &entry.mod_id, &entry.path)
        else {
            continue;
        };
        for field in doc.fields {
            let current_display = match &field.current_value {
                ConfigValue::Bool(b) => {
                    if *b {
                        "on".to_owned()
                    } else {
                        "off".to_owned()
                    }
                }
                ConfigValue::Int(n) => n.to_string(),
                ConfigValue::Float(f) => format!("{f:.2}"),
                ConfigValue::Text(s) => s.clone(),
            };
            let is_overridden = field.is_overridden();
            let qualified_key = field.qualified_key();
            let label = field.display_label();
            hits.push(GlobalConfigHit {
                mod_id: entry.mod_id.clone(),
                mod_name: entry.name.clone(),
                qualified_key,
                label,
                description: field.description,
                current_display,
                is_overridden,
            });
        }
    }
    hits
}

/// Filters `index` by case-insensitive substring match against key, description, or mod name.
#[must_use]
pub fn search_global_configs<'a>(
    index: &'a [GlobalConfigHit],
    query: &str,
    limit: usize,
) -> Vec<&'a GlobalConfigHit> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    index
        .iter()
        .filter(|h| {
            h.qualified_key.to_ascii_lowercase().contains(&needle)
                || h.label.to_ascii_lowercase().contains(&needle)
                || h.mod_name.to_ascii_lowercase().contains(&needle)
                || h.mod_id.to_ascii_lowercase().contains(&needle)
                || h.description
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(&needle))
        })
        .take(limit)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn indexes_and_searches_settings_across_multiple_mods() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        let mod_a = mods_dir.join("mod_a");
        fs::create_dir_all(&mod_a).unwrap();
        fs::write(
            mod_a.join("manifest.json"),
            r#"{"schema_version":1,"mod_id":"mod_a","name":"Combat Tweaks","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(
            mod_a.join("config.defaults.toml"),
            "# Adjust stamina drain\nstamina_cost = 0.75\ngod_mode = false\n",
        )
        .unwrap();

        let rep = fablex_install::list_mods(&mods_dir).unwrap();
        let idx = build_global_config_index(&mods_dir, &rep.mods);
        assert_eq!(idx.len(), 2);

        let hits = search_global_configs(&idx, "stamina", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].qualified_key, "stamina_cost");
        assert_eq!(hits[0].mod_id, "mod_a");
    }
}
