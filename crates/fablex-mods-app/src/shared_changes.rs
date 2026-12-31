//! Values and keys that more than one mod changes, on the **File conflicts** page and in the
//! details of a mod.
//!
//! FableExt's own report finds them. It looks at every installed mod, so what is shown is worked
//! out again for the mods that are on, in their current order.

use std::collections::BTreeSet;
use std::path::Path;

use egui::{Margin, RichText, Stroke, Ui};
use fablex_bridge_api::{keybind_conflicts, reserved_key_uses};
use fablex_cli::commands::check::mod_default_key_uses;
use fablex_cli::commands::conflicts::analyze_conflicts;
use fablex_scene::{discover_mods_dir_with_options, ManifestParseOptions};

use crate::inspector::InspectorTab;
use crate::theme::{self, Palette};
use crate::wording::{count, names as list_names, ModNames};

/// FableExt itself, as the owner of a key.
const FABLEEXT: &str = "fablex";

/// One value in a game file that the patches of several mods touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedValue {
    /// The game file.
    pub(crate) file: String,
    /// Where the value is in the file.
    pub(crate) place: String,
    /// The mods and whether each one replaces the value instead of adjusting it.
    pub(crate) mods: Vec<(String, bool)>,
}

/// One key that several mods, or a mod and FableExt, use for something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedKey {
    pub(crate) key: String,
    pub(crate) owners: Vec<String>,
}

/// What several mods change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SharedChanges {
    /// Several mods replace the value, so only the last one counts.
    pub(crate) replaced: Vec<SharedValue>,
    /// The changes add up, such as "10 % cheaper" twice.
    pub(crate) combined: Vec<SharedValue>,
    pub(crate) keys: Vec<SharedKey>,
}

impl SharedChanges {
    /// How many of them the player may want to look at.
    pub(crate) fn problems(&self) -> usize {
        self.replaced.len() + self.keys.len()
    }

    /// Reads the patches and default keys of all mods. Slow, so only a scan calls it.
    pub(crate) fn read(mods_dir: &Path) -> Self {
        // A library this report cannot read has problems that the mod list shows.
        let Ok(report) = analyze_conflicts(mods_dir, None, None) else {
            return Self::default();
        };
        let installed =
            discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
                .unwrap_or_default();
        let mut all = Self::default();
        for overlap in report.patch_overlaps {
            let mut mods: Vec<(String, bool)> = Vec::new();
            for touch in overlap.touches {
                // Adding entries next to each other leaves both in place.
                let replaces = matches!(touch.op.as_str(), "set" | "upsert" | "merge_attrs" | "remove");
                match mods.iter_mut().find(|(id, _)| *id == touch.mod_id) {
                    Some(known) => known.1 |= replaces,
                    None => mods.push((touch.mod_id, replaces)),
                }
            }
            all.replaced.push(SharedValue { file: overlap.target, place: overlap.path, mods });
        }
        // The report leaves out FableExt's own keys, so the keys are compared here.
        let mut uses = reserved_key_uses();
        for found in &installed.candidates {
            let id = &found.manifest.mod_id;
            uses.extend(mod_default_key_uses(id, &found.manifest, found.mod_dir.as_deref()));
        }
        for group in keybind_conflicts(&uses) {
            let key = group[0].chord.to_string();
            let mut seen = BTreeSet::new();
            let owners =
                group.into_iter().map(|u| u.owner).filter(|o| seen.insert(o.clone())).collect();
            all.keys.push(SharedKey { key, owners });
        }
        all
    }

    /// The part that is about `active`, the mods that load, in load order.
    pub(crate) fn between(&self, active: &[String]) -> Self {
        let place = |id: &String| active.iter().position(|a| a == id);
        let mut found = Self::default();
        for value in self.replaced.iter().chain(&self.combined) {
            let mut mods: Vec<_> =
                value.mods.iter().filter(|(id, _)| place(id).is_some()).cloned().collect();
            mods.sort_by_key(|(id, _)| place(id));
            if mods.len() < 2 {
                continue;
            }
            let replacing = mods.iter().filter(|(_, replaces)| *replaces).count();
            let list = if replacing > 1 { &mut found.replaced } else { &mut found.combined };
            list.push(SharedValue { mods, ..value.clone() });
        }
        for key in &self.keys {
            let owners: Vec<String> = key
                .owners
                .iter()
                .filter(|o| *o == FABLEEXT || place(o).is_some())
                .cloned()
                .collect();
            if owners.len() > 1 {
                found.keys.push(SharedKey { key: key.key.clone(), owners });
            }
        }
        found
    }

