//! Reviewing and clearing old mod copies, backups and modpacks. Only what the player ticked is
//! cleared, and it goes to the Recycle Bin. What does not fit there is asked about again.

use crate::theme::Weight as _;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use egui::{Margin, RichText, Ui};
use fablex_install::old_copies::{clear_old_copy, ClearTo, OldCopy, OldCopyKind};
use serde::{Deserialize, Serialize};

use crate::app::ModsApp;
use crate::config_editor::atomic_write_text;
use crate::dates;
use crate::history::{self, HistoryKind};
use crate::mod_insights::format_bytes;
use crate::theme::{self, Palette};

/// The app suggests a look at the old copies when they grew by this much since the last look.
pub(crate) const SUGGEST_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// How many of each kind **Choose older ones** leaves alone.
const KEEP_NEWEST: usize = 5;
const SEEN_REL: &str = "_runtime/fmm_old_copies_seen.json";

/// Size of the old copies when the player last looked through them.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Seen {
    bytes: u64,
}

fn load_seen(mods_dir: &Path) -> u64 {
    fs::read_to_string(mods_dir.join(SEEN_REL))
        .ok()
        .and_then(|raw| serde_json::from_str::<Seen>(&raw).ok())
        .map_or(0, |seen| seen.bytes)
}

/// State of the review dialog.
#[derive(Debug, Default)]
pub(crate) struct OldCopiesState {
    open: bool,
    chosen: BTreeSet<PathBuf>,
    /// Copies the Recycle Bin did not take, with the reason, until the player decides.
    refused: Vec<(OldCopy, String)>,
    /// Library and size of the last look.
    seen: Option<(PathBuf, u64)>,
}

impl OldCopiesState {
    pub(crate) const fn dialog_open(&self) -> bool {
        self.open
    }
}

const fn heading(kind: OldCopyKind) -> (&'static str, &'static str) {
    match kind {
        OldCopyKind::Mod => (
            "Old mod versions",
            "Mods you updated or removed that did not fit in the Recycle Bin.",
        ),
        OldCopyKind::Saves => ("Save backups", "Including the ones made before each restore."),
        OldCopyKind::Settings => ("Settings backups", "Mod settings, loadouts and load order."),
        OldCopyKind::Setup => ("Backups of your whole setup", "Private copies of your mods, settings and loadouts."),
        OldCopyKind::Modpack => ("Modpacks you exported", "Copies elsewhere are not affected."),
    }
}

/// Name for the player, without the date that is part of most file names.
fn title(copy: &OldCopy) -> String {
    let name = match copy.kind {
        OldCopyKind::Mod => {
            let version = copy.version.as_ref().map(|v| format!(" {v}"));
            return format!("{}{}", copy.name, version.unwrap_or_default());
        }
        OldCopyKind::Saves => return crate::save_backups_ui::backup_title(&copy.name),
        OldCopyKind::Settings => return "Settings backup".to_owned(),
        OldCopyKind::Setup => return "Whole setup".to_owned(),
        OldCopyKind::Modpack => copy.name.as_str(),
    };
    let stem = name
        .strip_suffix(".fmmpack.zip")
        .or_else(|| name.strip_suffix(".zip"))
        .unwrap_or(name);
    let date_at = stem.len().checked_sub("-2026-12-25T04-25-17Z".len());
    date_at
        .and_then(|at| Some((stem.get(..at)?, stem.get(at + 1..)?)))
        .filter(|(label, date)| !label.is_empty() && dates::parse_utc(date).is_some())
        .map_or_else(|| stem.to_owned(), |(label, _)| label.to_owned())
}

fn size_of<'a>(copies: impl Iterator<Item = &'a OldCopy>) -> u64 {
    copies.map(|c| c.bytes).fold(0, u64::saturating_add)
}

impl ModsApp {
    /// Reads when the player last looked, if that matters yet.
    pub(crate) fn sync_old_copies(&mut self) {
        let Some(mods_dir) = &self.mods_dir else {
            return;
        };
        let state = &mut self.old_copies;
        if state.seen.as_ref().is_none_or(|(dir, _)| dir != mods_dir)
            && self.storage_summary.old_copies_bytes() >= SUGGEST_BYTES
        {
            state.seen = Some((mods_dir.clone(), load_seen(mods_dir)));
        }
    }

