//! What happened to each mod the last time the game started with mods.
//!
//! FableExt writes `_runtime/logs/last_boot.json` when its start is done. This is about the past
//! only: what loads next time is [`fablex_install::ModLoadState`]. A player who changed something
//! since then may already have fixed a problem, so the app stops pointing at it and says so.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use egui::{Margin, RichText, Ui};
use fablex_cli::codes;
use fablex_install::{ModListEntry, ModLoadState};
use fablex_scene::plugin_crashes::PLUGIN_CRASHES_CODE;
use fablex_scene::ModTrustLevel;
use serde::Deserialize;

use crate::app::{ActivePage, ModsApp};
use crate::dates;
use crate::history::{HistoryEntry, HistoryKind};
use crate::inspector::InspectorTab;
use crate::theme::{self, Palette, Weight as _};
use crate::wording::{self, count, ModNames, Problem};

const RECORD_REL: &str = "_runtime/logs/last_boot.json";
const START_REL: &str = "_runtime/boot_state.json";
const SCHEMA: &str = "fablex.last-boot/1";
/// What FableExt writes for a mod that the player switched off.
const BY_PLAYER: &str = "You switched this mod off";

/// Files that change which mods load, or whether they can. The game menu, FableExt's installer and
/// other mod managers write them too, so the app's own history is not enough.
const DECIDING_FILES: [&str; 4] = [
    "_config/disabled_mods.toml",
    "fablex_load_order.json",
    "_bin/fablex-ids.json",
    "_fableext/installed.json",
];

/// The parts of `last_boot.json` that matter here. `disabled_reasons` came after 0.1.0-alpha.2.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct Record {
    schema: String,
    ts_unix: u64,
    #[serde(default)]
    safe_mode: String,
    #[serde(default)]
    boot_loop_guarded: bool,
    #[serde(default)]
    loaded_mods: BTreeSet<String>,
    #[serde(default)]
    disabled_mods: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    disabled_reasons: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct StartState {
    #[serde(default)]
    unfinished_starts: u32,
    #[serde(default)]
    last_start_unix: u64,
}

/// The last start of the game with FableExt that got as far as loading mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastSession {
    record: Record,
    /// The game was started again later, but FableExt did not get this far.
    later_start_failed: bool,
    /// Something that decides which mods load is newer than this start.
    changed_since: bool,
}

/// What happened to one mod.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Loaded,
    /// The start left out every DLL to be safe.
    LoadedWithoutDll,
    /// The start left out every mod to be safe.
    AllModsOff,
    OffByPlayer,
    /// FableExt kept it off.
    Blocked(Box<Blocked>),
    NotInstalledYet,
    /// It was not loaded, and the record does not say why.
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
struct Blocked {
    /// For players.
    problem: Problem,
    /// FableExt's own words and codes, for a tooltip.
    original: String,
}

impl Outcome {
    /// One sentence for the details of a mod.
    fn text(&self) -> &str {
        match self {
            Self::Loaded => "It loaded.",
            Self::LoadedWithoutDll => {
                "It loaded without its DLL files, because the game started in safe mode."
            }
            Self::AllModsOff => "It did not load, because the game started in safe mode, without mods.",
            Self::OffByPlayer => "It was switched off by you.",
            Self::Blocked(b) => &b.problem.text,
            Self::NotInstalledYet => "It was not installed yet.",
            Self::Unknown => "It did not load. FableExt did not record why.",
        }
    }
}

/// Reads what FableExt recorded, or `None` when there is nothing that can be understood.
pub(crate) fn read(
    mods_dir: &Path,
    mods: &[ModListEntry],
    history: &[HistoryEntry],
) -> Option<LastSession> {
    let record: Record = serde_json::from_slice(&fs::read(mods_dir.join(RECORD_REL)).ok()?).ok()?;
    if record.schema != SCHEMA {
        return None;
    }
    let start = fs::read(mods_dir.join(START_REL))
        .ok()
        .and_then(|raw| serde_json::from_slice::<StartState>(&raw).ok());
    Some(LastSession {
        later_start_failed: start
            .is_some_and(|s| s.unfinished_starts > 0 && s.last_start_unix > record.ts_unix),
        changed_since: changed_since(&record, mods_dir, mods, history),
        record,
    })
}

