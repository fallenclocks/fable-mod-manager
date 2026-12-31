//! The "Game support" window: looks for data for a new game version when the player asks. The work
//! itself is in [`crate::game_support`] and runs on a worker thread.

use super::background::Job;
use super::install_modals::describe_install;
use super::*;
use crate::fableext_setup::{CancelFlag, FABLEEXT_REPO};
use crate::game_support::{self, SupportCheck, SupportDownload};

/// Everything the window remembers.
#[derive(Default)]
pub(super) struct GameSupportUi {
    pub(super) open: bool,
    looking: Option<(Job<Result<SupportCheck, String>>, CancelFlag)>,
    found: Option<SupportCheck>,
    error: Option<String>,
}

/// What a click in the window asks for.
enum Action {
    Look,
    Install,
    AddFile,
    FableExt,
    Close,
}

impl ModsApp {
    /// Opens the window that looks for data for a new game version. This alone contacts nobody.
    pub fn open_game_support(&mut self) {
        self.game_support = GameSupportUi { open: true, ..GameSupportUi::default() };
    }

    /// Closes the window and stops looking.
    pub(super) fn close_game_support(&mut self) {
        if let Some((_, cancel)) = &self.game_support.looking {
            cancel.cancel();
        }
        self.game_support = GameSupportUi::default();
    }

    pub(super) fn poll_game_support(&mut self) {
        let Some(result) = self.game_support.looking.as_ref().and_then(|(job, _)| job.poll()) else {
            return;
        };
        self.game_support.looking = None;
        match result.unwrap_or_else(|why| Err(format!("Could not look for support data: {why}."))) {
            Ok(found) => self.game_support.found = Some(found),
            Err(err) => self.game_support.error = Some(err),
        }
    }

