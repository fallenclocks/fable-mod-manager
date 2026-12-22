//! The top bar: launch buttons, readiness and loadout menus.

use super::*;

impl ModsApp {
    /// Draws the top bar and acts on its buttons.
    pub(super) fn render_header(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts) {
        let FrameFacts {
            game_running,
            has_ready_mods,
            can_launch_vanilla,
            can_launch_modded,
            viewport_w,
            ref readiness_checks,
            ..
        } = *frame;
        let mut exit_sample = false;
        let mut launch_request: Option<LaunchMode> = None;
        let mut quick_preview_loadout: Option<Loadout> = None;
        let mut toggle_theme_clicked = false;
        let mut readiness_fix: Option<&'static str> = None;

        // 1. Sleek single-row App Header Bar
        let header_frame = egui::Frame::new()
            .fill(p.bg_panel)
            .inner_margin(Margin::symmetric(14, 9))
            .stroke(Stroke::new(1.0, p.border_subtle));
        egui::Panel::top("toolbar")
            .frame(header_frame)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Official Fable Mod Manager FM brand emblem + title
                    let (logo_rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                    theme::draw_brand_logo(ui, logo_rect);
                    ui.label(
                        RichText::new("Fable Mod Manager")
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );

                    if let Some(ref rel) = self.updater.available_release.clone() {
                        ui.add_space(6.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("Update v{}", rel.version))
                                        .size(11.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(p.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(11)),
                            )
                            .on_hover_text(format!(
                                "Fable Mod Manager v{} is available — click to review & install",
                                rel.version
                            ))
                            .clicked()
                        {
                            self.navigate_to_page(ActivePage::Updates);
                        }
                    }

                    if self.in_sample_mode {
                        ui.add_space(6.0);
                        theme::badge_pill(ui, "Sample library", p.gold, p.gold_soft);
                        if ui.button("Exit sample").clicked() {
                            exit_sample = true;
                        }
                    } else if self.game_dir.is_some() {
                        ui.add_space(8.0);
                        let play_modded = theme::primary_button(
                            ui,
                            &p,
                            Some(Icon::Play),
                            "Play Modded",
                            can_launch_modded,
                            if game_running {
                                "Fable is already running."
                            } else if !has_ready_mods {
                                "Set up FableExtMods before launching Modded."
                            } else {
                                "Fable.exe not found (or enable Steam launch in Launch options)."
                            },
                        );
                        if play_modded.clicked() {
                            launch_request = Some(LaunchMode::Modded);
                        }

                        let play_vanilla = ui
                            .add_enabled(can_launch_vanilla, egui::Button::new("Play Vanilla"))
                            .on_disabled_hover_text(if game_running {
                                "Fable is already running."
                            } else {
                                "Fable.exe not found (or enable Steam launch in Launch options)."
                            });
                        if play_vanilla.clicked() {
                            launch_request = Some(LaunchMode::Vanilla);
                        }

                        if theme::icon_button(
                            ui,
                            &p,
                            Icon::Gear,
                            28.0,
                            "Launch options",
                            "Launch options (Steam / direct exe / proxy status)",
                            self.launch_options_open,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.launch_options_open = true;
                        }

                        // Pre-Flight Launch Readiness Popover (BG3MM / DMM style)
                        if has_ready_mods && viewport_w >= 840.0 {
                            let issues = readiness_checks
                                .iter()
                                .filter(|c| c.state != CheckState::Pass)
                                .count();
                            let has_fail = readiness_checks
                                .iter()
                                .any(|c| c.state == CheckState::Fail);
                            let btn_text = if issues == 0 {
                                format!(
                                    "Readiness {}/{}",
                                    readiness_checks.len(),
                                    readiness_checks.len()
                                )
                            } else {
                                format!("Readiness ({issues})")
                            };
                            let col = if has_fail {
                                p.coral
                            } else if issues > 0 {
                                p.gold
                            } else {
                                p.accent_highlight
                            };
                            ui.menu_button(RichText::new(btn_text).size(12.0).strong().color(col), |ui| {
                                ui.set_min_width(310.0);
                                ui.label(
                                    RichText::new("Pre-Flight Launch Readiness")
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.separator();
                                for chk in readiness_checks {
                                    let (glyph, c) = match chk.state {
                                        CheckState::Pass => ("✓", p.accent_highlight),
                                        CheckState::Warn => ("!", p.gold),
                                        CheckState::Fail => ("×", p.coral),
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(c, RichText::new(glyph).strong());
                                        ui.label(RichText::new(&chk.title).strong());
                                        ui.label(
                                            RichText::new(&chk.detail)
                                                .size(11.5)
                                                .color(p.text_secondary),
                                        );
                                        if chk.state != CheckState::Pass {
                                            let fix_lbl = match chk.id {
                                                "proxy" if self.vanilla_unmounted => Some("Re-mount"),
                                                "proxy"
                                                    if self.game_dir.as_deref().is_some_and(
                                                        launcher::is_vanilla_bypassed,
                                                    ) =>
                                                {
                                                    Some("Restore DLL")
                                                }
                                                "deps" => Some("Enable deps"),
                                                "order" => Some("Auto-sort"),
                                                "conflicts" => Some("Open explorer"),
                                                "logs" => Some("Inspect logs"),
                                                _ => None,
                                            };
                                            if let Some(lbl) = fix_lbl {
                                                if ui.small_button(lbl).clicked() {
                                                    readiness_fix = Some(chk.id);
                                                    ui.close();
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                        }
                    }

                    // Right-aligned primary actions + Quick Loadout Switcher + Command Palette
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if self.game_dir.is_some() {
                            let folder_btn = ui
                                .add_enabled(
                                    has_ready_mods && !game_running,
                                    egui::Button::new("Install folder…"),
                                )
                                .on_disabled_hover_text(if game_running {
                                    "Close the game before installing mods."
                                } else if self.install_status == InstallStatus::Vanilla {
                                    "Click \"Set up FableExtMods\" first."
                                } else {
                                    "Game folder not detected."
                                });
                            if folder_btn.clicked() {
                                if let Some(path) = self.platform.pick_mod_folder() {
                                    self.queue_install_path(path);
                                }
                            }

                            let install_btn = ui
                                .add_enabled(
                                    has_ready_mods && !game_running,
                                    egui::Button::new(
                                        RichText::new("Install mod…")
                                            .strong()
                                            .color(if has_ready_mods && !game_running {
                                                p.accent_highlight
                                            } else {
                                                p.text_muted
                                            }),
                                    )
                                    .fill(if has_ready_mods && !game_running {
                                        p.accent_soft
                                    } else {
                                        p.bg_card
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .on_disabled_hover_text(if game_running {
                                    "Close the game before installing mods."
                                } else if self.install_status == InstallStatus::Vanilla {
                                    "Click \"Set up FableExtMods\" first."
                                } else {
                                    "Game folder not detected."
                                });
                            if install_btn.clicked() {
                                if let Some(path) = self.platform.pick_mod_archive() {
                                    self.queue_install_path(path);
                                }
                            }

                            // Quick Loadout Switcher dropdown when loadouts exist
                            if has_ready_mods && !self.loadouts.is_empty() && viewport_w >= 920.0 {
                                ui.menu_button("Quick loadout ▾", |ui| {
                                    ui.label(
                                        RichText::new("Preview & switch loadout")
                                            .size(11.5)
                                            .color(p.text_muted),
                                    );
                                    ui.separator();
                                    for lo in &self.loadouts {
                                        if ui.button(&lo.name).clicked() {
                                            quick_preview_loadout = Some(lo.clone());
                                            ui.close();
                                        }
                                    }
                                });
                            }

                            if viewport_w >= 700.0
                                && theme::icon_button(
                                    ui,
                                    &p,
                                    Icon::Search,
                                    28.0,
                                    "Command palette",
                                    "Quick jump to any mod, page, or action (Ctrl+K)",
                                    self.command_palette_open,
                                    false,
                                    true,
                                )
                                .clicked()
                            {
                                self.command_palette_open = true;
                                self.command_palette_query.clear();
                                self.command_palette_selected = 0;
                                self.command_palette_focus_pending = true;
                            }
                        } else {
                            // Welcome header: Updates, Run doctor, and Theme toggle
                            let (theme_icon, theme_label) = match self.theme_mode {
                                ThemeMode::Dark => (Icon::Sun, "Light mode"),
                                ThemeMode::Light => (Icon::Moon, "Dark mode"),
                            };
                            if theme::icon_button(
                                ui,
                                &p,
                                theme_icon,
                                28.0,
                                theme_label,
                                "Switch between Albion Dark and Albion Light themes",
                                false,
                                false,
                                true,
                            )
                            .clicked()
                            {
                                toggle_theme_clicked = true;
                            }
                            if ui.button("Updates").clicked() {
                                self.navigate_to_page(ActivePage::Updates);
                            }
                            if ui.button("Run doctor").clicked() {
                                self.navigate_to_page(ActivePage::Doctor);
                            }
                        }
                    });
                });
            });

        if toggle_theme_clicked {
            self.toggle_theme();
        }

        if let Some(fix_id) = readiness_fix {
            match fix_id {
                "proxy" if self.vanilla_unmounted => self.execute_remount_modded(),
                "proxy" => {
                    if let Some(ref dir) = self.game_dir.clone() {
                        if launcher::prepare_launch_mode(dir, LaunchMode::Modded).is_ok() {
                            self.push_toast(
                                false,
                                "Restored version.dll from Vanilla bypass mode.".to_owned(),
                                None,
                            );
                            self.refresh_switches();
                        }
                    }
                }
                "deps" => self.fix_all_disabled_deps(),
                "order" => self.auto_sort_load_order(),
                "conflicts" => self.navigate_to_page(ActivePage::DataConflicts),
                "logs" => self.navigate_to_page(ActivePage::Logs),
                _ => {}
            }
        }

        if let Some(lo) = quick_preview_loadout {
            if let Some(ref mods_dir) = self.mods_dir {
                let installed_ids: Vec<String> = self
                    .report
                    .as_ref()
                    .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                    .unwrap_or_default();
                self.loadout_preview = Some(preview_loadout(mods_dir, &lo, &installed_ids));
                self.active_page = ActivePage::Loadouts;
            }
        }

        if exit_sample {
            self.library_edited();
            self.game_dir = None;
            self.mods_dir = None;
            self.in_sample_mode = false;
            self.active_page = ActivePage::Mods;
            self.report = None;
            self.loadouts.clear();
            self.loadout_preview = None;
            self.last_loadout_undo = None;
            self.log_entries.clear();
            self.bisect_session = None;
            self.vanilla_unmounted = false;
            self.toasts.clear();
            self.undo_stack.clear();
            self.selected_mod_id = None;
            self.selected_mod_config = None;
            self.conflict_report = ConflictReport::default();
            self.mod_disabled_deps.clear();
            self.mod_formats.clear();
            self.dependency_graph = DependencyGraph::default();
            self.out_of_order_mods.clear();
            self.storage_summary = StorageSummary::default();
            self.install_status = InstallStatus::NotFable;
            self.id_table_status = "Not selected".to_owned();
            self.discovered_installs = self.platform.discover_installs();
        }

        if let Some(mode) = launch_request {
            self.trigger_launch(mode);
        }
    }
}
