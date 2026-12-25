//! Launch options and safety confirmation dialogs.

use crate::wording::count;
use super::*;
use crate::app::ROOM_FOR_ALL_BUTTONS;

impl ModsApp {
    pub(crate) fn render_launch_options_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.launch_options_open {
            return;
        }
        let game_dir = self.game_dir.clone();
        let bypassed = self.game_files.bypassed;
        let mut close = false;
        let mut restore_proxy = false;
        let mut play_vanilla = false;
        let can_play = !self.in_sample_mode
            && !self.is_game_running()
            && game_dir.is_some()
            && (self.launch_use_steam || self.game_files.has_exe);

        egui::Window::new("Launch options")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([440.0, 220.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    theme::checkbox(
                        ui,
                        p,
                        &mut self.launch_use_steam,
                        "Start through Steam",
                    );
                    ui.weak("Turn this off to start Fable.exe directly, with your own launch arguments.");
                    ui.add_space(6.0);

                    ui.add_enabled_ui(!self.launch_use_steam, |ui| {
                        let lbl = ui.label("Launch arguments");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.launch_extra_args)
                                .desired_width(320.0)
                                .hint_text("e.g. -windowed"),
                        )
                        .labelled_by(lbl.id);
                    });

                    ui.separator();
                    if bypassed {
                        ui.colored_label(
                            p.gold,
                            "Mods are off because the game was last started without them.",
                        );
                        if ui.button("Turn mods back on").clicked() {
                            restore_proxy = true;
                        }
                    } else {
                        ui.label("Mods are on for the next start.");
                    }

                });
                theme::dialog_footer(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Done").clicked() {
                            close = true;
                        }
                        // Here when the top bar has no room for it.
                        if ctx.content_rect().width() < ROOM_FOR_ALL_BUTTONS
                            && ui
                                .add_enabled(can_play, egui::Button::new("Play without mods"))
                                .clicked()
                        {
                            play_vanilla = true;
                        }
                    });
                });
            });

        if restore_proxy {
            if let Some(ref dir) = game_dir {
                match launcher::prepare_launch_mode(dir, LaunchMode::Modded) {
                    Ok(true) => {
                        self.push_toast(
                            false,
                            "Mods are back on.".to_owned(),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Ok(false) => {}
                    Err(err) => {
                        self.push_toast(true, format!("Could not turn mods back on: {err}"), None);
                    }
                }
            }
        }

        if close || play_vanilla {
            self.launch_options_open = false;
        }
        if play_vanilla {
            self.trigger_launch(LaunchMode::Vanilla);
        }
    }

    pub(crate) fn render_vanilla_restore_confirm_modal(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
    ) {
        if !self.confirm_vanilla_restore_open {
            return;
        }
        let mut do_confirm = false;
        let mut do_cancel = false;

        egui::Window::new("Turn all mods off?")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([450.0, 210.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    ui.label(
                        RichText::new("You can then play the original game or let a game update install.")
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Your mods, their settings, your switches and load order are kept. You can turn everything back on with one button.",
                        )
                        .color(p.text_secondary),
                    );
                });
                theme::dialog_footer(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Turn all mods off")
                                        .strong()
                                        .color(theme::ON_DANGER),
                                )
                                .fill(theme::DANGER),
                            )
                            .clicked()
                        {
                            do_confirm = true;
                        }
                        if ui.button("Cancel").clicked() {
                            do_cancel = true;
                        }
                    });
                });
            });

        if do_cancel {
            self.confirm_vanilla_restore_open = false;
        } else if do_confirm {
            self.confirm_vanilla_restore_open = false;
            self.execute_clean_vanilla_restore();
        }
    }

    pub(crate) fn render_disable_guard_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((mod_id, name, dependents)) = self.pending_disable_guard.clone() else {
            return;
        };
        let mut disable_all = false;
        let mut disable_only = false;
        let mut cancel = false;

        egui::Window::new("Other mods need this one")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([450.0, 190.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{name} is needed by {}:",
                            count(dependents.len(), "mod that is on", "mods that are on")
                        ))
                        .strong()
                        .color(p.gold),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(dependents.join(", "))
                            .monospace()
                            .color(p.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "If you switch off only this mod, the mods that need it will not load.",
                        )
                        .size(12.0)
                        .color(p.text_secondary),
                    );
                });
                theme::dialog_footer(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Switch off all of them")
                                        .strong()
                                        .color(theme::ON_DANGER),
                                )
                                .fill(theme::DANGER),
                            )
                            .clicked()
                        {
                            disable_all = true;
                        }
                        if ui.button(format!("Switch off only {mod_id}")).clicked() {
                            disable_only = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            });

        if cancel {
            self.pending_disable_guard = None;
        } else if disable_all {
            self.pending_disable_guard = None;
            let mut ids = vec![mod_id];
            ids.extend(dependents);
            self.apply_bulk_mod_switch(&ids, false, "disable mod & dependents");
        } else if disable_only {
            self.pending_disable_guard = None;
            self.commit_single_mod_toggle(mod_id, false);
        }
    }
}
