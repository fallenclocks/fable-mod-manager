//! Mod settings that were changed but not saved yet, kept on disk so that closing the app or a
//! crash does not lose them. They come back as unsaved changes, never as saved ones.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::app::ModsApp;
use crate::config_editor::{self, ConfigValue, ModConfigDocument};
use crate::inspector::InspectorTab;

/// File below `FableExtMods/`. FableExt never reads it.
const DRAFTS_REL: &str = "_runtime/fmm_unsaved_settings.json";
const DRAFTS_VERSION: u32 = 1;
/// A change is on disk this long after it was made.
const WRITE_AFTER: Duration = Duration::from_millis(500);

/// One changed setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DraftValue {
    section: Option<String>,
    key: String,
    value: ConfigValue,
}

type Drafts = BTreeMap<String, Vec<DraftValue>>;

#[derive(Debug, Serialize, Deserialize)]
struct DraftsDoc {
    schema_version: u32,
    mods: Drafts,
}

/// Unsaved settings on disk, and those of mods that are not in the library right now.
#[derive(Debug, Default)]
pub(crate) struct SettingDrafts {
    /// Library the file was read for.
    library: Option<PathBuf>,
    /// Mods that were not there yet when the file was read, or have gone since.
    waiting: Drafts,
    /// When a change was made that is not on disk yet.
    changed_at: Option<Instant>,
    /// Mods whose changes come from the last time the app was open.
    from_last_time: Vec<String>,
}

fn load(mods_dir: &Path) -> Drafts {
    let Ok(raw) = fs::read_to_string(mods_dir.join(DRAFTS_REL)) else {
        return Drafts::new();
    };
    serde_json::from_str::<DraftsDoc>(&raw)
        .ok()
        .filter(|doc| doc.schema_version == DRAFTS_VERSION)
        .map(|doc| doc.mods)
        .unwrap_or_default()
}

fn store(mods_dir: &Path, mods: Drafts) -> io::Result<()> {
    let path = mods_dir.join(DRAFTS_REL);
    if mods.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let text = serde_json::to_string_pretty(&DraftsDoc {
        schema_version: DRAFTS_VERSION,
        mods,
    })?;
    config_editor::atomic_write_text(&path, &text)
}

fn draft_of(doc: &ModConfigDocument) -> Vec<DraftValue> {
    doc.fields
        .iter()
        .filter(|f| f.current_value != f.saved_value)
        .map(|f| DraftValue {
            section: f.section.clone(),
            key: f.key.clone(),
            value: f.current_value.clone(),
        })
        .collect()
}

/// Puts `draft` on top of what is saved. Settings the mod no longer has are left out.
fn apply(doc: &mut ModConfigDocument, draft: &[DraftValue]) -> bool {
    for change in draft {
        let field = doc
            .fields
            .iter_mut()
            .find(|f| f.key == change.key && f.section == change.section);
        if let Some(field) = field {
            if let Some(value) = change.value.coerce_to_type(&field.default_value) {
                field.current_value = value;
            }
        }
    }
    doc.fields.iter().any(|f| f.current_value != f.saved_value)
}

impl ModsApp {
    /// Call after an unsaved setting was changed, saved or discarded.
    pub(crate) fn unsaved_settings_changed(&mut self) {
        self.setting_drafts.changed_at.get_or_insert_with(Instant::now);
    }

    /// Writes unsaved settings that changed a moment ago.
    pub(crate) fn keep_unsaved_settings(&mut self, ctx: &egui::Context) {
        let Some(since) = self.setting_drafts.changed_at.map(|at| at.elapsed()) else {
            return;
        };
        match WRITE_AFTER.checked_sub(since) {
            Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
            _ => self.write_unsaved_settings(),
        }
    }