    pub(super) fn render_game_support_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.game_support.open {
            return;
        }
        let mut action = None;
        theme::dialog("Game support", 520.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| self.game_support_body(ui, p));
            theme::dialog_footer(ui, |ui| {
                if let Some(err) = &self.game_support.error {
                    ui.colored_label(p.coral, err);
                    ui.add_space(6.0);
                }
                ui.horizontal_wrapped(|ui| self.game_support_buttons(ui, p, &mut action));
            });
        });
        match action {
            Some(Action::Look) => self.look_for_game_support(ctx),
            Some(Action::Install) => self.install_game_support(),
            Some(Action::AddFile) => {
                self.close_game_support();
                self.run_attention_action(AttentionAction::AddSupportFile);
            }
            Some(Action::FableExt) => {
                self.close_game_support();
                self.open_fableext_setup();
            }
            Some(Action::Close) => self.close_game_support(),
            None => {}
        }
    }

    fn game_support_body(&self, ui: &mut Ui, p: &Palette) {
        let note = |ui: &mut Ui, text: String| {
            ui.label(RichText::new(text).size(12.0).color(p.text_secondary));
        };
        if self.game_support.looking.is_some() {
            theme::working(ui, p, "Looking on GitHub…");
            return;
        }
        let Some(found) = &self.game_support.found else {
            ui.label("After a Fable update, FableExt may not find everything in the game that mods use. A small file with support for the new version often comes out before the next FableExt.");
            ui.add_space(6.0);
            note(ui, format!("Looking contacts github.com/{FABLEEXT_REPO} and downloads the file if it is newer than yours. Nothing is installed until you confirm."));
            return;
        };
        let have = found.installed.map(|i| i.version);
        if let Some(new) = &found.newer {
            theme::stressed(ui, format!("Install game support data v{}?", new.version));
            if let Some(have) = have {
                ui.label(format!("You have v{have} now."));
            }
            if new.knows_game {
                theme::outcome(ui, p, true, "It supports your version of the game.");
            } else {
                theme::outcome(ui, p, false, "It does not list your version of the game yet, but it is newer than what you have.");
            }
            ui.add_space(4.0);
            note(ui, format!("From: {} ({})", new.url, format_bytes(new.size)));
            note(ui, "It matches the checksum published on GitHub.".to_owned());
            note(ui, "Your mods, settings and saves are not touched. Close Fable first.".to_owned());
            return;
        }
        match have {
            Some(have) => theme::stressed(ui, format!("You have the newest game support data (v{have}).")),
            None => theme::stressed(ui, "No game support data has been published yet."),
        };
        if found.installed.is_some_and(|i| i.knows_game) {
            theme::outcome(ui, p, true, "It supports your version of the game.");
        } else {
            ui.label("Your version of the game is not supported yet. FableExt searches the game for what it needs, so most mods keep working. Look again in a day or two, or see if there is a new FableExt.");
        }
    }

    fn game_support_buttons(&self, ui: &mut Ui, p: &Palette, action: &mut Option<Action>) {
        let state = &self.game_support;
        if state.looking.is_some() {
            if ui.button("Cancel").clicked() {
                *action = Some(Action::Close);
            }
            return;
        }
        match &state.found {
            None => {
                let ready = self.fableext_backend().is_some() && self.fableext_root().is_some();
                let hint = if self.fableext_root().is_none() {
                    "Choose the folder that contains Fable.exe first."
                } else {
                    "Downloads are not available in this build."
                };
                if theme::primary_button(ui, p, None, "Look on GitHub", ready, hint).clicked() {
                    *action = Some(Action::Look);
                }
                if ui.button("Use a file I have…").clicked() {
                    *action = Some(Action::AddFile);
                }
            }
            Some(SupportCheck { newer: Some(_), .. }) => {
                let hint = "Close the game first.";
                if theme::primary_button(ui, p, None, "Install", !self.is_game_running(), hint).clicked() {
                    *action = Some(Action::Install);
                }
            }
            Some(found) => {
                if !found.installed.is_some_and(|i| i.knows_game)
                    && ui.button(self.fableext_button_label()).clicked()
                {
                    *action = Some(Action::FableExt);
                }
            }
        }
        if ui.button("Close").clicked() {
            *action = Some(Action::Close);
        }
    }

    fn look_for_game_support(&mut self, ctx: &egui::Context) {
        let (Some(backend), Some(root), Some(mods_dir)) =
            (self.fableext_backend(), self.fableext_root(), self.mods_dir.clone())
        else {
            return;
        };
        let cancel = CancelFlag::default();
        let flag = cancel.clone();
        let job = Job::start("game-support", ctx, move || {
            game_support::check(&*backend, &root, &mods_dir, &flag)
        });
        self.game_support.error = None;
        match job {
            Ok(job) => self.game_support.looking = Some((job, cancel)),
            Err(err) => self.game_support.error = Some(format!("Could not start: {err}")),
        }
    }

    fn install_game_support(&mut self) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let Some(new) = self.game_support.found.take().and_then(|f| f.newer) else {
            return;
        };
        self.close_game_support();
        let read = self.library_reader();
        self.write_library("Installing game support data…".to_owned(), move || {
            let (is_error, message) = install_download(&mods_dir, new);
            let read = read();
            Box::new(move |app| {
                app.push_toast(is_error, message, None);
                app.show_changed_library(read);
            })
        });
    }
}