fn changed_since(
    record: &Record,
    mods_dir: &Path,
    mods: &[ModListEntry],
    history: &[HistoryEntry],
) -> bool {
    let later = |secs: u64| secs > record.ts_unix;
    let written = |rel: &str| {
        let time = fs::metadata(mods_dir.join(rel)).and_then(|m| m.modified()).ok()?;
        Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())
    };
    let gone = |id: &String| !mods.iter().any(|m| m.mod_id == *id);
    DECIDING_FILES.iter().any(|rel| written(rel).is_some_and(later))
        || mods.iter().any(|m| installed_at(m).is_some_and(later))
        || record.loaded_mods.iter().chain(record.disabled_mods.keys()).any(gone)
        // An order that was reset leaves no file behind.
        || history
            .iter()
            .filter(|e| decides_what_loads(e.kind))
            .filter_map(|e| u64::try_from(dates::parse_utc(&e.timestamp)?).ok())
            .any(later)
}

fn decides_what_loads(kind: HistoryKind) -> bool {
    match kind {
        HistoryKind::ModToggle
        | HistoryKind::BulkToggle
        | HistoryKind::LoadOrder
        | HistoryKind::Install
        | HistoryKind::Remove
        | HistoryKind::LoadoutApply
        | HistoryKind::Rollback => true,
        HistoryKind::ConfigSave | HistoryKind::Launch | HistoryKind::VanillaMount => false,
    }
}

fn installed_at(entry: &ModListEntry) -> Option<u64> {
    entry.install_marker.as_ref().map(|m| m.installed_unix_secs)
}

impl LastSession {
    fn when(&self) -> String {
        dates::friendly(i64::try_from(self.record.ts_unix).unwrap_or(0))
    }

    /// Whether a problem kept this mod off, not the player.
    fn kept_off(&self, id: &str) -> bool {
        let r = &self.record;
        !r.loaded_mods.contains(id)
            && (r.disabled_mods.contains_key(id)
                || r.disabled_reasons.get(id).is_some_and(|reason| reason != BY_PLAYER))
    }

    fn outcome(&self, entry: &ModListEntry, names: &ModNames) -> Outcome {
        let r = &self.record;
        let id = &entry.mod_id;
        if r.loaded_mods.contains(id) {
            return if r.safe_mode == "no_native" && entry.trust_level == ModTrustLevel::Native {
                Outcome::LoadedWithoutDll
            } else {
                Outcome::Loaded
            };
        }
        let reason = r.disabled_reasons.get(id).map_or("", String::as_str);
        if self.kept_off(id) {
            let codes = r.disabled_mods.get(id).map_or(&[][..], Vec::as_slice);
            return Outcome::Blocked(Box::new(blocked(entry, codes, reason, names)));
        }
        if reason == BY_PLAYER {
            return Outcome::OffByPlayer;
        }
        if installed_at(entry).is_some_and(|at| at > r.ts_unix) {
            Outcome::NotInstalledYet
        } else if r.safe_mode == "no_mods" {
            Outcome::AllModsOff
        } else {
            Outcome::Unknown
        }
    }

    /// What else the player should know about this start.
    fn remarks(&self, game_running: bool) -> Vec<&'static str> {
        let mut all = Vec::new();
        match (self.record.safe_mode.as_str(), self.record.boot_loop_guarded) {
            ("no_mods", true) => all.push(
                "The game had closed too early several times, so FableExt started it without mods.",
            ),
            ("no_mods", false) => all.push("The game started in safe mode, without mods."),
            ("no_native", true) => all.push(
                "The game had closed too early several times, so FableExt left out every mod's DLL files.",
            ),
            ("no_native", false) => {
                all.push("The game started in safe mode, without the DLL files of mods.");
            }
            _ => {}
        }
        // While the game runs, it may simply not be that far yet.
        if self.later_start_failed && !game_running {
            all.push("The game was started again after that, but it closed before your mods were ready.");
        }
        if self.changed_since {
            all.push("Something has changed since then, so it can be different next time.");
        }
        all
    }
}

