//! The Ctrl+K command palette.

use super::*;

enum PaletteCommand {
    Navigate(ActivePage),
    OpenToolsTab(ToolsTab),
    AddModFromArchive,
    AddModFromFolder,
    OpenModsFolder,
    OpenShortcuts,
    ToggleTheme,
    SetAccent(AccentColor),
    ToggleDensity,
    AutoSortOrder,
    UndoLast,
    CopyModList,
    BackupConfigsZip,
    BackupSetup,
    Refresh,
    LaunchOptions,
    CleanVanillaPrompt,
    RemountModded,
    CheckForUpdates,
    FableExtSetup,
    GameSupport,
    GameFit,
    InspectMod(String, Option<InspectorTab>),
    OpenConfigSetting(String, String),
    ToggleMod(String, bool),
}

impl ModsApp {
    pub(crate) fn render_command_palette_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.command_palette_open {
            return;
        }

        let has_ready_mods = self.has_ready_mods_dir();
        let needle = self.command_palette_query.trim().to_ascii_lowercase();
        let next_theme_label = match self.theme_mode() {
            ThemeMode::Dark => "Use light mode",
            ThemeMode::Light => "Use dark mode",
        };
        let next_density_label = match self.view_density() {
            ViewDensity::Comfortable => "Compact view",
            ViewDensity::Compact => "Comfortable view",
        };