/// Puts the checked file in place and says how it went (`true` for a problem).
fn install_download(mods_dir: &Path, new: SupportDownload) -> (bool, String) {
    let limits = ArchiveLimits::default();
    let result = fablex_install::prepare_install(mods_dir, new.folder(), &limits)
        .and_then(|plan| commit_install(plan, CommitOptions::default()));
    if result.is_ok() && new.knows_game {
        return (false, format!("Game support data v{} installed. It supports your version of the game.", new.version));
    }
    describe_install(mods_dir, result)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use egui_kittest::kittest::Queryable;
    use tempfile::TempDir;

    use super::super::pointer_tests::{window_on, Window};
    use super::super::scan_tests::make_library;
    use super::*;
    use crate::game_support::installed_support;
    use crate::game_support::tests::{table, FakeTables};

    const SIZES: [[f32; 2]; 3] = [[1024.0, 680.0], [640.0, 400.0], [427.0, 267.0]];

    /// A game that was updated since the app last saw it, and what GitHub has.
    fn updated_game(size: [f32; 2], online: FakeTables) -> (Window, Arc<FakeTables>) {
        let game = TempDir::new().unwrap();
        make_library(game.path(), &["mod_a"]);
        let bin = game.path().join("FableExtMods/_bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("fablex-ids.bundled.json"), table(3, &[b"old"])).unwrap();
        fs::write(game.path().join("Fable.exe"), b"old").unwrap();
        let mut w = window_on(game, ViewDensity::Compact, size);
        w.h.state_mut().refresh_all();
        assert!(matches!(w.app().game_update_status, GameUpdateStatus::Unchanged { .. } | GameUpdateStatus::BaselineRecorded { .. }));
        fs::write(w._game.path().join("Fable.exe"), b"patched").unwrap();
        let online = Arc::new(online);
        w.h.state_mut().set_fableext_backend(online.clone());
        w.h.state_mut().refresh_all();
        w.h.run();
        assert!(matches!(w.app().game_update_status, GameUpdateStatus::GameUpdated { .. }));
        (w, online)
    }

    fn click(w: &mut Window, label: &str) {
        w.h.run_steps(4);
        let button = w.rect(label);
        let window = w.h.ctx.content_rect();
        assert!(window.contains_rect(button), "{label}: {button:?} in {window:?}");
        // Not `Window::click`: that waits until nothing moves, and looking shows a spinner.
        w.h.event(egui::Event::PointerMoved(button.center()));
        w.h.step();
        for pressed in [true, false] {
            w.h.event(egui::Event::PointerButton {
                pos: button.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            w.h.step();
        }
    }

    fn wait_for(w: &mut Window, text: &str) {
        for _ in 0..500 {
            w.h.step();
            if w.h.query_all_by_label_contains(text).next().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("'{text}' never appeared");
    }

    #[test]
    fn a_game_update_leads_to_new_support_data_in_every_window_size() {
        for size in SIZES {
            let (mut w, online) = updated_game(size, FakeTables::new(4, table(4, &[b"old", b"patched"])));
            w.h.state_mut().navigate_to_page(ActivePage::FixProblem);
            w.h.run();
            w.h.get_all_by_label("Get game support…").next().unwrap().scroll_to_me();
            w.h.run_steps(4);
            let button = w.h.get_all_by_label("Get game support…").next().unwrap().rect();
            w.click(button.center(), egui::PointerButton::Primary);
            assert!(w.app().game_support.open);
            assert!(online.calls.lock().unwrap().is_empty(), "opening the window stays offline");

            click(&mut w, "Look on GitHub");
            wait_for(&mut w, "Install game support data v4?");
            w.h.get_by_label("You have v3 now.");
            w.h.get_by_label("It supports your version of the game.");
            let target = w._game.path().join("FableExtMods/_bin/fablex-ids.json");
            assert!(!target.exists(), "nothing is installed before confirming");

            click(&mut w, "Install");
            wait_for(&mut w, "Game support data v4 installed.");
            assert!(target.is_file());
            assert!(!w.app().game_support.open);
            assert!(matches!(w.app().game_update_status, GameUpdateStatus::Unchanged { .. }), "the notice is gone");
            // It stays gone after a restart.
            w.h.state_mut().refresh_all();
            assert!(matches!(w.app().game_update_status, GameUpdateStatus::Unchanged { .. }));
        }
    }

    #[test]
    fn nothing_newer_says_so_and_offers_fableext_itself() {
        let (mut w, _) = updated_game(SIZES[1], FakeTables::new(3, table(3, &[b"old"])));
        w.h.state_mut().open_game_support();
        click(&mut w, "Look on GitHub");
        wait_for(&mut w, "You have the newest game support data (v3).");
        w.h.get_by_label_contains("not supported yet");
        let label = w.app().fableext_button_label();
        // The page behind has the same button; the window is drawn last.
        w.h.run();
        let button = w.h.get_all_by_label(label).last().unwrap().rect();
        w.click(button.center(), egui::PointerButton::Primary);
        assert!(w.app().fableext.open && !w.app().game_support.open);
    }

    #[test]
    fn a_damaged_download_changes_nothing_and_can_be_tried_again() {
        let mut online = FakeTables::new(4, table(4, &[b"patched"]));
        online.sums = format!("{}  fablex-ids.json\n", "0".repeat(64));
        let (mut w, _) = updated_game(SIZES[0], online);
        w.h.state_mut().open_game_support();
        click(&mut w, "Look on GitHub");
        wait_for(&mut w, "does not match the checksum published on GitHub");
        assert_eq!(installed_support(&w._game.path().join("FableExtMods"), None).unwrap().version, 3);
        w.h.get_by_label("Look on GitHub");
        click(&mut w, "Close");
        assert!(!w.app().game_support.open);
    }
}