/// Puts FableExt's reason in words for players.
fn blocked(entry: &ModListEntry, codes: &[String], reason: &str, names: &ModNames) -> Blocked {
    let code = codes.first().map_or("", String::as_str);
    let name = &entry.name;
    let say = |text: String, fix: &str| Problem { text, fix: fix.to_owned() };
    let problem = if let Some(kept) = reason
        .strip_suffix("' loads first, so it stays on")
        .and_then(|rest| rest.rsplit_once(". '"))
        .map(|(_, id)| names.of(id))
    {
        say(
            format!("{name} does not work together with {kept}, which loads first."),
            "Switch one of them off.",
        )
    } else if let Some(needed) = reason
        .strip_prefix("requires '")
        .and_then(|rest| rest.strip_suffix("', which was disabled"))
        .map(|id| names.of(id))
    {
        say(format!("{name} needs {needed}, which did not load."), "Look at that mod first.")
    } else if code == "FX-E406" {
        say(
            format!("A DLL file of {name} could not start."),
            "Look for an update of the mod, or for another file it needs.",
        )
    } else if code == "FX-E304" {
        say(
            format!("{name} needs a part of the game that FableExt does not know in your version of the game."),
            "Look for a newer support file or an update of FableExt.",
        )
    } else if code == PLUGIN_CRASHES_CODE {
        say(
            format!("{name} crashed the game, so FableExt leaves it out."),
            "Look for an update of the mod. To try it again as it is, switch it off and on.",
        )
    } else if !reason.is_empty() {
        wording::problem(code, reason, "", &|id| names.of(id).to_owned())
    } else if let Some(help) = codes::lookup(code) {
        say(help.meaning.to_owned(), "")
    } else {
        say(format!("FableExt kept {name} off."), "")
    };
    let original = match (reason, codes.join(", ")) {
        ("", codes) => codes,
        (reason, codes) if codes.is_empty() => reason.to_owned(),
        (reason, codes) => format!("{reason} ({codes})"),
    };
    Blocked { problem, original }
}

impl ModsApp {
    /// Reads the record again. It is one small file, so this also follows every edit.
    pub(crate) fn refresh_last_session(&mut self) {
        self.last_session = match (&self.mods_dir, &self.report) {
            (Some(dir), Some(report)) => read(dir, &report.mods, &self.history_entries),
            _ => None,
        };
    }

    /// Whether FableExt kept off this mod, which is on, and nothing has changed since.
    pub(crate) fn was_kept_off(&self, entry: &ModListEntry) -> bool {
        entry.state == ModLoadState::On
            && self.last_session.as_ref().is_some_and(|s| !s.changed_since && s.kept_off(&entry.mod_id))
    }

    /// For the status bar and **Fix a problem**.
    pub(crate) fn last_session_summary(&self) -> Option<String> {
        // The crash finder switches mods off and on by itself, and says so.
        if self.bisect_session.is_some() {
            return None;
        }
        let mods = self.report.iter().flat_map(|r| &r.mods);
        let names: Vec<&str> =
            mods.filter(|m| self.was_kept_off(m)).map(|m| m.name.as_str()).collect();
        (!names.is_empty())
            .then(|| format!("{} did not load the last time you played.", wording::names(&names)))
    }

