//! The Settings page.

use crate::wording::count;
use super::*;
use crate::fableext_setup::InstalledState;

impl ModsApp {
    pub(crate) fn render_preferences_page(&mut self, ui: &mut Ui, p: &Palette) {
        theme::page_header(
            ui,
            p,
            "Settings",
            "Changes are saved right away.",
            None,
        );

        let game_dir = self.game_dir.clone();
        let mods_dir = self.mods_dir.clone();
        let game_running = self.is_game_running();

        let mut set_theme: Option<ThemeMode> = None;
        let mut set_accent: Option<AccentColor> = None;
        let mut set_density: Option<ViewDensity> = None;
        let mut set_scale: Option<UiScale> = None;
        let mut open_shortcuts = false;
        let mut clean_staging = false;
        let mut backup_zip = false;
        let mut backup_setup = false;
        let mut restore_setup = false;
        let saving_setup = self.is_reading(&LibraryRead::SetupBackup);
        let can_restore = !game_running && self.has_ready_mods_dir();
        let mut open_mods_dir = false;
        let mut open_updates = false;
        let mut open_whats_new = false;
        let mut change_folder = false;

        ScrollArea::vertical()
            .id_salt("preferences_page_scroll")
            .show(ui, |ui| {
                // 1. Appearance, Accent Color & View Density
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(15, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Appearance")
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(7.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Theme").size(12.5).color(p.text_secondary));
                            ui.add_space(4.0);
                            for (mode, label) in [
                                (ThemeMode::Dark, "Dark"),
                                (ThemeMode::Light, "Light"),
                            ] {
                                let active = self.theme_mode() == mode;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label).strong().color(if active {
                                                p.accent_highlight
                                            } else {
                                                p.text_secondary
                                            }),
                                        )
                                        .fill(if active {
                                            p.accent_soft
                                        } else {
                                            p.bg_input
                                        })
                                        .stroke(if active {
                                            Stroke::new(1.0, p.accent)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    set_theme = Some(mode);
                                }
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new("Accent color")
                                    .size(12.5)
                                    .color(p.text_secondary),
                            );
                            for accent in AccentColor::ALL {
                                let active = self.accent_color() == accent;
                                let sw = accent.swatch();
                                let font_id = egui::FontId::new(12.0, egui::FontFamily::Proportional);
                                let text_col = if active {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                };
                                let galley = ui.painter().layout_no_wrap(
                                    accent.label().to_owned(),
                                    font_id,
                                    text_col,
                                );
                                let desired = vec2(galley.size().x + 30.0, 28.0);
                                let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
                                resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        true,
                                        accent.label(),
                                    )
                                });
                                if ui.is_rect_visible(rect) {
                                    let fill = if active {
                                        p.accent_soft
                                    } else if resp.hovered() {
                                        p.bg_card_hover
                                    } else {
                                        p.bg_input
                                    };
                                    let stroke = if active {
                                        Stroke::new(1.25, sw)
                                    } else {
                                        Stroke::NONE
                                    };
                                    let painter = ui.painter();
                                    painter.rect(
                                        rect,
                                        CornerRadius::same(14),
                                        fill,
                                        stroke,
                                        egui::StrokeKind::Inside,
                                    );
                                    let dot_center = egui::pos2(rect.left() + 12.0, rect.center().y);
                                    painter.circle_filled(dot_center, 4.5, sw);
                                    if active {
                                        painter.circle_stroke(
                                            dot_center,
                                            6.0,
                                            Stroke::new(1.2, p.text_primary),
                                        );
                                    }
                                    painter.galley(
                                        egui::pos2(
                                            rect.left() + 22.0,
                                            rect.center().y - galley.size().y * 0.5,
                                        ),
                                        galley,
                                        text_col,
                                    );
                                }
                                if resp.clicked() {
                                    set_accent = Some(accent);
                                }
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Mod list")
                                    .size(12.5)
                                    .color(p.text_secondary),
                            );
                            ui.add_space(4.0);
                            for (dens, label) in [
                                (ViewDensity::Comfortable, "Comfortable"),
                                (ViewDensity::Compact, "Compact"),
                            ] {
                                let active = self.view_density() == dens;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label).strong().color(if active {
                                                p.accent_highlight
                                            } else {
                                                p.text_secondary
                                            }),
                                        )
                                        .fill(if active {
                                            p.accent_soft
                                        } else {
                                            p.bg_input
                                        })
                                        .stroke(if active {
                                            Stroke::new(1.0, p.accent)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    set_density = Some(dens);
                                }
                            }
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("Text size")
                                    .size(12.5)
                                    .color(p.text_secondary),
                            );
                            for sc in UiScale::ALL {
                                let active = self.ui_scale() == sc;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(sc.label())
                                                .size(12.0)
                                                .strong()
                                                .color(if active {
                                                    p.accent_highlight
                                                } else {
                                                    p.text_secondary
                                                }),
                                        )
                                        .fill(if active {
                                            p.accent_soft
                                        } else {
                                            p.bg_input
                                        })
                                        .stroke(if active {
                                            Stroke::new(1.0, p.accent)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    set_scale = Some(sc);
                                }
                            }
                        });
                    });

                ui.add_space(8.0);
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(15, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("App and game")
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Fable Mod Manager v{}",
                                    Version::running().label()
                                ))
                                .color(p.text_secondary),
                            );
                            if ui.button("Updates").clicked() {
                                open_updates = true;
                            }
                            if ui.button("What's new").clicked() {
                                open_whats_new = true;
                            }
                        });
                        let mut auto_upd = self.auto_check_updates == Some(true);
                        if theme::labeled_pill_toggle(
                            ui,
                            p,
                            &mut auto_upd,
                            "Check for app updates on startup (contacts GitHub)",
                        )
                        .changed()
                        {
                            self.choose_auto_update_check(auto_upd);
                        }
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            let path = match (&game_dir, self.in_sample_mode) {
                                (_, true) => "Practice library".to_owned(),
                                (Some(dir), _) => dir.display().to_string(),
                                (None, _) => "No game folder chosen".to_owned(),
                            };
                            ui.label(RichText::new(path).color(p.text_secondary));
                            let change = egui::Button::new("Change folder…");
                            if ui.add_enabled(!self.is_opening_folder(), change).clicked() {
                                change_folder = true;
                            }
                        });
                        if game_dir.is_some() && !self.in_sample_mode {
                            ui.label(
                                RichText::new({
                                    let fableext = self.fableext_status();
                                    match (&fableext.version, fableext.state) {
                                        (Some(v), InstalledState::Installed) => format!(
                                            "FableExt {v}. Game support data: {}.",
                                            self.id_table_status
                                        ),
                                        (None, InstalledState::Installed) => format!(
                                            "FableExt is installed. Game support data: {}.",
                                            self.id_table_status
                                        ),
                                        _ => "FableExt is not installed or not complete.".to_owned(),
                                    }
                                })
                                .size(12.0)
                                .color(p.text_secondary),
                            );
                        }
                    });

                ui.add_space(8.0);
                self.render_game_menu_settings(ui, p);
                self.render_nexus_settings(ui, p);

                // 2 & 3. Bento Row: Storage & Maintenance + Game Launching
                let ordered = self.ordered_mod_entries();
                let mut lua_b = 0u64;
                let mut assets_b = 0u64;
                let mut patch_b = 0u64;
                let mut native_b = 0u64;
                let mut other_b = 0u64;
                for m in &ordered {
                    let bytes = self
                        .storage_summary
                        .per_mod_bytes
                        .get(&m.mod_id)
                        .copied()
                        .unwrap_or(0);
                    let tags = self
                        .mod_formats
                        .get(&m.mod_id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    match primary_format_tag(tags) {
                        Some(ModFormatTag::NativeDll) => native_b += bytes,
                        Some(ModFormatTag::Assets) => assets_b += bytes,
                        Some(ModFormatTag::Patch) => patch_b += bytes,
                        Some(ModFormatTag::Lua) => lua_b += bytes,
                        _ => other_b += bytes,
                    }
                }
                let segments = [
                    ("Scripts", lua_b, p.blue),
                    ("Assets", assets_b, p.gold),
                    ("Patches", patch_b, p.purple),
                    ("DLLs", native_b, p.coral),
                    ("Other", other_b, p.accent),
                    (
                        "Unfinished installs",
                        self.storage_summary.incoming_bytes,
                        p.text_muted,
                    ),
                    (
                        "Old versions and backups",
                        self.storage_summary.old_copies_bytes(),
                        p.text_secondary,
                    ),
                ];
                let grand_total = self
                    .storage_summary
                    .total_mods_bytes
                    .saturating_add(self.storage_summary.incoming_bytes)
                    .saturating_add(self.storage_summary.old_copies_bytes());
                let old_copies_line = self.old_copies_line();
                let has_old_copies = !self.storage_summary.old_copies.is_empty();
                let mut review_old = false;
                let incoming_entries = self.storage_summary.incoming_entries;

                let render_storage_card = |ui: &mut Ui,
                                           clean_staging: &mut bool,
                                           backup_zip: &mut bool,
                                           backup_setup: &mut bool,
                                           restore_setup: &mut bool,
                                           open_mods_dir: &mut bool,
                                           review_old: &mut bool| {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Storage")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(6.0);
                            theme::paint_storage_bar(
                                ui,
                                p,
                                &segments,
                                &format_bytes(grand_total),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(&old_copies_line)
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                *review_old = ui
                                    .add_enabled(
                                        has_old_copies,
                                        egui::Button::new("Review and clear…"),
                                    )
                                    .clicked();
                                if ui
                                    .add_enabled(
                                        !game_running
                                            && mods_dir.is_some()
                                            && incoming_entries > 0,
                                        egui::Button::new("Clear unfinished installs"),
                                    )
                                    .clicked()
                                {
                                    *clean_staging = true;
                                }
                                if ui
                                    .add_enabled(
                                        mods_dir.is_some(),
                                        egui::Button::new("Open mods folder"),
                                    )
                                    .clicked()
                                {
                                    *open_mods_dir = true;
                                }
                            });
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                            ui.label(RichText::new("Backups").strong().color(p.text_primary));
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                *backup_zip = ui
                                    .add_enabled(
                                        mods_dir.is_some(),
                                        egui::Button::new("Back up settings"),
                                    )
                                    .on_hover_text("Mod settings, loadouts and load order, without the mods")
                                    .clicked();
                                *backup_setup = ui
                                    .add_enabled(
                                        mods_dir.is_some() && !saving_setup,
                                        egui::Button::new("Back up my whole setup"),
                                    )
                                    .on_hover_text("Saves one file (.fmmbackup.zip) in FableExtMods/_backups/")
                                    .clicked();
                                *restore_setup = ui
                                    .add_enabled(
                                        can_restore,
                                        egui::Button::new("Restore whole setup…"),
                                    )
                                    .on_hover_text("Shows what is in a backup before anything changes")
                                    .clicked();
                            });
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("The whole setup is your mods, their order, settings and links, and your loadouts. It is for your own PCs. Don't share it: the mods belong to their authors.")
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        });
                };

                let render_launch_card = |ui: &mut Ui,
                                          launch_use_steam: &mut bool,
                                          launch_extra_args: &mut String| {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Starting the game")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(6.0);
                            theme::checkbox(
                                ui,
                                p,
                                launch_use_steam,
                                "Start through Steam",
                            );
                            ui.add_enabled_ui(!*launch_use_steam, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let lbl = ui.label("Launch arguments");
                                    ui.add(
                                        egui::TextEdit::singleline(launch_extra_args)
                                            .desired_width(210.0)
                                            .hint_text("e.g. -windowed"),
                                    )
                                    .labelled_by(lbl.id);
                                });
                            });
                        });
                };

                if ui.available_width() >= 660.0 {
                    ui.columns(2, |cols| {
                        render_storage_card(
                            &mut cols[0],
                            &mut clean_staging,
                            &mut backup_zip,
                            &mut backup_setup,
                            &mut restore_setup,
                            &mut open_mods_dir,
                            &mut review_old,
                        );
                        render_launch_card(
                            &mut cols[1],
                            &mut self.launch_use_steam,
                            &mut self.launch_extra_args,
                        );
                    });
                } else {
                    render_storage_card(
                        ui,
                        &mut clean_staging,
                        &mut backup_zip,
                        &mut backup_setup,
                        &mut restore_setup,
                        &mut open_mods_dir,
                        &mut review_old,
                    );
                    ui.add_space(8.0);
                    render_launch_card(
                        ui,
                        &mut self.launch_use_steam,
                        &mut self.launch_extra_args,
                    );
                }

                if review_old {
                    self.open_old_copies();
                }
                ui.add_space(8.0);

                // 4. Keyboard Shortcuts Guide (compact 2-column Apple reference grid)
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(14, 11))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Keyboard shortcuts")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if ui.button("Show all").clicked() {
                                open_shortcuts = true;
                            }
                        });
                        ui.add_space(6.0);
                        let shortcuts = [
                            ("Ctrl + K", "Search mods, settings and actions"),
                            ("Ctrl + F", "Search your mods"),
                            ("Ctrl + Z", "Undo the last switch or order change"),
                            ("↑ / ↓", "Previous or next mod"),
                            ("Space", "Switch the selected mod on or off"),
                            ("Alt + ↑ / ↓", "Move the mod up or down in load order"),
                            ("Delete", "Remove the selected mod"),
                        ];
                        if ui.available_width() >= 580.0 {
                            for pair in shortcuts.chunks(2) {
                                ui.columns(2, |cols| {
                                    for (ci, (keys, desc)) in pair.iter().enumerate() {
                                        cols[ci].horizontal_wrapped(|ui| {
                                            theme::badge_pill(
                                                ui,
                                                keys,
                                                p.text_primary,
                                                p.bg_input,
                                            );
                                            ui.label(
                                                RichText::new(*desc)
                                                    .size(12.0)
                                                    .color(p.text_secondary),
                                            );
                                        });
                                    }
                                });
                                ui.add_space(3.0);
                            }
                        } else {
                            for (keys, desc) in shortcuts {
                                ui.horizontal_wrapped(|ui| {
                                    theme::badge_pill(ui, keys, p.text_primary, p.bg_input);
                                    ui.label(
                                        RichText::new(desc).size(12.0).color(p.text_secondary),
                                    );
                                });
                                ui.add_space(2.0);
                            }
                        }
                    });
            });

        if let Some(mode) = set_theme {
            if self.theme_mode() != mode {
                self.set_theme_mode(mode);
                self.notify_theme_changed();
            }
        }
        if let Some(acc) = set_accent {
            if self.accent_color() != acc {
                self.set_accent_color(acc);
                self.notify_accent_changed();
            }
        }
        if let Some(dens) = set_density {
            if self.view_density() != dens {
                self.set_view_density(dens);
                self.notify_density_changed();
            }
        }
        if let Some(scale) = set_scale {
            if self.ui_scale() != scale {
                self.set_ui_scale(scale);
                self.notify_scale_changed();
            }
        }
        if open_whats_new {
            self.open_whats_new();
        }
        if open_updates {
            self.navigate_to_page(ActivePage::Updates);
        }
        if change_folder {
            self.pick_and_open_game_folder();
        }
        if open_shortcuts {
            self.shortcuts_overlay_open = true;
        }
        if clean_staging {
            if let Some(ref dir) = mods_dir {
                self.release_library_files();
                match mod_insights::clean_incoming_staging(dir) {
                    Ok(done) => {
                        let mut msg = format!(
                            "Cleared {}.",
                            count(done.removed, "unfinished install", "unfinished installs")
                        );
                        for copy in &done.rescued {
                            msg.push_str(&format!(" Kept an old mod copy: {}.", copy.display()));
                        }
                        self.push_toast(
                            false,
                            msg,
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
        if backup_setup {
            self.request_read(LibraryRead::SetupBackup);
        }
        if restore_setup {
            if let Some(path) = self.platform.pick_mod_archive() {
                self.queue_install_path(path);
            }
        }
        if backup_zip {
            if let Some(ref dir) = mods_dir {
                match export_config_backup_zip(dir) {
                    Ok(path) => {
                        self.push_toast(
                            false,
                            format!("Backup saved to {}.", path.display()),
                            None,
                        );
                    }
                    Err(err) => self.push_toast(true, format!("Backup failed: {err}"), None),
                }
            }
        }
        if open_mods_dir {
            if let Some(ref dir) = mods_dir {
                if let Err(err) = self.platform.open_local_path(dir) {
                    self.push_toast(true, err, None);
                }
            }
        }
    }
}