    /// A suggestion to look through the old copies, once they take a lot of space.
    pub(crate) fn old_copies_summary(&self) -> Option<String> {
        let bytes = self.storage_summary.old_copies_bytes();
        if self.mods_dir.is_none() || bytes < SUGGEST_BYTES {
            return None;
        }
        let state = &self.old_copies;
        let seen = state.seen.as_ref().map_or(0, |(_, bytes)| *bytes);
        (bytes >= seen.saturating_add(SUGGEST_BYTES)).then(|| {
            format!(
                "Old mod versions and backups use {}. You can clear the ones you don't need.",
                format_bytes(bytes)
            )
        })
    }

    pub(crate) fn open_old_copies(&mut self) {
        self.old_copies.open = true;
        self.old_copies.chosen.clear();
        self.old_copies.refused.clear();
    }

    pub(crate) fn close_old_copies(&mut self) {
        self.old_copies.open = false;
        self.old_copies.refused.clear();
        // Having looked is enough. Asked again only when there is a lot more.
        let bytes = self.storage_summary.old_copies_bytes();
        if let Some(mods_dir) = self.mods_dir.clone().filter(|_| bytes >= SUGGEST_BYTES) {
            if let Ok(text) = serde_json::to_string(&Seen { bytes }) {
                let _ = atomic_write_text(&mods_dir.join(SEEN_REL), &text);
            }
            self.old_copies.seen = Some((mods_dir, bytes));
        }
    }

    /// The line and button inside the Storage card.
    pub(crate) fn old_copies_line(&self) -> String {
        let copies = &self.storage_summary.old_copies;
        match copies.len() {
            0 => "No old mod versions or backups are kept.".to_owned(),
            1 => format!("1 old mod version or backup: {}", format_bytes(copies[0].bytes)),
            n => format!(
                "{n} old mod versions and backups: {}",
                format_bytes(self.storage_summary.old_copies_bytes())
            ),
        }
    }

    pub(crate) fn render_old_copies_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.old_copies.open || self.is_changing_library() {
            return;
        }
        if !self.old_copies.refused.is_empty() {
            self.render_refused_copies(ctx, p);
            return;
        }
        let copies = self.storage_summary.old_copies.clone();
        let chosen = &mut self.old_copies.chosen;
        chosen.retain(|path| copies.iter().any(|c| c.path == *path && c.needed.is_none()));
        let (mut clear, mut close) = (false, false);
        theme::dialog("Old mod versions and backups", 520.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Tick what you no longer need. It goes to the Recycle Bin, so you can still get it back. Your installed mods and current saves are not in this list.",
                    )
                    .color(p.text_secondary),
                );
                if copies.is_empty() {
                    ui.add_space(8.0);
                    ui.label("Nothing is kept right now.");
                }
                for group in copies.chunk_by(|a, b| a.kind == b.kind) {
                    render_group(ui, p, group, chosen);
                }
            });
            theme::dialog_footer(ui, |ui| {
                let picked: Vec<&OldCopy> =
                    copies.iter().filter(|c| chosen.contains(&c.path)).collect();
                ui.horizontal_wrapped(|ui| {
                    let label = match picked.len() {
                        0 => "Move to Recycle Bin".to_owned(),
                        n => format!(
                            "Move {n} to Recycle Bin ({})",
                            format_bytes(size_of(picked.iter().copied()))
                        ),
                    };
                    clear = theme::primary_button(
                        ui,
                        p,
                        None,
                        &label,
                        !picked.is_empty(),
                        "Tick something first.",
                    )
                    .clicked();
                    let older: Vec<&OldCopy> = copies
                        .chunk_by(|a, b| a.kind == b.kind)
                        .flat_map(|group| group.iter().skip(KEEP_NEWEST))
                        .filter(|c| c.needed.is_none())
                        .collect();
                    if !older.is_empty()
                        && ui
                            .button("Choose older ones")
                            .on_hover_text(format!(
                                "Ticks all but the newest {KEEP_NEWEST} of each kind"
                            ))
                            .clicked()
                    {
                        chosen.extend(older.iter().map(|c| c.path.clone()));
                    }
                    close = ui.button("Close").clicked();
                });
            });
        });
        if clear {
            let picked: Vec<OldCopy> = copies
                .into_iter()
                .filter(|c| self.old_copies.chosen.contains(&c.path))
                .collect();
            self.clear_old_copies(picked, ClearTo::RecycleBin);
        } else if close {
            self.close_old_copies();
        }
    }

    /// Asks about copies the Recycle Bin did not take.
    fn render_refused_copies(&mut self, ctx: &egui::Context, p: &Palette) {
        let refused = self.old_copies.refused.clone();
        let (mut delete, mut keep) = (false, false);
        theme::dialog("Delete these for good?", 480.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                ui.label("The Recycle Bin did not take these. They are still there:");
                for (copy, why) in &refused {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("{} ({})", title(copy), format_bytes(copy.bytes)))
                            .semibold(),
                    );
                    ui.label(RichText::new(why).size(12.0).color(p.text_secondary));
                }
            });
            theme::dialog_footer(ui, |ui| {
                ui.colored_label(p.coral, "Deleting for good can't be undone.");
                ui.horizontal_wrapped(|ui| {
                    keep = ui.button("Keep them").clicked();
                    let bytes = format_bytes(size_of(refused.iter().map(|(c, _)| c)));
                    delete = theme::danger_button(ui, &format!("Delete for good ({bytes})")).clicked();
                });
            });
        });
        if delete {
            let copies = refused.into_iter().map(|(copy, _)| copy).collect();
            self.clear_old_copies(copies, ClearTo::Nowhere);
        } else if keep {
            self.old_copies.refused.clear();
        }
    }

    fn clear_old_copies(&mut self, copies: Vec<OldCopy>, to: ClearTo) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            return;
        };
        self.old_copies.refused.clear();
        let read = self.library_reader();
        self.write_library("Clearing old copies…".to_owned(), move || {
            let (mut done, mut bytes, mut refused) = (0, 0_u64, Vec::new());
            for copy in copies {
                match clear_old_copy(&mods_dir, &copy, to) {
                    Ok(()) => {
                        done += 1;
                        bytes = bytes.saturating_add(copy.bytes);
                    }
                    Err(err) => refused.push((copy, err.to_string())),
                }
            }
            let what = if done == 1 { "1 old copy".to_owned() } else { format!("{done} old copies") };
            let text = match to {
                ClearTo::RecycleBin => {
                    format!("Moved {what} to the Recycle Bin ({}).", format_bytes(bytes))
                }
                ClearTo::Nowhere => format!("Deleted {what} ({}).", format_bytes(bytes)),
            };
            if done > 0 {
                history::record_event(&mods_dir, HistoryKind::Remove, text.clone());
            }
            let read = read();
            Box::new(move |app| {
                if done > 0 {
                    app.push_toast(false, text, None);
                }
                if to == ClearTo::RecycleBin {
                    app.old_copies.refused = refused;
                } else if let Some((copy, why)) = refused.first() {
                    let text = format!("Could not delete {}: {why}", title(copy));
                    app.push_toast(true, text, None);
                }
                app.kept_copies.rescan();
                app.show_changed_library(read);
            })
        });
    }
}

