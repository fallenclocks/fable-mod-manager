//! The collapsible navigation sidebar.

use super::*;

impl ModsApp {
    /// Draws the sidebar and acts on its buttons.
    pub(super) fn render_sidebar(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts) {
        let ctx = ui.ctx().clone();
        let FrameFacts {
            has_ready_mods,
            viewport_w,
            ..
        } = *frame;
        // 3. Collapsible Labeled Sidebar
        if self.game_dir.is_some() {
            let expanded = self
                .sidebar_collapsed_override
                .map_or(viewport_w >= 920.0, |collapsed| !collapsed);
            let compact_h = ctx.content_rect().height() < 460.0;
            let rail_w = if expanded { 158.0 } else { 48.0 };
            let total_mods = self.report.as_ref().map_or(0, |r| r.mods.len());
            let enabled_mods = self
                .report
                .as_ref()
                .map_or(0, |r| r.mods.iter().filter(|m| !m.player_off).count());
            let mods_badge = (total_mods > 0).then(|| format!("{enabled_mods}/{total_mods}"));
            let loadouts_badge =
                (!self.loadouts.is_empty()).then(|| self.loadouts.len().to_string());
            let conflicts_badge = (!self.conflict_report.all_conflicts.is_empty())
                .then(|| self.conflict_report.all_conflicts.len().to_string());

            let mut nav_target: Option<ActivePage> = None;
            let mut sidebar_theme_toggle = false;
            let mut open_mods_folder = false;
            let mut change_folder = false;
            let mut do_refresh = false;
            let mut toggle_collapse = false;

            let rail_frame = egui::Frame::new()
                .fill(p.bg_panel)
                .inner_margin(Margin::symmetric(8, if compact_h { 5 } else { 8 }))
                .stroke(Stroke::new(1.0, p.border_subtle));
            egui::Panel::left("nav_rail")
                .exact_size(rail_w)
                .frame(rail_frame)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = if compact_h { 1.5 } else { 3.5 };

                    // Sidebar header + collapse toggle
                    if expanded {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("WORKSPACE")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if theme::icon_button(
                                    ui,
                                    &p,
                                    Icon::SidebarToggle,
                                    22.0,
                                    "Toggle sidebar",
                                    "Collapse sidebar",
                                    false,
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    toggle_collapse = true;
                                }
                            });
                        });
                    } else {
                        ui.vertical_centered(|ui| {
                            if theme::icon_button(
                                ui,
                                &p,
                                Icon::SidebarToggle,
                                if compact_h { 20.0 } else { 28.0 },
                                "Toggle sidebar",
                                "Expand sidebar",
                                false,
                                false,
                                true,
                            )
                            .clicked()
                            {
                                toggle_collapse = true;
                            }
                        });
                    }
                    if !compact_h {
                        ui.add_space(2.0);
                    }

                    let nav_body = |ui: &mut Ui| {
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Home,
                            "Home",
                            "Albion dashboard, storage breakdown & quick actions",
                            expanded,
                            self.active_page == ActivePage::Home,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Home);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Mods,
                            "Mods",
                            "Installed mods, load order & inspector",
                            expanded,
                            self.active_page == ActivePage::Mods,
                            mods_badge.as_deref(),
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Mods);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Loadouts,
                            "Loadouts",
                            "Loadouts, Markdown export & FMM1 share codes",
                            expanded,
                            self.active_page == ActivePage::Loadouts,
                            loadouts_badge.as_deref(),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Loadouts);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::DataTree,
                            "Data & Conflicts",
                            "Global Conflict Matrix & Virtual Data Tree (MO2 Data view)",
                            expanded,
                            self.active_page == ActivePage::DataConflicts,
                            conflicts_badge.as_deref(),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::DataConflicts);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Logs,
                            "Logs",
                            "Runtime log viewer & Crash Triage",
                            expanded,
                            self.active_page == ActivePage::Logs,
                            None,
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Logs);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Bisector,
                            "Bisector",
                            "Guided Crash Bisector (find crashing mod)",
                            expanded,
                            self.active_page == ActivePage::Bisector
                                || self.bisect_session.is_some(),
                            self.bisect_session.is_some().then_some("Live"),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Bisector);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Tools,
                            "Tools",
                            "Save Guard, Clean Vanilla, MO2/Vortex Import, F10 Bridge, Support Bundle",
                            expanded,
                            self.active_page == ActivePage::Tools,
                            self.vanilla_unmounted.then_some("Vanilla"),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Tools);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Doctor,
                            "Run doctor",
                            "Run FableExt Doctor diagnostics",
                            expanded,
                            self.active_page == ActivePage::Doctor,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Doctor);
                        }

                        let updates_badge = self
                            .updater
                            .available_release
                            .as_ref()
                            .map(|r| format!("v{}", r.version))
                            .or_else(|| {
                                self.updater
                                    .installed_update
                                    .as_ref()
                                    .map(|_| "Restart".to_owned())
                            });
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Updates,
                            "Updates",
                            "Automatic GitHub updates & offline SHA-256 verification",
                            expanded,
                            self.active_page == ActivePage::Updates,
                            updates_badge.as_deref(),
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Updates);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Preferences,
                            "Preferences",
                            "Theme, list density, launch options, storage & keyboard shortcuts",
                            expanded,
                            self.active_page == ActivePage::Preferences,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Preferences);
                        }
                    };

                    if expanded {
                        let reserve = if compact_h { 70.0 } else { 142.0 };
                        ScrollArea::vertical()
                            .id_salt("expanded_nav_scroll")
                            .max_height((ui.available_height() - reserve).max(140.0))
                            .show(ui, nav_body);
                    } else if compact_h {
                        ScrollArea::vertical()
                            .id_salt("compact_nav_scroll")
                            .max_height((ui.available_height() - 62.0).max(120.0))
                            .show(ui, |ui| {
                                ui.vertical_centered(nav_body);
                            });
                    } else {
                        ScrollArea::vertical()
                            .id_salt("collapsed_nav_scroll")
                            .max_height((ui.available_height() - 150.0).max(160.0))
                            .show(ui, |ui| {
                                ui.vertical_centered(nav_body);
                            });
                    }

                    // Bottom-pinned utilities
                    let bottom_align = if expanded { Align::Min } else { Align::Center };
                    ui.with_layout(egui::Layout::bottom_up(bottom_align), |ui| {
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Refresh,
                            "Refresh",
                            "Refresh mod list, conflicts & status",
                            expanded,
                            false,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            do_refresh = true;
                        }

                        if !self.in_sample_mode
                            && !compact_h
                            && theme::sidebar_nav_button(
                                ui,
                                &p,
                                Icon::ChangeFolder,
                                "Change folder…",
                                "Switch Fable installation folder",
                                expanded,
                                false,
                                None,
                                true,
                            )
                            .clicked()
                        {
                            change_folder = true;
                        }

                        if !compact_h
                            && theme::sidebar_nav_button(
                                ui,
                                &p,
                                Icon::Folder,
                                "Open mods folder",
                                "Open FableExtMods in Explorer",
                                expanded,
                                false,
                                None,
                                has_ready_mods,
                            )
                            .clicked()
                        {
                            open_mods_folder = true;
                        }

                        let (theme_icon, theme_label) = match self.theme_mode {
                            ThemeMode::Dark => (Icon::Sun, "Light mode"),
                            ThemeMode::Light => (Icon::Moon, "Dark mode"),
                        };
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            theme_icon,
                            theme_label,
                            "Switch between Albion Dark and Albion Light themes",
                            expanded,
                            false,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            sidebar_theme_toggle = true;
                        }
                    });
                });

            if toggle_collapse {
                self.sidebar_collapsed_override = Some(expanded);
            }
            if let Some(target) = nav_target {
                self.navigate_to_page(target);
            }
            if sidebar_theme_toggle {
                self.toggle_theme();
            }
            if open_mods_folder {
                if let Some(ref dir) = self.mods_dir {
                    if let Err(err) = self.platform.open_local_path(dir) {
                        self.push_toast(true, err, None);
                    }
                }
            }
            if change_folder {
                self.pick_and_open_game_folder();
            }
            if do_refresh {
                self.refresh_and_rehash();
            }
        }
    }
}