    /// The part that is about one mod.
    pub(crate) fn of_mod(&self, id: &str) -> Self {
        let values = |all: &[SharedValue]| -> Vec<SharedValue> {
            all.iter().filter(|v| v.mods.iter().any(|(m, _)| m == id)).cloned().collect()
        };
        Self {
            replaced: values(&self.replaced),
            combined: values(&self.combined),
            keys: self.keys.iter().filter(|k| k.owners.iter().any(|o| o == id)).cloned().collect(),
        }
    }

    /// The part that fits a search in lower case.
    pub(crate) fn matching(&self, needle: &str, names: &ModNames) -> Self {
        let has = |text: &str| text.to_ascii_lowercase().contains(needle);
        let values = |all: &[SharedValue]| -> Vec<SharedValue> {
            all.iter()
                .filter(|v| {
                    has(&v.file) || has(&v.place) || v.mods.iter().any(|(m, _)| names.matches(m, needle))
                })
                .cloned()
                .collect()
        };
        Self {
            replaced: values(&self.replaced),
            combined: values(&self.combined),
            keys: self
                .keys
                .iter()
                .filter(|k| has(&k.key) || k.owners.iter().any(|o| names.matches(o, needle)))
                .cloned()
                .collect(),
        }
    }
}

/// What the player clicked in [`render`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SharedAction {
    /// Load the first mod after the second, so that its value counts.
    Prefer(String, String),
    /// Show a mod.
    Show(String, InspectorTab),
}

