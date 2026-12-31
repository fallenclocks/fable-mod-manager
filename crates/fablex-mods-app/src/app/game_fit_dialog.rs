//! The "Mods and your game version" window: which changes no longer fit the game's files. The
//! comparison itself is in [`crate::game_fit`] and runs on a worker thread.

use super::library_jobs::Work;
use super::*;
use crate::game_fit::{self, GameFit};
use crate::wording::count;

/// Everything the window remembers.
#[derive(Default)]
pub(crate) struct GameFitUi {
    pub(super) open: bool,
    result: Option<Result<GameFit, String>>,
}

impl ModsApp {
    /// Opens the window and starts comparing.
    pub(crate) fn open_game_fit(&mut self) {
        self.game_fit = GameFitUi { open: true, result: None };
        if self.fableext_root().is_some() {
            self.request_read(LibraryRead::GameFit);
        }
    }

    /// The comparison, for a worker thread.
    pub(super) fn game_fit_work(&self, mods_dir: PathBuf) -> Option<Work> {
        let root = self.fableext_root()?;
        Some(Box::new(move || {
            let result = game_fit::compare(&root, &mods_dir);
            Box::new(move |app| app.game_fit.result = Some(result))
        }))
    }

    pub(super) fn render_game_fit_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.game_fit.open {
            return;
        }
        let (mut close, mut updates, mut show) = (false, false, None);
        theme::dialog("Mods and your game version", 540.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| self.game_fit_body(ui, p, &mut show));
            theme::dialog_footer(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let bad = matches!(&self.game_fit.result, Some(Ok(fit)) if !fit.misfits.is_empty());
                    if bad && ui.button("Look for mod updates").clicked() {
                        updates = true;
                    }
                    close = ui.button("Close").clicked();
                });
            });
        });
        if close || updates || show.is_some() {
            self.game_fit = GameFitUi::default();
        }
        if updates {
            self.navigate_to_page(ActivePage::Updates);
        }
        if let Some(mod_id) = show {
            self.navigate_to_page(ActivePage::Mods);
            self.select_mod(mod_id.clone(), None);
            self.scroll_to_mod = Some(mod_id);
            self.compact_inspector_open = true;
        }
    }

    fn game_fit_body(&self, ui: &mut Ui, p: &Palette, show: &mut Option<String>) {
        let note = |ui: &mut Ui, text: String| {
            ui.label(RichText::new(text).size(12.0).color(p.text_secondary));
        };
        let fit = match &self.game_fit.result {
            Some(Ok(fit)) => fit,
            Some(Err(err)) => {
                ui.colored_label(p.coral, format!("Could not compare your mods with the game: {err}"));
                return;
            }
            None if self.is_reading(&LibraryRead::GameFit) => {
                theme::working(ui, p, LibraryRead::GameFit.label());
                note(ui, "This can take a minute. You can close this window and come back.".to_owned());
                return;
            }
            None => {
                ui.label("Choose the folder that contains Fable.exe first.");
                return;
            }
        };
        if !fit.misfits.is_empty() {
            let mods = count(fit.misfits.len(), "mod has", "mods have");
            let text = format!("{mods} changes that do not fit your version of the game.");
            theme::outcome(ui, p, false, text);
            ui.label(RichText::new("FableExt skips these changes. The rest of the mod still works. An update of the mod may fix it.").color(p.text_secondary));
            ui.add_space(6.0);
            theme::list_group(ui, p, |ui| {
                for (mod_id, changes) in &fit.misfits {
                    let name = self.mod_name(mod_id);
                    theme::control_row(ui, p, &name, "", |ui| {
                        let button = ui.button("Show");
                        button.widget_info(|| {
                            let label = format!("Show {name}");
                            egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                        });
                        if button.clicked() {
                            *show = Some(mod_id.clone());
                        }
                    });
                    let inside = Margin { left: 10, right: 10, top: 0, bottom: 8 };
                    egui::Frame::new().inner_margin(inside).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for change in changes {
                            let why = if change.file_changed {
                                "looks different in your game"
                            } else {
                                "was not found or can't be read"
                            };
                            let text = RichText::new(format!("{} {why}", change.file));
                            ui.label(text.size(12.0).color(p.text_secondary))
                                .on_hover_text(&change.detail);
                        }
                    });
                }
            });
        } else if fit.compared > 0 {
            theme::outcome(ui, p, true, "Your mods fit your version of the game.");
            note(ui, format!("Compared with {} of the game.", count(fit.compared, "file", "files")));
        } else if fit.not_compared == 0 {
            ui.label("None of the mods that are on change the game's data, so there is nothing to compare.");
        }
        ui.add_space(6.0);
        if fit.not_compared > 0 {
            let databases = count(fit.not_compared, "game database", "game databases");
            note(ui, format!("Changes to {databases} can only be checked while the game runs."));
        }
        note(ui, "This compares changes to the game's data. Scripts, DLLs and replaced files can still have problems.".to_owned());
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable;
    use tempfile::TempDir;

    use super::super::pointer_tests::{window_on, Window};
    use super::*;
    use crate::game_fit::tests::{add_patch, write_items, FILE};

    fn click(w: &mut Window, label: &str) {
        w.h.run_steps(4);
        let button = w.rect(label);
        assert!(w.h.ctx.content_rect().contains_rect(button), "{label}: {button:?}");
        w.click(button.center(), egui::PointerButton::Primary);
    }

    #[test]
    fn mods_that_no_longer_fit_are_listed_and_lead_to_the_mod() {
        for size in [[1024.0, 680.0], [640.0, 400.0], [427.0, 267.0]] {
            let game = TempDir::new().unwrap();
            std::fs::write(game.path().join("Fable.exe"), b"game").unwrap();
            write_items(game.path(), "sword_iron_v2");
            add_patch(game.path(), "stronger", FILE);
            add_patch(game.path(), "zz_lost", "Media/Data/Gone.bxml");
            let mut w = window_on(game, ViewDensity::Compact, size);
            w.h.state_mut().run_attention_action(AttentionAction::CheckModsFit);
            w.h.run();
            w.h.get_by_label("2 mods have changes that do not fit your version of the game.");
            w.h.get_by_label_contains("Items.bxml looks different");
            w.h.get_by_label_contains("Gone.bxml was not found");
            w.h.get_by_label("Show stronger").scroll_to_me();
            click(&mut w, "Show stronger");
            assert!(!w.app().game_fit.open);
            assert_eq!((w.app().active_page, w.selected()), (ActivePage::Mods, "stronger"));
        }
    }

    #[test]
    fn mods_that_fit_are_said_to_fit() {
        let game = TempDir::new().unwrap();
        std::fs::write(game.path().join("Fable.exe"), b"game").unwrap();
        write_items(game.path(), "sword_iron");
        add_patch(game.path(), "stronger", FILE);
        let mut w = window_on(game, ViewDensity::Compact, [640.0, 400.0]);
        w.h.state_mut().open_game_fit();
        w.h.run();
        w.h.get_by_label("Your mods fit your version of the game.");
        click(&mut w, "Close");
        assert!(!w.app().any_modal_open());
    }
}
