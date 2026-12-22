//! The central area: welcome screen or the active page, plus its banners.

use super::*;

impl ModsApp {
    /// Draws the active page and acts on banner buttons.
    pub(super) fn render_workspace(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts, wide_layout: bool) {
        let FrameFacts {
            game_running,
            has_ready_mods,
            has_exe,
            ..
        } = *frame;
        // 5. Central Workspace: Welcome Canvas OR Full-Page Active Workspace
        let mut bootstrap_clicked = false;
        let mut fableext_clicked = false;
        let mut restore_proxy_clicked = false;
        let mut remount_from_banner = false;
        let mut open_discovered: Option<PathBuf> = None;
        let mut try_sample_clicked = false;
        let mut choose_folder_clicked = false;
        let mut rescan_clicked = false;
        let mut ack_game_update = false;
        let mut pick_id_table_for_update = false;
        let mut launch_vanilla_from_shield = false;

        let is_welcome_canvas = self.game_dir.is_none() && self.active_page == ActivePage::Mods;
        let central_frame = if is_welcome_canvas {
            egui::Frame::new().fill(p.bg_deep).inner_margin(Margin::ZERO)
        } else {
            egui::Frame::new()
                .fill(p.bg_deep)
                .inner_margin(Margin::symmetric(14, 10))
        };

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                // Welcome / Auto-Discovery screen (or Doctor / Updates opened from Welcome)
                if self.game_dir.is_none() {
                    match self.active_page {
                        ActivePage::Doctor => self.render_doctor_page(ui, &p),
                        ActivePage::Updates => self.render_updates_page(ui, &p),
                        _ => self.render_welcome_screen(
                            ui,
                            &p,
                            &mut choose_folder_clicked,
                            &mut try_sample_clicked,
                            &mut rescan_clicked,
                            &mut open_discovered,
                        ),
                    }
                    return;
                }

                // Dispatch full-page non-Mods workspaces cleanly!
                match self.active_page {
                    ActivePage::Home => {
                        self.render_home_dashboard(ui, &p);
                        return;
                    }
                    ActivePage::Loadouts => {
                        self.render_loadouts_page(ui, &p);
                        return;
                    }
                    ActivePage::DataConflicts => {
                        self.render_data_explorer_page(ui, &p);
                        return;
                    }
                    ActivePage::Logs => {
                        self.render_logs_page(ui, &p);
                        return;
                    }
                    ActivePage::Bisector => {
                        self.render_bisector_page(ui, &p);
                        return;
                    }
                    ActivePage::Tools => {
                        self.render_tools_page(ui, &p);
                        return;
                    }
                    ActivePage::Doctor => {
                        self.render_doctor_page(ui, &p);
                        return;
                    }
                    ActivePage::Updates => {
                        self.render_updates_page(ui, &p);
                        return;
                    }
                    ActivePage::Preferences => {
                        self.render_preferences_page(ui, &p);
                        return;
                    }
                    ActivePage::Mods => {}
                }

                // ActivePage::Mods persistent state alerts (game running, clean vanilla, update shield, bisector)
                if game_running {
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "The game is running. You can still switch mods on or off (changes apply on the next start), but Install and Remove are disabled until the game closes.",
                                )
                                .strong()
                                .color(p.gold),
                            );
                        });
                    ui.add_space(6.0);
                }

                // Clean Vanilla Restore ("Nuclear Unmount") active banner
                if self.vanilla_unmounted {
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.65)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    p.gold,
                                    RichText::new(
                                        "Clean Vanilla Restore is active — version.dll and load order are safely unmounted (all mods & configs preserved).",
                                    )
                                    .strong(),
                                );
                                if ui
                                    .add_enabled(
                                        !game_running,
                                        egui::Button::new(
                                            RichText::new("Re-mount modded setup")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    remount_from_banner = true;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Game-Update Shield card (P2 #15)
                if let GameUpdateStatus::GameUpdated { ref exe_name, .. } = self.game_update_status
                {
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.6)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    p.gold,
                                    RichText::new(format!(
                                        "Fable updated ({exe_name} changed) — ID table may need refresh before launching Modded."
                                    ))
                                    .strong(),
                                );
                                if ui.button("Install ID table…").clicked() {
                                    pick_id_table_for_update = true;
                                }
                                if ui.button("Launch Vanilla safely").clicked() {
                                    launch_vanilla_from_shield = true;
                                }
                                if ui.button("Acknowledge new build").clicked() {
                                    ack_game_update = true;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Active Crash Bisector banner
                if self.bisect_session.is_some() {
                    egui::Frame::new()
                        .fill(p.accent_soft)
                        .stroke(Stroke::new(1.0, p.accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    p.accent_highlight,
                                    "Crash Bisector session is active — some mods are temporarily disabled for testing.",
                                );
                                if ui.button("Open Bisector").clicked() {
                                    self.active_page = ActivePage::Bisector;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Vanilla onboarding card when Fable.exe exists without FableExtMods/
                if self.install_status == InstallStatus::Vanilla {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.accent.linear_multiply(0.7)))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(20))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(560.0));
                            ui.label(
                                RichText::new("Vanilla Fable installation detected")
                                    .size(18.0)
                                    .strong()
                                    .color(p.accent_highlight),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                "Fable.exe was found in this folder, but FableExtMods/ has not been initialized yet.",
                            );
                            ui.label(
                                RichText::new(
                                    "Click below to create the required FableExtMods/ layout safely without modifying Fable.exe or your saves.",
                                )
                                .color(p.text_secondary),
                            );
                            ui.add_space(12.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Set up FableExtMods")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    bootstrap_clicked = true;
                                }
                                if ui.button(self.fableext_button_label()).clicked() {
                                    fableext_clicked = true;
                                }
                                if ui.button("Choose another folder…").clicked() {
                                    choose_folder_clicked = true;
                                }
                            });
                        });
                    return;
                }

                // Non-blocking repair / bypass notice on real Fable installs
                if !self.in_sample_mode && has_exe && !self.vanilla_unmounted {
                    if let Some(ref game_dir) = self.game_dir {
                        let bypassed = launcher::is_vanilla_bypassed(game_dir);
                        if bypassed {
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(
                                            p.gold,
                                            "Vanilla bypass is active (version.dll is parked as version.dll.fmm-disabled).",
                                        );
                                        if ui.button("Restore version.dll").clicked() {
                                            restore_proxy_clicked = true;
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        } else if let InstallStatus::Incomplete { ref missing } =
                            self.install_status
                        {
                            let missing_dirs =
                                missing.iter().any(|m| m.starts_with("FableExtMods"));
                            let missing_proxy = missing.iter().any(|m| m == "version.dll");
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(
                                            p.gold,
                                            format!(
                                                "Setup incomplete — missing: {}",
                                                missing.join(", ")
                                            ),
                                        );
                                        if missing_dirs
                                            && ui.button("Repair FableExtMods layout").clicked()
                                        {
                                            bootstrap_clicked = true;
                                        }
                                        if missing_proxy
                                            && ui.button(self.fableext_button_label()).clicked()
                                        {
                                            fableext_clicked = true;
                                        }
                                    });
                                    if missing_proxy {
                                        ui.label(
                                            RichText::new(
                                                "The game needs FableExt to load mods. This app can install it for you.",
                                            )
                                            .size(12.0)
                                            .color(p.text_secondary),
                                        );
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    }
                }

                if !has_ready_mods {
                    ui.heading("Game folder not found");
                    ui.label(
                        "Choose a Fable installation folder containing Fable.exe or FableExtMods/, or pass --game-dir <path>.",
                    );
                    if ui.button("Choose game folder…").clicked() {
                        choose_folder_clicked = true;
                    }
                    return;
                }

                if let Some(ref rep) = self.report {
                    if let Some(ref warn) = rep.state_warning {
                        ui.colored_label(p.gold, format!("Warning: {warn}"));
                        ui.add_space(4.0);
                    }
                }

                self.render_mod_list_pane(ui, &p, wide_layout, game_running);
            });

        if bootstrap_clicked {
            self.run_bootstrap();
        }
        if fableext_clicked {
            self.open_fableext_setup();
        }
        if remount_from_banner {
            self.execute_remount_modded();
        }
        if restore_proxy_clicked {
            if let Some(ref dir) = self.game_dir.clone() {
                match launcher::prepare_launch_mode(dir, LaunchMode::Modded) {
                    Ok(_) => {
                        self.push_toast(
                            false,
                            "Restored version.dll from Vanilla bypass mode.".to_owned(),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not restore version.dll: {err}"), None);
                    }
                }
            }
        }
        if ack_game_update {
            if let (Some(ref game_dir), Some(ref mods_dir)) = (&self.game_dir, &self.mods_dir) {
                match update_shield::acknowledge_game_update(game_dir, mods_dir) {
                    Ok(record) => {
                        self.game_update_status = record.map_or_else(
                            GameUpdateStatus::default,
                            |r| GameUpdateStatus::Unchanged { sha256: r.sha256 },
                        );
                        self.push_toast(
                            false,
                            "Updated Game-Update Shield baseline to the current executable."
                                .to_owned(),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not save baseline hash: {err}"), None);
                    }
                }
            }
        }
        if pick_id_table_for_update {
            if let Some(path) = self.platform.pick_mod_archive() {
                self.queue_install_path(path);
            }
        }
        if launch_vanilla_from_shield {
            self.trigger_launch(LaunchMode::Vanilla);
        }
        if choose_folder_clicked {
            self.pick_and_open_game_folder();
        }
        if rescan_clicked {
            self.discovered_installs = self.platform.discover_installs();
        }
        if let Some(dir) = open_discovered {
            self.open_game_dir(dir, false);
        }
        if try_sample_clicked {
            let result = self.sample_library_opener.as_mut().map(|opener| opener());
            if let Some(res) = result {
                match res {
                    Ok(sample_dir) => self.open_game_dir(sample_dir, true),
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
    }
}