    /// Writes unsaved settings now, because the library or the app is about to close.
    pub(crate) fn write_unsaved_settings(&mut self) {
        if self.setting_drafts.changed_at.take().is_none() {
            return;
        }
        // Until the file of this library was read, writing would lose what is in it.
        let Some(mods_dir) = self
            .mods_dir
            .clone()
            .filter(|dir| self.setting_drafts.library.as_ref() == Some(dir))
        else {
            return;
        };
        let selected = self.selected_mod_config.iter().filter(|_| self.config_dirty);
        let mut drafts = self.setting_drafts.waiting.clone();
        for doc in self.unsaved_configs.values().chain(selected) {
            drafts.insert(doc.mod_id.clone(), draft_of(doc));
        }
        drafts.retain(|_, draft| !draft.is_empty());
        if let Err(err) = store(&mods_dir, drafts) {
            let text = format!(
                "Your unsaved settings can't be kept for next time: {err}. Save them before you close the app."
            );
            self.push_toast(true, text, None);
        }
    }

    /// Brings back unsaved settings of mods that are in the library, and keeps those of mods that
    /// just left it. Call after the list of mods was read.
    pub(crate) fn sync_unsaved_settings(&mut self) {
        let (Some(mods_dir), Some(report)) = (self.mods_dir.clone(), &self.report) else {
            return;
        };
        let state = &mut self.setting_drafts;
        if state.library.as_ref() != Some(&mods_dir) {
            state.waiting = load(&mods_dir);
            state.from_last_time.clear();
            state.library = Some(mods_dir.clone());
        }
        let installed = |id: &str| report.mods.iter().find(|m| m.mod_id == id);
        self.unsaved_configs.retain(|id, doc| {
            let stays = installed(id).is_some();
            if !stays {
                state.waiting.insert(id.clone(), draft_of(doc));
            }
            stays
        });
        let mut back = Vec::new();
        for (id, draft) in &state.waiting {
            let Some(entry) = installed(id) else {
                continue;
            };
            back.push(id.clone());
            if let Ok(Some(mut doc)) = config_editor::load_mod_config(&mods_dir, id, &entry.path) {
                if apply(&mut doc, draft) {
                    self.unsaved_configs.insert(id.clone(), doc);
                }
            }
        }
        for id in &back {
            state.waiting.remove(id);
        }
        let selected = self.selected_mod_id.clone();
        if selected.is_some_and(|id| self.unsaved_configs.contains_key(&id)) {
            self.reload_selected_mod_config();
        }
        self.setting_drafts.from_last_time.extend(back);
    }

    /// Forgets which library the drafts belong to, so the next one reads its own.
    pub(crate) fn leave_unsaved_settings(&mut self) {
        self.write_unsaved_settings();
        self.setting_drafts = SettingDrafts::default();
    }

    /// Names of mods whose changes from last time are still not saved.
    pub(crate) fn unsaved_from_last_time(&self) -> Vec<&str> {
        let ids = &self.setting_drafts.from_last_time;
        self.report
            .iter()
            .flat_map(|r| &r.mods)
            .filter(|m| ids.contains(&m.mod_id) && self.has_unsaved_config(&m.mod_id))
            .map(|m| m.name.as_str())
            .collect()
    }

    /// Opens the settings of the first mod with changes from last time.
    pub(crate) fn show_unsaved_settings(&mut self) {
        let first = self
            .setting_drafts
            .from_last_time
            .iter()
            .find(|id| self.has_unsaved_config(id))
            .cloned();
        if let Some(id) = first {
            self.navigate_to_page(crate::app::ActivePage::Mods);
            self.compact_inspector_open = true;
            self.select_mod(id, Some(InspectorTab::Settings));
        }
    }

    /// The player saved or discarded the settings of `mod_id`, so they are no longer from last time.
    pub(crate) fn settle_unsaved_settings(&mut self, mod_id: &str) {
        self.setting_drafts.from_last_time.retain(|id| id != mod_id);
        self.unsaved_settings_changed();
    }
}
