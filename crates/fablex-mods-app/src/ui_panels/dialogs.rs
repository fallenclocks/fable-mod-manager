//! Launch options and safety confirmation dialogs.

use super::*;

impl ModsApp {
    pub(crate) fn render_launch_options_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.launch_options_open {
            return;
        }
        let game_dir = self.game_dir.clone();
        let bypassed = game_dir
            .as_deref()
            .is_some_and(launcher::is_vanilla_bypassed);
        let mut close = false;
        let mut restore_proxy = false;

        egui::Window::new("Launch Options")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([440.0, 220.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.checkbox(
                    &mut self.launch_use_steam,
                    "Launch through Steam (steam://rungameid/2769570)",
                );
                ui.weak("Uncheck to launch Fable.exe directly with custom arguments.");
                ui.add_space(6.0);

                ui.add_enabled_ui(!self.launch_use_steam, |ui| {
                    let lbl = ui.label("Extra launch arguments");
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
                        "Proxy status: version.dll is currently parked in Vanilla bypass mode (version.dll.fmm-disabled).",
                    );
                    if ui.button("Restore version.dll").clicked() {
                        restore_proxy = true;
                    }
                } else {
                    ui.label("Proxy status: normal (Modded ready if version.dll is installed).");
                }

                ui.add_space(8.0);
                if ui.button("Close launch options").clicked() {
                    close = true;
                }
            });

        if restore_proxy {
            if let Some(ref dir) = game_dir {
                match launcher::prepare_launch_mode(dir, LaunchMode::Modded) {
                    Ok(true) => {
                        self.push_toast(
                            false,
                            "Restored version.dll from Vanilla bypass mode.".to_owned(),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Ok(false) => {}
                    Err(err) => {
                        self.push_toast(true, format!("Could not restore version.dll: {err}"), None);
                    }
                }
            }
        }

        if close {
            self.launch_options_open = false;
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

        egui::Window::new("Clean Vanilla Restore?")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([450.0, 210.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("This will safely unmount your modded setup to pure vanilla:")
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "• Parks version.dll → version.dll.fmm-disabled\n• Snapshots switches and load order for one-click re-mount\n• Clears active load order, bisect session, and stale _incoming/ staging\n• Keeps every installed mod folder and _config/*.toml untouched",
                    )
                    .color(p.text_secondary),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirm Clean Vanilla Restore")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(168, 52, 56)),
                        )
                        .clicked()
                    {
                        do_confirm = true;
                    }
                    if ui.button("Cancel vanilla restore").clicked() {
                        do_cancel = true;
                    }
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

        egui::Window::new("Active Dependents Warning")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([450.0, 190.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "'{name}' ({mod_id}) is required by {} active mod(s):",
                        dependents.len()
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
                        "Disabling this mod alone will stop dependent mods from loading cleanly on the next launch.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Disable with dependents")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(168, 52, 56)),
                        )
                        .clicked()
                    {
                        disable_all = true;
                    }
                    if ui.button(format!("Disable only {mod_id}")).clicked() {
                        disable_only = true;
                    }
                    if ui.button("Cancel disable").clicked() {
                        cancel = true;
                    }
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
