//! The Tools page and its tabs.

use super::*;

impl ModsApp {
    pub(crate) fn render_tools_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let close = theme::page_header(
            ui,
            p,
            "Mod Manager Tools",
            "Performance self-benchmark, co-save guard, downloads, history, security, mod creator, and Clean Vanilla Restore.",
            "Close tools",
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

        // Apple-style segmented tab strip for all 10 offline tools
        egui::Frame::new()
            .fill(p.bg_input)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(3))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (tab, label) in [
                        (ToolsTab::SaveGuard, "Save Guard"),
                        (ToolsTab::Benchmark, "Performance"),
                        (ToolsTab::Downloads, "Downloads"),
                        (ToolsTab::History, "History"),
                        (ToolsTab::Security, "Security"),
                        (ToolsTab::ModCreator, "Mod Creator"),
                        (ToolsTab::CleanVanilla, "Clean Vanilla"),
                        (ToolsTab::ImportProfile, "MO2 / Vortex Import"),
                        (ToolsTab::RuntimeF10, "Runtime & F10 Bridge"),
                        (ToolsTab::SupportBundle, "Support Bundle"),
                    ] {
                        let active = self.tools.tab == tab;
                        let btn = egui::Button::new(
                            RichText::new(label).size(12.0).strong().color(if active {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }),
                        )
                        .fill(if active {
                            if p.is_dark {
                                p.bg_card_hover
                            } else {
                                p.bg_card
                            }
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(if active {
                            Stroke::new(1.0, p.border_subtle)
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(CornerRadius::same(7));
                        if ui.add(btn).clicked() {
                            self.tools.tab = tab;
                            match tab {
                                ToolsTab::SaveGuard => scan_vault = true,
                                ToolsTab::Benchmark => {
                                    if self.tools.benchmark_report.is_none() {
                                        self.run_performance_benchmark();
                                    }
                                }
                                ToolsTab::Downloads => self.refresh_downloads_shelf(),
                                ToolsTab::History => {
                                    self.history_entries = history::load_history(&mods_dir);
                                }
                                ToolsTab::Security => {
                                    let ordered = self.ordered_mod_entries();
                                    self.tools.security_audits =
                                        power_tools::audit_installed_mods(&ordered);
                                }
                                _ => {}
                            }
                        }
                    }
                });
            });
        ui.add_space(10.0);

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
                        "Inspect FableExt co-saves (.fxcs) to catch missing or disabled mods before loading a save.",
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Scan _cosave_vault").clicked() {
                            scan_vault = true;
                        }
                        let lbl = ui.label("Co-save path");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.tools.cosave_path_input)
                                .desired_width(240.0)
                                .hint_text("Path to .fxcs file"),
                        )
                        .labelled_by(lbl.id);
                        if ui.button("Browse .fxcs…").clicked() {
                            browse_cosave = true;
                        }
                        if ui.button("Inspect co-save").clicked() {
                            inspect_cosave_file_click = true;
                        }
                    });
                    ui.checkbox(
                        &mut self.tools.cosave_disable_extras,
                        "When restoring, also switch off extra mods not referenced by the save",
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
                                        "No co-saves found in FableExtMods/_cosave_vault/. Scan or browse a .fxcs file above.",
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
                                                    "{} disabled, {} missing",
                                                    rep.disabled_count(),
                                                    rep.missing_count()
                                                ),
                                            );
                                        }
                                    });
                                    for m in &rep.mods {
                                        let (tag, col) = match m.status {
                                            SaveModStatus::Ready => ("Ready", p.accent_highlight),
                                            SaveModStatus::Disabled => ("Disabled", p.gold),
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
                                                "Restore save loadout ({})",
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
                                    RichText::new("Clean Vanilla Restore (Safe Unmount)")
                                        .size(16.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                if self.vanilla_unmounted {
                                    theme::badge_pill(
                                        ui,
                                        "Unmounted — Clean Vanilla",
                                        p.gold,
                                        p.gold_soft,
                                    );
                                } else {
                                    theme::badge_pill(
                                        ui,
                                        "Modded setup active",
                                        p.accent_highlight,
                                        p.accent_soft,
                                    );
                                }
                            });
                            ui.add_space(6.0);
                            ui.label(
                                "Safely returns your Fable folder to a guaranteed clean vanilla state (ideal before/after official game patches or verifying game files):",
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "• Parks version.dll → version.dll.fmm-disabled\n• Snapshots mod switches and fablex_load_order.json\n• Clears active load order, Crash Bisector state, and stale _incoming/ staging folders\n• Never deletes your installed mod folders or _config/*.toml settings",
                                )
                                .color(p.text_secondary),
                            );
                            ui.add_space(12.0);
                            if self.vanilla_unmounted {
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
                                    .on_disabled_hover_text(
                                        "Close Fable before re-mounting your modded setup.",
                                    )
                                    .clicked()
                                {
                                    do_remount_modded = true;
                                }
                            } else {
                                let can_unmount = !game_running && !self.in_sample_mode;
                                if ui
                                    .add_enabled(
                                        can_unmount,
                                        egui::Button::new(
                                            RichText::new("Clean Vanilla Restore")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(Color32::from_rgb(164, 58, 52)),
                                    )
                                    .on_disabled_hover_text(if game_running {
                                        "Close Fable before running Clean Vanilla Restore."
                                    } else {
                                        "Not available in sample practice mode."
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
                                "Import enabled switches, load order, and category separators from MO2 (modlist.txt) or Vortex (fablex_load_order.json). Unmanaged mod folders remain read-only.",
                            );
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                let lbl = ui.label("Profile file path");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.tools.import_path_input)
                                        .desired_width(280.0)
                                        .hint_text("Path to modlist.txt or fablex_load_order.json"),
                                )
                                .labelled_by(lbl.id);
                                if ui.button("Browse profile…").clicked() {
                                    browse_import = true;
                                }
                                if ui.button("Preview import").clicked() {
                                    preview_import_click = true;
                                }
                            });
                            if let Some(ref prev) = self.tools.import_preview {
                                ui.add_space(8.0);
                                ui.separator();
                                ui.add_space(6.0);
                                ui.strong(&prev.source_kind);
                                ui.label(format!(
                                    "Matched: {} enabled, {} disabled, {} ordered, {} category separator(s)",
                                    prev.matched_enabled.len(),
                                    prev.matched_disabled.len(),
                                    prev.ordered_mod_ids.len(),
                                    prev.separators.len()
                                ));
                                if !prev.unmatched_entries.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Not installed locally ({}): {}",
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
                                            RichText::new("Apply profile import")
                                                .strong()
                                                .color(Color32::WHITE),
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
                                    RichText::new("LIVE: Fable is running")
                                        .strong()
                                        .color(p.accent_highlight)
                                } else {
                                    RichText::new("IDLE: Game is not running").color(p.text_muted)
                                };
                                ui.label(status_lbl);
                                ui.separator();
                                ui.label(format!(
                                    "Recent log issues: {} error(s), {} warning(s)",
                                    bridge_status.recent_errors, bridge_status.recent_warnings
                                ));
                            });
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(6.0);

                            let mut overlay = bridge_status.overlay_enabled.unwrap_or(false);
                            if ui
                                .checkbox(
                                    &mut overlay,
                                    "Enable DX12 in-game F10 overlay (fablex.toml)",
                                )
                                .changed()
                            {
                                toggle_overlay = Some(overlay);
                            }
                            let mut recon = bridge_status.recon_enabled.unwrap_or(false);
                            if ui
                                .checkbox(
                                    &mut recon,
                                    "Enable Launch-Day Recon logging (fablex.toml)",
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
                                    "F10 Exclusions, same list as the library switches (_config/disabled_mods.toml — {})",
                                    bridge_status.f10_disabled.len()
                                ));
                                if !bridge_status.f10_disabled.is_empty()
                                    && ui.small_button("Clear all F10 exclusions").clicked()
                                {
                                    clear_f10_all = true;
                                }
                            });
                            ui.add_space(4.0);
                            for mod_id in &installed_ids {
                                let mut excluded = bridge_status.f10_disabled.contains(mod_id);
                                if ui
                                    .checkbox(&mut excluded, format!("F10 exclude {mod_id}"))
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
                                "Generate a privacy-scrubbed troubleshooting summary (personal paths replaced with <USER>) for Discord or GitHub bug reports.",
                            );
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Generate support bundle")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    gen_bundle = true;
                                }
                                if ui
                                    .add_enabled(
                                        !self.tools.support_bundle_text.is_empty(),
                                        egui::Button::new("Copy support bundle"),
                                    )
                                    .clicked()
                                {
                                    copy_bundle = true;
                                }
                                if ui
                                    .add_enabled(
                                        !self.tools.support_bundle_text.is_empty(),
                                        egui::Button::new("Export support bundle"),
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
                                        "Click \"Generate support bundle\" to build the report.",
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
                                "Restored save loadout for '{}' ({changed} switch(es) updated; undo available in Loadouts).",
                                rep.file_name
                            ),
                            None,
                        );
                        self.refresh_all();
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
                                "Imported {} ({} enabled, {} disabled). Undo available in Loadouts.",
                                prev.source_kind,
                                prev.matched_enabled.len(),
                                prev.matched_disabled.len()
                            ),
                            None,
                        );
                        self.refresh_all();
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
                    format!("Could not save disabled_mods.toml: {err}"),
                    None,
                );
            }
            self.refresh_all();
        }
        if clear_f10_all {
            if let Err(err) =
                f10_bridge::save_f10_disabled(&mods_dir, &std::collections::BTreeSet::new())
            {
                self.push_toast(
                    true,
                    format!("Could not clear disabled_mods.toml: {err}"),
                    None,
                );
            }
            self.refresh_all();
        }

        if gen_bundle {
            self.tools.support_bundle_text = support_bundle::generate_support_bundle(
                self.game_dir.as_deref(),
                self.mods_dir.as_deref(),
                &self.id_table_status,
                &self.game_update_status,
                self.conflict_report.all_conflicts.len(),
            );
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
            self.active_page = ActivePage::Mods;
        }
    }
}