    /// The part of a mod's details about the last start. Nothing before the first one.
    pub(crate) fn render_last_session_card(&self, ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
        let Some(session) = &self.last_session else {
            return;
        };
        let outcome = session.outcome(entry, &self.mod_names());
        ui.add_space(8.0);
        theme::card_frame(p, false, 11).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Last time you played")
                        .size(12.0)
                        .semibold()
                        .color(p.text_secondary),
                );
                ui.label(RichText::new(session.when()).size(12.0).color(p.text_muted));
            });
            ui.add_space(4.0);
            render_outcome(ui, p, &outcome, !session.changed_since);
            if session.changed_since && outcome != Outcome::NotInstalledYet {
                ui.label(
                    RichText::new("Something has changed since then, so it can be different next time.")
                        .size(12.0)
                        .color(p.text_muted),
                );
            }
        });
    }

    /// The whole last start: which mods loaded, and why the others did not.
    pub(crate) fn render_last_session_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.last_session_open {
            return;
        }
        let Some(session) = &self.last_session else {
            self.last_session_open = false;
            return;
        };
        let names = self.mod_names();
        let mods = self.ordered_mod_entries();
        let running = self.report.as_ref().is_some_and(|r| r.game_running);
        let (mut loaded, mut others, mut off) = (Vec::new(), Vec::new(), Vec::new());
        for m in &mods {
            match session.outcome(m, &names) {
                Outcome::Loaded => loaded.push(m.name.as_str()),
                Outcome::OffByPlayer => off.push(m.name.as_str()),
                Outcome::NotInstalledYet => {}
                // One line about the whole start says it for all of them.
                Outcome::AllModsOff => {}
                outcome => others.push((m, outcome)),
            }
        }
        let (mut close, mut logs) = (false, false);
        let mut show: Option<String> = None;
        theme::dialog("Last time you played", 520.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                let total = session.record.loaded_mods.len();
                ui.label(
                    RichText::new(format!(
                        "{}. {} loaded.",
                        session.when(),
                        count(total, "mod", "mods")
                    ))
                    .color(p.text_primary),
                );
                for remark in session.remarks(running) {
                    ui.label(RichText::new(remark).color(p.text_secondary));
                }
                if !others.is_empty() {
                    theme::group_title(ui, p, "Needs a look");
                    theme::list_group(ui, p, |ui| {
                        for (nth, (m, outcome)) in others.iter().enumerate() {
                            if nth > 0 {
                                ui.add_space(4.0);
                                let line = egui::Stroke::new(1.0, p.border_subtle);
                                let y = ui.cursor().top();
                                ui.painter().hline(ui.max_rect().x_range().shrink(8.0), y, line);
                                ui.add_space(4.0);
                            }
                            if render_mod(ui, p, m, outcome, !session.changed_since) {
                                show = Some(m.mod_id.clone());
                            }
                        }
                    });
                }
                for (title, list) in [("Switched off by you", &off), ("Loaded", &loaded)] {
                    if !list.is_empty() {
                        theme::group_title(ui, p, title);
                        ui.label(RichText::new(list.join(", ")).color(p.text_primary));
                    }
                }
            });
            theme::dialog_footer(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    logs = ui.button("Open game logs").clicked();
                    close = ui.button("Close").clicked();
                });
            });
        });
        if close || logs || show.is_some() {
            self.last_session_open = false;
        }
        if logs {
            self.navigate_to_page(ActivePage::Logs);
        } else if let Some(mod_id) = show {
            self.navigate_to_page(ActivePage::Mods);
            self.select_mod(mod_id, Some(InspectorTab::Overview));
            self.compact_inspector_open = true;
        }
    }
}

/// One mod of the dialog. Its name opens its details; returns whether that was pressed.
fn render_mod(ui: &mut Ui, p: &Palette, m: &ModListEntry, outcome: &Outcome, current: bool) -> bool {
    egui::Frame::new()
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            let name = RichText::new(&m.name).semibold().color(p.text_primary);
            let button = egui::Button::new(name).truncate().fill(p.hover);
            let clicked = ui.add(button).on_hover_text("Show this mod").clicked();
            render_outcome(ui, p, outcome, current);
            clicked
        })
        .inner
}

/// `current` is false when the player may have solved it already.
fn render_outcome(ui: &mut Ui, p: &Palette, outcome: &Outcome, current: bool) {
    let color = match outcome {
        Outcome::Blocked(_) | Outcome::LoadedWithoutDll if current => p.gold,
        _ => p.text_primary,
    };
    let label = ui.label(RichText::new(outcome.text()).color(color));
    if let Outcome::Blocked(b) = outcome {
        if !b.original.is_empty() {
            label.on_hover_text(&b.original);
        }
        if current && !b.problem.fix.is_empty() {
            ui.label(RichText::new(&b.problem.fix).size(12.5).color(p.text_secondary));
        }
    }
}

#[cfg(test)]
#[path = "last_session_tests.rs"]
mod tests;
