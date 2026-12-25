//! The Tools page and its tabs.

use crate::wording::count;
use super::*;

impl ModsApp {
    pub(crate) fn render_tools_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let tab = self.tools.tab;
        let close = theme::page_header(
            ui,
            p,
            tab.title(),
            tab.summary(),
            Some(tab.section().label()),
        );

        let mut scan_vault = false;
        let mut inspect_cosave_file_click = false;
        let mut browse_cosave = false;
        let mut restore_cosave_idx: Option<usize> = None;

        let mut open_vanilla_confirm = false;
        let mut do_remount_modded = false;

        let mut browse_import = false;
        let mut preview_import_click = false;
        let mut apply_import_click = false;

        let mut toggle_overlay: Option<bool> = None;
        let mut toggle_recon: Option<bool> = None;
        let mut toggle_f10_mod: Option<(String, bool)> = None;
        let mut clear_f10_all = false;

        let mut gen_bundle = false;
        let mut copy_bundle = false;
        let mut export_bundle = false;

        let bridge_status = f10_bridge::inspect_runtime_bridge(&mods_dir);
        let game_running = self.is_game_running();
        let installed_ids: Vec<String> = self
            .report
            .as_ref()
            .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
            .unwrap_or_default();

        ScrollArea::vertical()
            .id_salt("tools_page_scroll")
            .show(ui, |ui| match self.tools.tab {
                ToolsTab::Benchmark => self.render_tools_benchmark_tab(ui, p, &mods_dir),
                ToolsTab::Downloads => self.render_tools_downloads_tab(ui, p, &mods_dir),
                ToolsTab::History => self.render_tools_history_tab(ui, p, &mods_dir),
                ToolsTab::Security => self.render_tools_security_tab(ui, p, &mods_dir),
                ToolsTab::ModCreator => self.render_tools_mod_creator_tab(ui, p, &mods_dir),
                ToolsTab::SaveGuard => {
                    ui.label(
                        "See which mods a save was made with before you load it.",
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Look for saves").clicked() {
                            scan_vault = true;
                        }
                        let lbl = ui.label("Mod save file");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.tools.cosave_path_input)
                                .desired_width(240.0)
                                .hint_text("Path to a .fxcs file"),
                        )
                        .labelled_by(lbl.id);
                        if ui.button("Browse…").clicked() {
                            browse_cosave = true;
                        }
                        if ui.button("Check file").clicked() {
                            inspect_cosave_file_click = true;
                        }
                    });
                    theme::checkbox(
                        ui,
                        p,
                        &mut self.tools.cosave_disable_extras,
                        "Also switch off mods that the save does not use",
                    );
                    ui.add_space(8.0);
                    if self.tools.cosaves.is_empty() {
                        egui::Frame::new()
                            .fill(p.bg_card)
                            .stroke(Stroke::new(1.0, p.border_subtle))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(
                                        "No saves with mod data found. Choose a .fxcs file above, or look again after playing with mods.",
                                    )
                                    .color(p.text_muted),
                                );
                            });
                    } else {
                        for (idx, rep) in self.tools.cosaves.iter().enumerate() {
                            egui::Frame::new()
                                .fill(p.bg_card)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.strong(&rep.file_name);
                                        ui.weak(format!("checkpoint {}", rep.checkpoint));
                                        if rep.is_clean() {
                                            ui.colored_label(
                                                p.accent_highlight,
                                                "All save mods active",
                                            );
                                        } else {
                                            ui.colored_label(
                                                p.gold,
                                                format!(
                                                    "{} off, {} missing",
                                                    rep.disabled_count(),
                                                    rep.missing_count()
                                                ),
                                            );
                                        }
                                    });
                                    for m in &rep.mods {
                                        let (tag, col) = match m.status {
                                            SaveModStatus::Ready => ("Ready", p.accent_highlight),
                                            SaveModStatus::Disabled => ("Off", p.gold),
                                            SaveModStatus::Missing => ("Missing", p.coral),
                                        };
                                        ui.horizontal(|ui| {
                                            ui.colored_label(col, format!("[{tag}]"));
                                            ui.label(&m.mod_id);
                                        });
                                    }
                                    if (rep.disabled_count() > 0
                                        || self.tools.cosave_disable_extras)
                                        && ui
                                            .button(format!(
                                                "Use the mods of this save ({})",
                                                rep.file_name
                                            ))
                                            .clicked()
                                    {
                                        restore_cosave_idx = Some(idx);
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    }
                    self.render_save_snapshots_section(ui, p, &mods_dir);
                }
                ToolsTab::CleanVanilla => {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(
                            1.0,
                            if self.vanilla_unmounted {
                                p.gold.linear_multiply(0.6)
                            } else {
                                p.border_subtle
                            },
                        ))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Play without any mods")
                                        .size(16.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                if self.vanilla_unmounted {
                                    theme::badge_pill(
                                        ui,
                                        "Mods are off",
                                        p.gold,
                                        p.gold_soft,
                                    );
                                } else {
                                    theme::badge_pill(
                                        ui,
                                        "Mods are on",
                                        p.accent_highlight,
                                        p.accent_soft,
                                    );
                                }
                            });
                            ui.add_space(6.0);
                            ui.label(
                                "Use this before a game update, or to check whether a problem comes from your mods.",
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "• FableExt is switched off (version.dll is renamed, not deleted)\n• Your switches and load order are remembered, so you can turn everything back on\n• The crash finder is stopped and unfinished installs are cleared\n• Your mods and their settings are not deleted",
                                )
                                .color(p.text_secondary),
                            );
                            ui.add_space(12.0);
                            if self.vanilla_unmounted {
                                if theme::primary_button(
                                    ui,
                                    p,
                                    None,
                                    "Turn mods back on",
                                    !game_running,
                                    "Close the game first.",
                                )
                                    .clicked()
                                {
                                    do_remount_modded = true;
                                }
                            } else {
                                let can_unmount = !game_running && !self.in_sample_mode;
                                let mut label = RichText::new("Turn all mods off…").strong();
                                if can_unmount {
                                    label = label.color(theme::ON_DANGER);
                                }
                                let mut button = egui::Button::new(label);
                                if can_unmount {
                                    button = button.fill(theme::DANGER);
                                }
                                if ui
                                    .add_enabled(can_unmount, button)
                                    .on_disabled_hover_text(if game_running {
                                        "Close the game first."
                                    } else {
                                        "Not available in the practice library."
                                    })
                                    .clicked()
                                {
                                    open_vanilla_confirm = true;
                                }
                            }
                        });
                }
                ToolsTab::ImportProfile => {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                "Choose modlist.txt from MO2 or fablex_load_order.json from Vortex. Mod files are not changed.",
                            );
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                let lbl = ui.label("File");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.tools.import_path_input)
                                        .desired_width(280.0)
                                        .hint_text("Path to modlist.txt or fablex_load_order.json"),
                                )
                                .labelled_by(lbl.id);
                                if ui.button("Browse…").clicked() {
                                    browse_import = true;
                                }
                                if ui.button("Preview").clicked() {
                                    preview_import_click = true;
                                }
                            });
                            if let Some(ref prev) = self.tools.import_preview {
                                ui.add_space(8.0);
                                ui.separator();
                                ui.add_space(6.0);
                                ui.strong(&prev.source_kind);
                                ui.label(format!(
                                    "Found {} on, {} off, {} in order, {}",
                                    prev.matched_enabled.len(),
                                    prev.matched_disabled.len(),
                                    prev.ordered_mod_ids.len(),
                                    count(prev.separators.len(), "category", "categories")
                                ));
                                if !prev.unmatched_entries.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Not installed here ({}): {}",
                                            prev.unmatched_entries.len(),
                                            prev.unmatched_entries
                                                .iter()
                                                .take(8)
                                                .cloned()
                                                .collect::<Vec<_>>()
                                                .join(", ")
                                        ))
                                        .color(p.text_muted),
                                    );
                                }
                                ui.add_space(8.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Import")
                                                .strong()
                                                .color(p.on_accent),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    apply_import_click = true;
                                }
                            }
                        });
                }
                ToolsTab::RuntimeF10 => {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                let status_lbl = if bridge_status.game_running {
                                    RichText::new("The game is running")
                                        .strong()
                                        .color(p.accent_highlight)
                                } else {
                                    RichText::new("The game is not running").color(p.text_muted)
                                };
                                ui.label(status_lbl);
                                ui.separator();
                                ui.label(format!(
                                    "Last game log: {}, {}",
                                    count(bridge_status.recent_errors, "error", "errors"),
                                    count(bridge_status.recent_warnings, "warning", "warnings")
                                ));
                            });
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(6.0);

                            let mut overlay = bridge_status.overlay_enabled.unwrap_or(false);
                            if theme::checkbox(
                                    ui,
                                    p,
                                    &mut overlay,
                                    "Show the FableExt menu in the game when you press F10",
                                )
                                .changed()
                            {
                                toggle_overlay = Some(overlay);
                            }
                            let mut recon = bridge_status.recon_enabled.unwrap_or(false);
                            if theme::checkbox(
                                    ui,
                                    p,
                                    &mut recon,
                                    "Write extra details to the game log (helps when a game update breaks mods)",
                                )
                                .changed()
                            {
                                toggle_recon = Some(recon);
                            }

                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.strong(format!(
                                    "Mods that are off ({}). This is the same as the switches on the Mods page.",
                                    bridge_status.f10_disabled.len()
                                ));
                                if !bridge_status.f10_disabled.is_empty()
                                    && ui.button("Switch all on").clicked()
                                {
                                    clear_f10_all = true;
                                }
                            });
                            ui.add_space(4.0);
                            for mod_id in &installed_ids {
                                let mut excluded = bridge_status.f10_disabled.contains(mod_id);
                                if theme::checkbox(ui, p, &mut excluded, format!("{mod_id} is off"))
                                    .changed()
                                {
                                    toggle_f10_mod = Some((mod_id.clone(), excluded));
                                }
                            }
                        });
                }
                ToolsTab::SupportBundle => {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                "Personal folder names are replaced with <USER>. Read it before you share it.",
                            );
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add_enabled(
                                        !self.is_reading(&LibraryRead::SupportReport),
                                        egui::Button::new(
                                            RichText::new("Create report")
                                                .strong()
                                                .color(p.on_accent),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    gen_bundle = true;
                                }
                                self.show_read_progress(ui, p, &LibraryRead::SupportReport);
                                if ui
                                    .add_enabled(
                                        !self.tools.support_bundle_text.is_empty(),
                                        egui::Button::new("Copy report"),
                                    )
                                    .clicked()
                                {
                                    copy_bundle = true;
                                }
                                if ui
                                    .add_enabled(
                                        !self.tools.support_bundle_text.is_empty(),
                                        egui::Button::new("Save report"),
                                    )
                                    .clicked()
                                {
                                    export_bundle = true;
                                }
                            });
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(6.0);
                            if self.tools.support_bundle_text.is_empty() {
                                ui.label(
                                    RichText::new(
                                        "No report yet.",
                                    )
                                    .color(p.text_muted),
                                );
                            } else {
                                ScrollArea::horizontal()
                                    .id_salt("support_bundle_text_scroll")
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(&self.tools.support_bundle_text)
                                                .monospace(),
                                        );
                                    });
                            }
                        });
                }
            });

        if open_vanilla_confirm {
            self.confirm_vanilla_restore_open = true;
        }
        if do_remount_modded {
            self.execute_remount_modded();
        }

        if scan_vault {
            self.tools.cosaves = cosave_guard::scan_cosave_vault(&mods_dir);
            self.tools.save_snapshots = power_tools::list_save_snapshots(&mods_dir);
        }
        if browse_cosave {
            if let Some(path) = self
                .platform
                .pick_any_file("Choose a FableExt co-save (.fxcs)")
            {
                self.tools.cosave_path_input = path.display().to_string();
                inspect_cosave_file_click = true;
            }
        }
        if inspect_cosave_file_click {
            let path = PathBuf::from(self.tools.cosave_path_input.trim());
            match cosave_guard::inspect_cosave_file(&mods_dir, &path) {
                Ok(rep) => {
                    self.tools.cosaves.retain(|c| c.path != rep.path);
                    self.tools.cosaves.insert(0, rep);
                }
                Err(err) => self.push_toast(true, err, None),
            }
        }
        if let Some(idx) = restore_cosave_idx {
            if let Some(rep) = self.tools.cosaves.get(idx).cloned() {
                match cosave_guard::restore_save_loadout(
                    &mods_dir,
                    &rep,
                    self.tools.cosave_disable_extras,
                ) {
                    Ok((prev, changed)) => {
                        self.last_loadout_undo = Some((
                            format!("Save {}", rep.file_name),
                            fablex_install::LoadoutUndoSnapshot {
                                mods_state: prev,
                                previous_load_order_json: fs::read_to_string(
                                    mods_dir.join("fablex_load_order.json"),
                                )
                                .ok(),
                                previous_configs: std::collections::BTreeMap::new(),
                            },
                        ));
                        self.push_toast(
                            false,
                            format!(
                                "Went back to the mods used with {}. Changed {}. You can undo this on the Loadouts page.",
                                rep.file_name,
                                count(changed, "switch", "switches")
                            ),
                            None,
                        );
                        self.refresh_switches();
                        self.tools.cosaves = cosave_guard::scan_cosave_vault(&mods_dir);
                    }
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }

        if browse_import {
            if let Some(path) = self
                .platform
                .pick_any_file("Choose MO2 modlist.txt or fablex_load_order.json")
            {
                self.tools.import_path_input = path.display().to_string();
                preview_import_click = true;
            }
        }
        if preview_import_click {
            let path = PathBuf::from(self.tools.import_path_input.trim());
            match importer::preview_import(&mods_dir, &path) {
                Ok(prev) => self.tools.import_preview = Some(prev),
                Err(err) => self.push_toast(true, err, None),
            }
        }
        if apply_import_click {
            if let Some(prev) = self.tools.import_preview.take() {
                match importer::apply_import(&mods_dir, &prev) {
                    Ok(snap) => {
                        self.last_loadout_undo = Some(("Imported profile".to_owned(), snap));
                        self.push_toast(
                            false,
                            format!(
                                "Imported {} ({} on, {} off). You can undo this under Loadouts.",
                                prev.source_kind,
                                prev.matched_enabled.len(),
                                prev.matched_disabled.len()
                            ),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }

        if let Some(val) = toggle_overlay {
            if let Err(err) =
                f10_bridge::set_runtime_flag(&mods_dir, "ui", "overlay_enabled", val)
            {
                self.push_toast(true, format!("Could not update fablex.toml: {err}"), None);
            }
        }
        if let Some(val) = toggle_recon {
            if let Err(err) = f10_bridge::set_runtime_flag(&mods_dir, "fablex", "recon", val) {
                self.push_toast(true, format!("Could not update fablex.toml: {err}"), None);
            }
        }
        if let Some((mod_id, exclude)) = toggle_f10_mod {
            let mut set = bridge_status.f10_disabled;
            if exclude {
                set.insert(mod_id);
            } else {
                set.remove(&mod_id);
            }
            if let Err(err) = f10_bridge::save_f10_disabled(&mods_dir, &set) {
                self.push_toast(
                    true,
                    format!("Could not save the switches: {err}"),
                    None,
                );
            }
            self.refresh_switches();
        }
        if clear_f10_all {
            if let Err(err) =
                f10_bridge::save_f10_disabled(&mods_dir, &std::collections::BTreeSet::new())
            {
                self.push_toast(
                    true,
                    format!("Could not save the switches: {err}"),
                    None,
                );
            }
            self.refresh_switches();
        }

        if gen_bundle {
            self.request_read(LibraryRead::SupportReport);
        }
        if copy_bundle {
            ui.ctx().copy_text(self.tools.support_bundle_text.clone());
            self.push_toast(
                false,
                "Copied scrubbed support bundle to clipboard.".to_owned(),
                None,
            );
        }
        if export_bundle {
            match support_bundle::export_support_bundle(&mods_dir, &self.tools.support_bundle_text)
            {
                Ok(path) => {
                    self.push_toast(
                        false,
                        format!("Exported support bundle to {}.", path.display()),
                        None,
                    );
                }
                Err(err) => {
                    self.push_toast(
                        true,
                        format!("Could not export support bundle: {err}"),
                        None,
                    );
                }
            }
        }

        if close {
            self.navigate_to_page(tab.section().page());
        }
    }
}