fn render_group(ui: &mut Ui, p: &Palette, group: &[OldCopy], chosen: &mut BTreeSet<PathBuf>) {
    let (name, note) = heading(group[0].kind);
    ui.add_space(8.0);
    theme::card_frame(p, false, 10)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let total = format_bytes(size_of(group.iter()));
            ui.label(RichText::new(format!("{name}: {total}")).semibold().color(p.text_primary));
            ui.label(RichText::new(note).size(12.0).color(p.text_secondary));
            for copy in group {
                let mut on = chosen.contains(&copy.path);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(copy.needed.is_none(), |ui| {
                        let changed = theme::checkbox(ui, p, &mut on, title(copy))
                            .on_hover_text(copy.path.display().to_string())
                            .changed();
                        if changed && on {
                            chosen.insert(copy.path.clone());
                        } else if changed {
                            chosen.remove(&copy.path);
                        }
                    });
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            dates::friendly(copy.made_at as i64),
                            format_bytes(copy.bytes)
                        ))
                        .size(12.0)
                        .color(p.text_secondary),
                    );
                });
                if let Some(why) = copy.needed {
                    ui.label(RichText::new(why).size(12.0).color(p.gold));
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable;
    use tempfile::TempDir;

    use super::*;
    use crate::app::scan_tests::{make_library, open_app};
    use crate::app::slow_job_tests::{draw_until, window};
    use crate::app::ActivePage;

    #[test]
    fn titles_leave_out_the_date() {
        let copy = |kind, name: &str| OldCopy {
            kind,
            name: name.to_owned(),
            version: (kind == OldCopyKind::Mod).then(|| "2.0".to_owned()),
            path: PathBuf::new(),
            bytes: 0,
            made_at: 0,
            needed: None,
        };
        for (kind, name, shown) in [
            (OldCopyKind::Mod, "Big Mod", "Big Mod 2.0"),
            (OldCopyKind::Saves, "2026-12-25T04-25-17Z-Before-combat.zip", "Before combat"),
            (OldCopyKind::Saves, "2026-12-25T04-25-17Z-before-restore.zip", "Before a restore"),
            (OldCopyKind::Saves, "mine.zip", "mine"),
            (OldCopyKind::Settings, "fmm-config-backup-2026-12-25T04-25-17Z.zip", "Settings backup"),
            (OldCopyKind::Modpack, "friends-2026-12-25T04-25-17Z.fmmpack.zip", "friends"),
            (OldCopyKind::Setup, "private-setup-2026-12-25T04-25-17Z.fmmbackup.zip", "Whole setup"),
            (OldCopyKind::Modpack, "é.zip", "é"),
        ] {
            assert_eq!(title(&copy(kind, name)), shown);
        }
    }

    #[test]
    fn only_ticked_copies_go_and_only_after_a_click() {
        let tmp = TempDir::new().unwrap();
        make_library(tmp.path(), &["mod_a"]);
        let mods_dir = tmp.path().join("FableExtMods");
        let saves = mods_dir.join("_save_backups");
        fs::create_dir_all(&saves).unwrap();
        for day in 1..=8 {
            let name = format!("2026-01-0{day}T10-00-00Z-Day-{day}.zip");
            fs::write(saves.join(&name), b"save").unwrap();
        }
        let kept = |day| saves.join(format!("2026-01-0{day}T10-00-00Z-Day-{day}.zip")).exists();
        let mut h = window(open_app(tmp.path()));
        h.state_mut().active_page = ActivePage::Preferences;
        h.run_steps(3);
        h.get_by_label("Review and clear…").scroll_to_me();
        h.run_steps(5);
        h.get_by_label("Review and clear…").click();
        h.run_steps(4);
        h.get_by_label("Choose older ones").click();
        h.run_steps(3);
        assert_eq!(h.state().old_copies.chosen.len(), 3);
        h.get_by_label("Day 2").click();
        h.run_steps(3);
        assert!((1..=8).all(kept));
        h.get_by_label_contains("Move 2 to Recycle Bin").click();
        h.run_steps(2);
        draw_until(&mut h, |app| {
            !app.is_changing_library() && app.storage_summary.old_copies.len() == 6
        });
        assert!(!kept(1) && kept(2) && !kept(3) && (4..=8).all(kept));
    }

    #[test]
    fn copies_the_bin_refuses_are_asked_about_again() {
        let tmp = TempDir::new().unwrap();
        make_library(tmp.path(), &["mod_a"]);
        let mods_dir = tmp.path().join("FableExtMods");
        let copy = mods_dir.join("_kept_mods/2026-01-01T00-00-00Z-1-0/big");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("data.bin"), b"x").unwrap();
        let mut h = window(open_app(tmp.path()));
        let old = h.state().storage_summary.old_copies.clone();
        assert_eq!(old.len(), 1);
        for answer in ["Keep them", "Delete for good (1 B)"] {
            h.state_mut().open_old_copies();
            h.state_mut().old_copies.refused = vec![(old[0].clone(), "It is too big.".to_owned())];
            h.run_steps(4);
            assert!(copy.exists());
            h.get_by_label(answer).click();
            h.run_steps(2);
            draw_until(&mut h, |app| {
                app.old_copies.refused.is_empty() && !app.is_changing_library()
            });
            assert_eq!(copy.exists(), answer == "Keep them");
        }
    }

    #[test]
    fn a_lot_of_old_copies_is_mentioned_once_until_there_is_much_more() {
        let tmp = TempDir::new().unwrap();
        make_library(tmp.path(), &["mod_a"]);
        let mut h = window(open_app(tmp.path()));
        h.state_mut().set_auto_refresh(false);
        let grow = |app: &mut ModsApp, bytes| {
            app.storage_summary.old_copies = vec![OldCopy {
                kind: OldCopyKind::Mod,
                name: "Big".to_owned(),
                version: None,
                path: PathBuf::from("x"),
                bytes,
                made_at: 0,
                needed: None,
            }];
            app.sync_old_copies();
        };
        let app = h.state_mut();
        grow(app, SUGGEST_BYTES - 1);
        assert_eq!(app.old_copies_summary(), None);
        grow(app, SUGGEST_BYTES);
        assert!(app.old_copies_summary().unwrap().contains("2.00 GB"));
        app.open_old_copies();
        app.close_old_copies();
        assert_eq!(app.old_copies_summary(), None);
        app.old_copies = OldCopiesState::default();
        grow(app, SUGGEST_BYTES * 2 - 1);
        assert_eq!(app.old_copies_summary(), None, "remembered after a restart");
        grow(app, SUGGEST_BYTES * 2);
        assert!(app.old_copies_summary().is_some());
    }
}