        let mut items: Vec<(String, &'static str, Icon, PaletteCommand)> = Vec::new();
        if self.game_dir.is_some() {
            items.push((
                "Go to Home".to_owned(),
                "Page",
                Icon::Home,
                PaletteCommand::Navigate(ActivePage::Home),
            ));
            items.push((
                "Go to Mods".to_owned(),
                "Page",
                Icon::Mods,
                PaletteCommand::Navigate(ActivePage::Mods),
            ));
            if has_ready_mods {
                items.push((
                    "Go to Loadouts".to_owned(),
                    "Page",
                    Icon::Loadouts,
                    PaletteCommand::Navigate(ActivePage::Loadouts),
                ));
                for (title, icon, page) in [
                    ("Game logs", Icon::Logs, ActivePage::Logs),
                    ("File conflicts", Icon::DataTree, ActivePage::DataConflicts),
                    ("Find a crashing mod", Icon::Bisector, ActivePage::Bisector),
                ] {
                    items.push((
                        title.to_owned(),
                        Section::Fix.label(),
                        icon,
                        PaletteCommand::Navigate(page),
                    ));
                }
                for tab in ToolsTab::ALL {
                    items.push((
                        tab.title().to_owned(),
                        tab.section().label(),
                        Icon::Tools,
                        PaletteCommand::OpenToolsTab(tab),
                    ));
                }
                items.push((
                    "Add a mod from a file…".to_owned(),
                    "Action",
                    Icon::Folder,
                    PaletteCommand::AddModFromArchive,
                ));
                items.push((
                    "Open modpack…".to_owned(),
                    "Action",
                    Icon::Loadouts,
                    PaletteCommand::AddModFromArchive,
                ));
                items.push((
                    "Add a mod from a folder…".to_owned(),
                    "Action",
                    Icon::Folder,
                    PaletteCommand::AddModFromFolder,
                ));
                items.push((
                    "Fix load order".to_owned(),
                    "Action",
                    Icon::Refresh,
                    PaletteCommand::AutoSortOrder,
                ));
                items.push((
                    "Copy mod list".to_owned(),
                    "Export",
                    Icon::Loadouts,
                    PaletteCommand::CopyModList,
                ));
                items.push((
                    "Back up settings and loadouts".to_owned(),
                    "Backup",
                    Icon::Folder,
                    PaletteCommand::BackupConfigsZip,
                ));
                items.push((
                    "Back up my whole setup".to_owned(),
                    "Backup",
                    Icon::Folder,
                    PaletteCommand::BackupSetup,
                ));
                items.push((
                    "Restore whole setup…".to_owned(),
                    "Backup",
                    Icon::Folder,
                    PaletteCommand::AddModFromArchive,
                ));
            }
            items.push((
                "Go to Settings".to_owned(),
                "Page",
                Icon::Preferences,
                PaletteCommand::Navigate(ActivePage::Preferences),
            ));
            if !self.undo_stack.is_empty() {
                items.push((
                    "Undo last action".to_owned(),
                    "Undo",
                    Icon::Refresh,
                    PaletteCommand::UndoLast,
                ));
            }
            if self.mods_dir.is_some() {
                items.push((
                    "Open mods folder".to_owned(),
                    "Action",
                    Icon::Folder,
                    PaletteCommand::OpenModsFolder,
                ));
            }
            items.push((
                "Launch options".to_owned(),
                "Action",
                Icon::Gear,
                PaletteCommand::LaunchOptions,
            ));
            items.push((
                "Refresh library".to_owned(),
                "Action",
                Icon::Refresh,
                PaletteCommand::Refresh,
            ));
            if has_ready_mods && !self.in_sample_mode {
                if self.vanilla_unmounted {
                    items.push((
                        "Turn mods back on".to_owned(),
                        "Action",
                        Icon::Play,
                        PaletteCommand::RemountModded,
                    ));
                } else {
                    items.push((
                        "Turn all mods off…".to_owned(),
                        "Action",
                        Icon::Tools,
                        PaletteCommand::CleanVanillaPrompt,
                    ));
                }
            }
        }
        items.push((
            "Go to Fix a problem".to_owned(),
            "Page",
            Icon::Tools,
            PaletteCommand::Navigate(ActivePage::FixProblem),
        ));
        items.push((
            "Check my setup".to_owned(),
            "Page",
            Icon::Doctor,
            PaletteCommand::Navigate(ActivePage::Doctor),
        ));
        items.push((
            "Updates".to_owned(),
            "Page",
            Icon::Updates,
            PaletteCommand::Navigate(ActivePage::Updates),
        ));
        items.push((
            self.fableext_button_label().to_owned(),
            "Updates",
            Icon::Updates,
            PaletteCommand::FableExtSetup,
        ));
        items.push((
            "Get game support after a Fable update…".to_owned(),
            "Updates",
            Icon::Updates,
            PaletteCommand::GameSupport,
        ));
        items.push((
            "Check mods after a game update".to_owned(),
            "Fix a problem",
            Icon::Doctor,
            PaletteCommand::GameFit,
        ));
        if self.update_backend.is_some() {
            items.push((
                "Check for updates now (GitHub)".to_owned(),
                "Updates",
                Icon::Updates,
                PaletteCommand::CheckForUpdates,
            ));
        }
        items.push((
            next_theme_label.to_owned(),
            "Theme",
            if self.theme_mode() == ThemeMode::Dark {
                Icon::Sun
            } else {
                Icon::Moon
            },
            PaletteCommand::ToggleTheme,
        ));
        for accent in AccentColor::ALL {
            if accent != self.accent_color() {
                items.push((
                    format!("Accent: {}", accent.label()),
                    "Accent",
                    Icon::Preferences,
                    PaletteCommand::SetAccent(accent),
                ));
            }
        }
        items.push((
            next_density_label.to_owned(),
            "View",
            if self.view_density() == ViewDensity::Comfortable {
                Icon::CompactView
            } else {
                Icon::CardView
            },
            PaletteCommand::ToggleDensity,
        ));
        items.push((
            "Keyboard shortcuts".to_owned(),
            "Help",
            Icon::Preferences,
            PaletteCommand::OpenShortcuts,
        ));

        // Settings of every mod can be searched too.
        if !needle.is_empty() {
            for hit in global_config::search_global_configs(&self.global_config_index, &needle, 6) {
                items.push((
                    format!(
                        "Setting: {} › {} ({})",
                        hit.mod_name, hit.label, hit.current_display
                    ),
                    "Setting",
                    Icon::Gear,
                    PaletteCommand::OpenConfigSetting(
                        hit.mod_id.clone(),
                        hit.qualified_key.clone(),
                    ),
                ));
            }
        }

        if let Some(ref rep) = self.report {
            for m in &rep.mods {
                items.push((
                    format!("Inspect {} ({})", m.name, m.mod_id),
                    "Mod",
                    Icon::Mods,
                    PaletteCommand::InspectMod(m.mod_id.clone(), Some(InspectorTab::Overview)),
                ));
                let verb = if m.player_off { "Switch on" } else { "Switch off" };
                items.push((
                    format!("{verb} {} ({})", m.name, m.mod_id),
                    "Toggle",
                    Icon::Play,
                    PaletteCommand::ToggleMod(m.mod_id.clone(), m.player_off),
                ));
                if self
                    .mod_formats
                    .get(&m.mod_id)
                    .is_some_and(|tags| tags.contains(&ModFormatTag::Configurable))
                {
                    items.push((
                        format!("Configure {} settings", m.name),
                        "Config",
                        Icon::Gear,
                        PaletteCommand::InspectMod(m.mod_id.clone(), Some(InspectorTab::Settings)),
                    ));
                }
            }
        }

        let filtered: Vec<(usize, String, &'static str, Icon)> = items
            .iter()
            .enumerate()
            .filter(|(_, (title, kind, _, command))| {
                needle.is_empty()
                    // Found by its name in the settings file or by what it does.
                    || matches!(command, PaletteCommand::OpenConfigSetting(..))
                    || title.to_ascii_lowercase().contains(&needle)
                    || kind.to_ascii_lowercase().contains(&needle)
            })
            .take(12)
            .map(|(idx, (title, kind, icon, _))| (idx, title.clone(), *kind, *icon))
            .collect();

        if filtered.is_empty() {
            self.command_palette_selected = 0;
        } else if self.command_palette_selected >= filtered.len() {
            self.command_palette_selected = filtered.len() - 1;
        }

        let (key_down, key_up, key_enter, key_esc) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if key_down && !filtered.is_empty() {
            self.command_palette_selected = (self.command_palette_selected + 1) % filtered.len();
        } else if key_up && !filtered.is_empty() {
            self.command_palette_selected = if self.command_palette_selected == 0 {
                filtered.len() - 1
            } else {
                self.command_palette_selected - 1
            };
        }

        let mut chosen_idx: Option<usize> = None;
        let mut close = key_esc;

        egui::Window::new("Command Palette")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([520.0, 360.0])
            .anchor(egui::Align2::CENTER_TOP, [0.0, 62.0])
            .show(ctx, |ui| {
                theme::keep_input_here(ui);
                ui.set_min_width((ctx.content_rect().width() - 60.0).clamp(240.0, 480.0));
                // Spotlight Header Caption + ESC pill
                let mut search_lbl_id = egui::Id::NULL;
                ui.horizontal(|ui| {
                    let lbl = ui.label(
                        RichText::new("Command search")
                            .size(12.0)
                            .strong()
                            .color(p.text_muted),
                    );
                    search_lbl_id = lbl.id;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("ESC")
                                        .size(12.0)
                                        .strong()
                                        .color(p.text_muted),
                                )
                                .fill(p.bg_card)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_text("Close")
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                ui.add_space(4.0);
                // Spotlight Search Input Bar
                egui::Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (ic_r, _) =
                                ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            theme::draw_icon(ui.painter(), ic_r, Icon::Search, p.text_muted);
                            let edit = ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.command_palette_query)
                                        .frame(egui::Frame::NONE)
                                        .align(egui::Align2::LEFT_CENTER)
                                        .desired_width(410.0)
                                        .hint_text("Search mods, pages, themes, or actions…"),
                                )
                                .labelled_by(search_lbl_id);
                            if self.command_palette_focus_pending {
                                edit.request_focus();
                                self.command_palette_focus_pending = false;
                            }
                            if edit.changed() {
                                self.command_palette_selected = 0;
                            }
                        });
                    });

                if key_enter && !filtered.is_empty() {
                    chosen_idx = Some(filtered[self.command_palette_selected].0);
                }

                ui.add_space(8.0);

                if filtered.is_empty() {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No matching commands or mods.")
                                .color(p.text_muted),
                        );
                    });
                    ui.add_space(12.0);
                } else {
                    ScrollArea::vertical()
                        .id_salt("command_palette_scroll")
                        .max_height((ctx.content_rect().height() - 240.0).clamp(90.0, 265.0))
                        .show(ui, |ui| {
                            for (row_idx, (idx, title, kind, icon)) in filtered.iter().enumerate() {
                                let is_sel = row_idx == self.command_palette_selected;
                                let row_resp = egui::Frame::new()
                                    .fill(if is_sel {
                                        p.accent_soft
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (ic_r, _) = ui.allocate_exact_size(
                                                vec2(14.0, 14.0),
                                                Sense::hover(),
                                            );
                                            theme::draw_icon(
                                                ui.painter(),
                                                ic_r,
                                                *icon,
                                                if is_sel {
                                                    p.accent_highlight
                                                } else {
                                                    p.text_muted
                                                },
                                            );
                                            ui.add_space(2.0);
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(title)
                                                            .size(13.0)
                                                            .color(p.text_primary),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::NONE),
                                                )
                                                .clicked()
                                            {
                                                chosen_idx = Some(*idx);
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    theme::badge_pill(
                                                        ui,
                                                        kind,
                                                        if is_sel {
                                                            p.accent_highlight
                                                        } else {
                                                            p.text_muted
                                                        },
                                                        if is_sel {
                                                            p.bg_panel
                                                        } else {
                                                            p.bg_input
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    })
                                    .response;
                                if is_sel && (key_down || key_up) {
                                    row_resp.scroll_to_me(None);
                                }
                                if row_resp.hovered() {
                                    self.command_palette_selected = row_idx;
                                }
                                if row_resp.interact(Sense::click()).clicked() {
                                    chosen_idx = Some(*idx);
                                }
                            }
                        });
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("↑↓ Navigate  ·  ↵ Run  ·  Esc Close")
                            .size(12.0)
                            .color(p.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Close palette")
                                        .size(12.0)
                                        .color(p.text_muted),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE),
                            )
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });

        if let Some(idx) = chosen_idx {
            let (_, _, _, cmd) = items.swap_remove(idx);
            self.command_palette_open = false;
            self.command_palette_query.clear();
            self.command_palette_selected = 0;
            match cmd {
                PaletteCommand::Navigate(page) => self.navigate_to_page(page),
                PaletteCommand::OpenToolsTab(tab) => self.open_tool(tab),
                PaletteCommand::AddModFromArchive => {
                    if let Some(path) = self.platform.pick_mod_archive() {
                        self.queue_install_path(path);
                    }
                }
                PaletteCommand::AddModFromFolder => {
                    if let Some(path) = self.platform.pick_mod_folder() {
                        self.queue_install_path(path);
                    }
                }
                PaletteCommand::OpenModsFolder => self.open_mods_folder(),
                PaletteCommand::OpenShortcuts => self.shortcuts_overlay_open = true,
                PaletteCommand::ToggleTheme => self.toggle_theme(),
                PaletteCommand::SetAccent(acc) => {
                    if self.accent_color() != acc {
                        self.set_accent_color(acc);
                        self.notify_accent_changed();
                    }
                }
                PaletteCommand::ToggleDensity => self.toggle_density(),
                PaletteCommand::AutoSortOrder => self.auto_sort_load_order(),
                PaletteCommand::UndoLast => self.execute_undo(),
                PaletteCommand::CopyModList => {
                    let entries = self.ordered_mod_entries();
                    ctx.copy_text(mod_insights::mod_list_text(&entries));
                    self.push_toast(
                        false,
                        "Mod list copied.".to_owned(),
                        None,
                    );
                }
                PaletteCommand::BackupSetup => self.request_read(LibraryRead::SetupBackup),
                PaletteCommand::BackupConfigsZip => {
                    if let Some(ref mods_dir) = self.mods_dir.clone() {
                        match export_config_backup_zip(mods_dir) {
                            Ok(path) => self.push_toast(
                                false,
                                format!("Backup saved to {}.", path.display()),
                                None,
                            ),
                            Err(err) => {
                                self.push_toast(true, format!("Backup failed: {err}"), None)
                            }
                        }
                    }
                }
                PaletteCommand::Refresh => self.refresh_and_rehash(),
                PaletteCommand::LaunchOptions => self.launch_options_open = true,
                PaletteCommand::CleanVanillaPrompt => {
                    self.open_tool(ToolsTab::CleanVanilla);
                    self.confirm_vanilla_restore_open = true;
                }
                PaletteCommand::RemountModded => self.execute_remount_modded(),
                PaletteCommand::CheckForUpdates => {
                    self.navigate_to_page(ActivePage::Updates);
                    self.start_remote_update_check(ctx, false);
                }
                PaletteCommand::FableExtSetup => self.open_fableext_setup(),
                PaletteCommand::GameSupport => self.open_game_support(),
                PaletteCommand::GameFit => self.open_game_fit(),
                PaletteCommand::InspectMod(mod_id, tab) => {
                    self.active_page = ActivePage::Mods;
                    self.select_mod(mod_id, tab);
                    self.compact_inspector_open = true;
                }
                PaletteCommand::OpenConfigSetting(mod_id, key) => {
                    self.active_page = ActivePage::Mods;
                    self.select_mod(mod_id, Some(InspectorTab::Settings));
                    self.config_search_query = key;
                    self.compact_inspector_open = true;
                }
                PaletteCommand::ToggleMod(mod_id, enable) => {
                    self.request_mod_toggle(mod_id, enable);
                }
            }
        } else if close {
            self.command_palette_open = false;
            self.command_palette_query.clear();
            self.command_palette_selected = 0;
        }
    }
}