/// Draws the lists. `about` is the mod whose details they are part of.
pub(crate) fn render(
    ui: &mut Ui,
    p: &Palette,
    shared: &SharedChanges,
    names: &ModNames,
    about: Option<&str>,
    can_move: bool,
) -> Option<SharedAction> {
    let mut action = None;
    let heading = |ui: &mut Ui, text: &str, explain: &str| {
        ui.label(RichText::new(text).strong().color(p.text_secondary));
        ui.label(RichText::new(explain).size(12.0).color(p.text_muted));
        ui.add_space(4.0);
    };
    let card = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        theme::card_frame(p, false, 11)
            .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.45)))
            .inner_margin(Margin::same(11))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui);
            });
        ui.add_space(5.0);
    };

    if !shared.replaced.is_empty() {
        heading(ui, "Same value", "These mods set the same value in a game file. The last one in the load order counts.");
        for value in &shared.replaced {
            card(ui, &mut |ui| {
                ui.add(egui::Label::new(RichText::new(&value.place).monospace().color(p.text_primary)).wrap());
                ui.add(egui::Label::new(RichText::new(&value.file).size(12.0).color(p.text_muted)).wrap());
                let Some((winner, _)) = value.mods.iter().rev().find(|(_, replaces)| *replaces) else {
                    return;
                };
                ui.colored_label(
                    if about.is_none_or(|id| id == winner) { p.accent_highlight } else { p.gold },
                    if about == Some(winner.as_str()) {
                        "In use: this mod".to_owned()
                    } else {
                        format!("In use: {}", names.of(winner))
                    },
                );
                let order: Vec<&str> = value.mods.iter().map(|(id, _)| names.of(id)).collect();
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Load order: {}", order.join(" → ")))
                            .size(12.0)
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
                ui.horizontal_wrapped(|ui| {
                    for (id, replaces) in &value.mods {
                        if !*replaces || id == winner || about.is_some_and(|a| a != id) {
                            continue;
                        }
                        let button = egui::Button::new(format!("Use the value from {}", names.of(id)));
                        if ui
                            .add_enabled(can_move, button)
                            .on_hover_text("Moves the mod later in the load order")
                            .on_disabled_hover_text("Close the game first.")
                            .clicked()
                        {
                            action = Some(SharedAction::Prefer(id.clone(), winner.clone()));
                        }
                    }
                });
            });
        }
        ui.add_space(6.0);
    }

    if !shared.keys.is_empty() {
        heading(ui, "Same key", "These use the same key, unless you already changed it. Pressing it can do several things at once.");
        for shared_key in &shared.keys {
            card(ui, &mut |ui| {
                let who: Vec<String> = shared_key
                    .owners
                    .iter()
                    .map(|o| if o == FABLEEXT { "FableExt".to_owned() } else { names.of(o).to_owned() })
                    .collect();
                ui.label(RichText::new(&shared_key.key).monospace().strong().color(p.text_primary));
                ui.add(egui::Label::new(list_names(&who)).wrap());
                ui.horizontal_wrapped(|ui| {
                    for owner in shared_key.owners.iter().filter(|o| *o != FABLEEXT) {
                        if about.is_some_and(|a| a != owner) {
                            continue;
                        }
                        let label = format!("Settings of {}", names.of(owner));
                        if ui.button(label).on_hover_text("Choose another key there, if the mod lets you").clicked() {
                            action = Some(SharedAction::Show(owner.clone(), InspectorTab::Settings));
                        }
                    }
                });
            });
        }
        ui.add_space(6.0);
    }

    if !shared.combined.is_empty() {
        let n = shared.combined.len();
        let text = format!(
            "{} changed by several mods in a way that works together. You don't have to do anything.",
            count(n, "value is", "values are")
        );
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.text_muted)).wrap());
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_mod(mods: &Path, id: &str, op: &str, key: &str) {
        let dir = mods.join(id);
        fs::create_dir_all(dir.join("patches")).unwrap();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0",
                "keybinds":[{{"id":"go","label":"Go","default_key":"{key}"}}],
                "tiers":{{"patches":["patches/p.patch.json"]}}}}"#
            ),
        )
        .unwrap();
        fs::write(
            dir.join("patches/p.patch.json"),
            format!(
                r#"{{"schema_version":1,"target":"Media/Data/Shop.bxml","operations":[
                {{"op":"{op}","path":"Shop/Item[@id='potion']/@price","value":2,"value_type":"i32"}}]}}"#
            ),
        )
        .unwrap();
    }

    fn ids(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn only_mods_that_are_on_count_and_the_order_decides() {
        let tmp = tempfile::TempDir::new().unwrap();
        write_mod(tmp.path(), "mod_a", "set", "F6");
        write_mod(tmp.path(), "mod_b", "set", "F6");
        write_mod(tmp.path(), "mod_c", "multiply", "F7");
        let all = SharedChanges::read(tmp.path());

        let on = all.between(&ids(&["mod_b", "mod_c", "mod_a"]));
        assert_eq!(on.replaced.len(), 1, "{all:?}");
        let order: Vec<_> = on.replaced[0].mods.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(order, ["mod_b", "mod_c", "mod_a"]);
        assert_eq!(on.keys, [SharedKey { key: "F6".to_owned(), owners: ids(&["mod_a", "mod_b"]) }]);
        assert_eq!(on.problems(), 2);
        assert_eq!(on.of_mod("mod_c").keys, []);

        // One replaces and one adjusts: both have their effect.
        let on = all.between(&ids(&["mod_a", "mod_c"]));
        assert_eq!((on.problems(), on.combined.len()), (0, 1));
        assert_eq!(all.between(&ids(&["mod_a"])), SharedChanges::default());
    }

    #[test]
    fn a_key_of_fableext_is_shared_with_a_single_mod() {
        let tmp = tempfile::TempDir::new().unwrap();
        write_mod(tmp.path(), "mod_a", "set", "F10");
        let on = SharedChanges::read(tmp.path()).between(&ids(&["mod_a"]));
        assert_eq!(on.keys.len(), 1);
        assert!(on.keys[0].owners.iter().any(|o| o == FABLEEXT));
    }

    #[test]
    fn a_folder_that_is_not_there_has_no_shared_changes() {
        assert_eq!(SharedChanges::read(Path::new("not/there")), SharedChanges::default());
    }
}
