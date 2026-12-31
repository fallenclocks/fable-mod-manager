//! The setup checklist: find the game, install FableExt, add a mod, play.

use crate::theme::Weight as _;
use super::*;
use crate::fableext_setup::InstalledState;

/// One line of the setup checklist.
pub(super) struct SetupStep {
    pub(super) title: &'static str,
    pub(super) detail: &'static str,
    pub(super) done: bool,
}

/// Says that a search for the game is under way.
pub(super) fn looking_for_game(ui: &mut Ui, p: &Palette) {
    theme::working(ui, p, "Looking for Fable…");
}

impl ModsApp {
    /// The four setup steps in order, with what is already done.
    pub(super) fn setup_steps(&self) -> [SetupStep; 4] {
        let has_mods = self.report.as_ref().is_some_and(|r| !r.mods.is_empty());
        [
            SetupStep {
                title: "Find your game",
                detail: "Choose the folder that contains Fable.exe.",
                done: self.game_files.can_install,
            },
            SetupStep {
                title: "Install FableExt",
                detail: "Mods need it to run. Your game files and saves are not changed.",
                done: self.fableext_installed(),
            },
            SetupStep {
                title: "Add a mod",
                detail: "Pick a .zip, .7z or .rar file, or a folder. You can check it before it is installed.",
                done: has_mods,
            },
            SetupStep {
                title: "Play",
                detail: "Start the game with your mods on.",
                done: self.has_played_with_mods(),
            },
        ]
    }

    /// Whether every setup step is done, so the checklist can stay hidden.
    pub(crate) fn setup_complete(&self) -> bool {
        self.in_sample_mode || self.setup_steps().iter().all(|s| s.done)
    }

    /// FableExt itself is there and complete, even while it is switched off.
    fn fableext_installed(&self) -> bool {
        self.fableext_status().state == InstalledState::Installed
    }

    /// Whether mods cannot load here. `false` when there is no `Fable.exe` to look next to.
    pub(super) fn fableext_missing(&self) -> bool {
        self.game_files.can_install && !self.fableext_installed()
    }

    /// A launch from this app is in the change history. A game log means FableExt ran.
    fn has_played_with_mods(&self) -> bool {
        !self.log_entries.is_empty()
            || self
                .history_entries
                .iter()
                .any(|e| {
                    e.kind == HistoryKind::Launch
                        && (e.summary == LAUNCHED_WITH_MODS
                            || e.summary.starts_with("Launched Fable (Modded)"))
                })
    }

