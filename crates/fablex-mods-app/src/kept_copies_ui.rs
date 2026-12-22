//! Notice on the Mods page about old mod copies stranded by an install that never finished.

use std::path::{Path, PathBuf};

use egui::{CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui};
use fablex_install::{forget_copy, interrupted_copies, put_back_kept_copy, InterruptedCopy};

use crate::app::ModsApp;
use crate::history::{self, HistoryKind};
use crate::theme::Palette;

/// Stranded copies of the open library.
#[derive(Debug, Default)]
pub(crate) struct KeptCopiesState {
    /// Library that `copies` was read from, or `None` when it must be read again.
    library: Option<PathBuf>,
    copies: Vec<InterruptedCopy>,
}

impl KeptCopiesState {
    /// Looks at the disk again on the next frame, after mods were installed or removed.
    pub(crate) fn rescan(&mut self) {
        self.library = None;
    }

    fn sync_library(&mut self, mods_dir: &Path) {
        if self.library.as_deref() != Some(mods_dir) {
            self.library = Some(mods_dir.to_path_buf());
            self.copies = interrupted_copies(mods_dir);
        }
    }
}

enum Choice {
    PutBack,
    OpenFolder,
    Leave,
}

fn display_name(copy: &InterruptedCopy) -> &str {
    copy.name.as_deref().unwrap_or(&copy.mod_id)
}

fn not_installed_text(copy: &InterruptedCopy) -> String {
    let name = display_name(copy);
    format!("An install didn't finish, so {name} is not installed right now.")
}

impl ModsApp {
    /// Reads the stranded copies again if the library was opened or changed.
    pub(crate) fn sync_kept_copies(&mut self) {
        let Some(mods_dir) = &self.mods_dir else {
            return;
        };
        self.kept_copies.sync_library(mods_dir);
        if let Some(report) = &self.report {
            // Installed again by another program since the library was opened.
            self.kept_copies
                .copies
                .retain(|c| !report.mods.iter().any(|m| m.mod_id == c.mod_id));
        }
    }

    /// One sentence about the first stranded copy, for the attention line.
    pub(crate) fn kept_copies_summary(&self) -> Option<String> {
        self.mods_dir.as_ref()?;
        self.kept_copies.copies.first().map(not_installed_text)
    }

    /// Says where each stranded copy is and offers to put it back. Draws nothing without one.
    pub(crate) fn render_kept_copies_notice(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            return;
        };
        self.sync_kept_copies();
        if self.kept_copies.copies.is_empty() {
            return;
        }
        let game_running = self.is_game_running();
        let mut chosen: Option<(InterruptedCopy, Choice)> = None;
        egui::Frame::new()
            .fill(p.gold_soft)
            .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.55)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let copies = &self.kept_copies.copies;
                // Many copies scroll, so the mod list below always keeps its place.
                ScrollArea::vertical()
                    .id_salt("kept_copies_scroll")
                    .max_height(ui.ctx().content_rect().height() * 0.35)
                    .show(ui, |ui| {
                        for copy in copies {
                            let name = display_name(copy);
                            // Several copies need buttons that can be told apart.
                            let it = if copies.len() == 1 { "it" } else { name };
                            ui.label(
                                RichText::new(not_installed_text(copy))
                                    .strong()
                                    .color(p.gold),
                            );
                            let version = copy
                                .version
                                .as_ref()
                                .map_or_else(String::new, |v| format!(" (v{v})"));
                            ui.label(
                                RichText::new(format!(
                                    "Its previous copy{version} is safe at {}",
                                    copy.path.display()
                                ))
                                .size(12.0)
                                .color(p.text_primary),
                            );
                            if game_running {
                                ui.label(
                                    RichText::new("Close the game to put it back.")
                                        .size(12.0)
                                        .color(p.text_primary),
                                );
                            }
                            ui.horizontal_wrapped(|ui| {
                                let mut pick = |choice| chosen = Some((copy.clone(), choice));
                                if ui
                                    .add_enabled(!game_running, egui::Button::new(format!("Put {it} back")))
                                    .clicked()
                                {
                                    pick(Choice::PutBack);
                                }
                                if ui
                                    .button(format!("Show {it} in Explorer"))
                                    .clicked()
                                {
                                    pick(Choice::OpenFolder);
                                }
                                if ui
                                    .button(format!("Leave {it} there"))
                                    .on_hover_text("Keep the copy where it is and stop showing this")
                                    .clicked()
                                {
                                    pick(Choice::Leave);
                                }
                            });
                        }
                    });
            });
        ui.add_space(6.0);

        let Some((copy, choice)) = chosen else {
            return;
        };
        let name = display_name(&copy).to_owned();
        if !matches!(choice, Choice::OpenFolder) {
            // Moves folders, or changes which ones the app keeps.
            self.release_library_files();
        }
        match choice {
            Choice::PutBack => match put_back_kept_copy(&mods_dir, &copy) {
                Ok(()) => {
                    let done = format!("Put back the previous copy of {name}.");
                    history::record_event(&mods_dir, HistoryKind::Install, done.clone());
                    self.push_toast(false, done, None);
                    self.refresh_all();
                }
                Err(err) => {
                    self.push_toast(true, format!("Could not put {name} back: {err}"), None);
                }
            },
            Choice::OpenFolder => {
                if let Err(err) = self.platform.open_local_path(&copy.path) {
                    self.push_toast(true, err, None);
                }
            }
            Choice::Leave => match forget_copy(&copy) {
                Ok(()) => self.push_toast(
                    false,
                    format!("The copy of {name} stays at {}.", copy.path.display()),
                    None,
                ),
                Err(err) => self.push_toast(true, err.to_string(), None),
            },
        }
        self.kept_copies.rescan();
    }
}