    /// Draws the checklist with one action on the next step.
    pub(crate) fn render_setup_checklist(&mut self, ui: &mut Ui, p: &Palette) {
        let steps = self.setup_steps();
        let done = steps.iter().filter(|s| s.done).count();
        let next = steps.iter().position(|s| !s.done);
        // The welcome card is a card already.
        let frame = if self.game_dir.is_none() {
            egui::Frame::new()
        } else {
            theme::card_frame(p, false, 10).inner_margin(Margin::symmetric(16, 12))
        };
        frame
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!("Set up mods ({done} of {} done)", steps.len()))
                        .size(15.0)
                        .semibold()
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                for (idx, step) in steps.iter().enumerate() {
                    let is_next = next == Some(idx);
                    ui.horizontal(|ui| {
                        ui.set_min_height(26.0);
                        let (word, color) = if step.done {
                            ("Done", p.accent_highlight)
                        } else if is_next {
                            ("Next", p.gold)
                        } else {
                            ("Later", p.text_muted)
                        };
                        let (mark, state) =
                            ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        state.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Label, true, word)
                        });
                        let state = state.on_hover_text(word);
                        let painter = ui.painter();
                        if step.done {
                            painter.circle_filled(mark.center(), 10.0, p.accent_soft);
                            theme::draw_icon(painter, mark.shrink(5.0), Icon::Check, color);
                        } else {
                            painter.circle_stroke(state.rect.center(), 9.5, Stroke::new(1.3, color));
                            painter.text(
                                mark.center(),
                                egui::Align2::CENTER_CENTER,
                                idx + 1,
                                egui::FontId::new(12.0, theme::semibold_family()),
                                color,
                            );
                        }
                        let title = RichText::new(step.title).size(14.0);
                        ui.label(if is_next {
                            title.semibold().color(p.text_primary)
                        } else {
                            title.color(p.text_secondary)
                        });
                    });
                    if is_next {
                        ui.horizontal(|ui| {
                            ui.add_space(30.0);
                            ui.vertical(|ui| {
                                // Without a copy to choose, the way forward is said with the buttons.
                                if idx != 0 || !self.show_not_found_help() {
                                    ui.label(RichText::new(step.detail).color(p.text_secondary));
                                }
                                self.render_step_action(ui, p, idx);
                                ui.add_space(4.0);
                            });
                        });
                    }
                }
            });
    }

    /// Whether a search has ended without a copy of the game to offer.
    pub(super) fn show_not_found_help(&self) -> bool {
        self.game_not_found && !self.is_searching_for_game()
    }

    fn render_step_action(&mut self, ui: &mut Ui, p: &Palette, step: usize) {
        match step {
            0 => self.render_find_game_actions(ui, p),
            1 => {
                if self.fableext_status().other_mod_loader {
                    ui.label(
                        RichText::new(
                            "Another mod's version.dll is in the game folder. You choose what happens to it.",
                        )
                        .color(p.gold),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    if theme::primary_button(
                        ui,
                        p,
                        None,
                        self.fableext_button_label(),
                        !self.is_game_running(),
                        "Close the game first.",
                    )
                    .clicked()
                    {
                        self.open_fableext_setup();
                    }
                    let choose = egui::Button::new("Choose another folder…");
                    if ui.add_enabled(!self.is_opening_folder(), choose).clicked() {
                        self.pick_and_open_game_folder();
                    }
                });
            }
            2 => self.add_mod_menu(ui, p, "Add your first mod", true),
            // Playing with mods needs FableExt switched on.
            _ if self.vanilla_unmounted || self.fableext_status().bypassed => {
                ui.label(RichText::new("Mods are off right now.").color(p.gold));
                if theme::primary_button(
                    ui,
                    p,
                    None,
                    "Turn mods back on",
                    !self.is_game_running(),
                    "Close the game first.",
                )
                .clicked()
                {
                    self.turn_mods_back_on();
                }
            }
            _ => {
                let has_exe = self.launch_use_steam || self.game_files.has_exe;
                if theme::primary_button(
                    ui,
                    p,
                    Some(Icon::Play),
                    "Play now",
                    has_exe && !self.is_game_running(),
                    "Fable.exe was not found, or the game is already running.",
                )
                .clicked()
                {
                    self.trigger_launch(LaunchMode::Modded);
                }
            }
        }
    }

    fn render_find_game_actions(&mut self, ui: &mut Ui, p: &Palette) {
        let mut open = None;
        let opening = self.is_opening_folder();
        for item in &self.discovered_installs {
            ui.horizontal_wrapped(|ui| {
                let use_copy = egui::Button::new(format!("Use the {} copy", item.store.label()));
                if ui
                    .add_enabled(!opening, use_copy)
                    .on_hover_text(item.path.display().to_string())
                    .clicked()
                {
                    open = Some(item.path.clone());
                }
                ui.label(
                    RichText::new(match item.state {
                        discovery::InstallState::Modded => {
                            format!("{} (FableExt found)", compact_path_label(&item.path))
                        }
                        discovery::InstallState::Vanilla => compact_path_label(&item.path),
                    })
                        .size(12.0)
                        .color(p.text_secondary),
                );
            });
        }
        let searching = self.is_searching_for_game();
        if searching {
            looking_for_game(ui, p);
        } else if self.game_not_found {
            ui.label(RichText::new("Fable was not found on this PC.").color(p.text_primary));
            if self.sample_library_opener.is_some() {
                ui.label(
                    RichText::new(
                        "That's fine if you don't have the game yet. You can try everything in the practice library.",
                    )
                    .color(p.text_secondary),
                );
                ui.add_space(4.0);
                if theme::primary_button(ui, p, None, "Open practice library", !opening, "").clicked() {
                    self.open_practice_library();
                }
                ui.add_space(8.0);
            }
            ui.label(
                RichText::new(
                    "If it is installed, choose the folder with Fable.exe in it. Steam opens that folder for you: right-click the game, then Manage, then Browse local files. In the Xbox app, open the game's Manage window, then Files, then Browse.",
                )
                .color(p.text_secondary),
            );
            ui.add_space(4.0);
        }
        let help = self.show_not_found_help() && self.sample_library_opener.is_some();
        ui.horizontal_wrapped(|ui| {
            let text = "Choose game folder…";
            // One main action at a time.
            let choose = if help {
                ui.add_enabled(!opening, egui::Button::new(text))
                    .on_disabled_hover_text("Already opening a folder.")
            } else {
                theme::primary_button(ui, p, None, text, !opening, "Already opening a folder.")
            };
            if choose.clicked() {
                self.pick_and_open_game_folder();
            }
            if ui
                .add_enabled(!searching, egui::Button::new("Scan again"))
                .on_hover_text("Look for the game in Steam, Xbox and other stores")
                .on_disabled_hover_text("Already looking for the game.")
                .clicked()
            {
                self.scan_for_game();
            }
        });
        if let Some(dir) = open {
            self.open_found_copy(dir);
        }
    }
}
