//! Install preview and remove confirmation dialogs.

use super::*;

impl ModsApp {
    pub(super) fn render_install_confirm_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.active_install_plan.is_none() {
            return;
        }
        let mut do_confirm = false;
        let mut do_cancel = false;

        egui::Window::new("Install this mod?")
            .collapsible(false)
            .resizable(true)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let Some(ref plan) = self.active_install_plan else {
                    return;
                };
                ui.label(
                    RichText::new(format!("Source: {}", plan.source_path().display()))
                        .size(12.0)
                        .color(p.text_muted),
                );
                ui.separator();

                let mut blocked_unmanaged = false;
                let mut links_ok = true;
                match &plan.payload {
                    PlannedPayload::IdTable(id) => {
                        ui.label(format!(
                            "Address-library ID table ({}) v{}: {} IDs, {} known build(s)",
                            id.game, id.table_version, id.id_count, id.build_count
                        ));
                        ui.label(format!("Installs to: {}", id.target_file.display()));
                    }
                    PlannedPayload::Mods { mods, check_report } => {
                        for (idx, item) in mods.iter().enumerate() {
                            let ver_line = match (&item.existing_version, item.already_installed) {
                                (Some(old), _) => {
                                    format!("Update: v{old} -> v{}", item.manifest.version)
                                }
                                (None, true) => {
                                    format!("Replace existing folder -> v{}", item.manifest.version)
                                }
                                (None, false) => format!("Version: v{}", item.manifest.version),
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{} ({})",
                                    item.manifest.name, item.manifest.mod_id
                                ))
                                .strong(),
                            );
                            ui.label(ver_line);
                            ui.horizontal(|ui| {
                                ui.label("Trust:");
                                render_trust_badge(ui, p, item.trust_level);
                            });
                            if item.has_native_files {
                                ui.colored_label(
                                    p.gold,
                                    "Warning: contains native code (plugins/). Native DLLs run with the same OS access as the game.",
                                );
                            }
                            if item.already_installed && !item.existing_has_marker {
                                blocked_unmanaged = true;
                                ui.colored_label(
                                    p.coral,
                                    "Cannot replace: the existing folder was not installed by FableExt's built-in installer (no .fablex-install.json). Manage it where you installed it, or remove it first.",
                                );
                            }

                            links_ok &= self.source_links.install_field(
                                ui,
                                p,
                                idx,
                                &item.manifest.name,
                            );

                            if let Some(Some(diff)) = self.active_install_diffs.get(idx) {
                                if !diff.is_empty() {
                                    egui::Frame::new()
                                        .fill(p.bg_card)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.strong("Dry-run update diff");
                                            ui.label(format!(
                                                "+{} added, ~{} modified, -{} removed file(s)",
                                                diff.added_files.len(),
                                                diff.modified_files.len(),
                                                diff.removed_files.len()
                                            ));
                                            if !diff.changed_native_files.is_empty() {
                                                ui.colored_label(
                                                    p.coral,
                                                    format!(
                                                        "Changed native binaries: {}",
                                                        diff.changed_native_files.join(", ")
                                                    ),
                                                );
                                            }
                                            if !diff.new_config_keys.is_empty() {
                                                ui.colored_label(
                                                    p.accent_highlight,
                                                    format!(
                                                        "New config keys: {}",
                                                        diff.new_config_keys.join(", ")
                                                    ),
                                                );
                                            }
                                            if !diff.added_dependencies.is_empty() {
                                                ui.colored_label(
                                                    p.gold,
                                                    format!(
                                                        "New dependencies: {}",
                                                        diff.added_dependencies.join(", ")
                                                    ),
                                                );
                                            }
                                        });
                                }
                            }
                            ui.add_space(4.0);
                        }

                        ui.separator();
                        let errs = check_report.summary.errors;
                        let warns = check_report.summary.warnings;
                        if errs == 0 && warns == 0 {
                            ui.colored_label(
                                p.accent_highlight,
                                "Check: OK — no conflicts or missing requirements.",
                            );
                        } else {
                            ui.colored_label(
                                p.gold,
                                format!("Check: {errs} problem(s), {warns} warning(s):"),
                            );
                            for d in check_report
                                .diagnostics
                                .iter()
                                .filter(|d| d.severity != Severity::Info)
                                .take(8)
                            {
                                let code = d.code.as_str();
                                let title = codes::lookup(code).map_or("", |h| h.title);
                                ui.label(format!("• {code}: {title} — {}", d.what));
                            }
                        }
                    }
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !blocked_unmanaged && links_ok,
                            egui::Button::new(
                                RichText::new("Confirm install")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(p.accent),
                        )
                        .clicked()
                    {
                        do_confirm = true;
                    }
                    if ui.button("Cancel install").clicked() {
                        do_cancel = true;
                    }
                });
            });

        if do_cancel {
            self.active_install_plan = None;
            self.active_install_diffs.clear();
            self.advance_install_queue();
        } else if do_confirm {
            self.active_install_diffs.clear();
            if let Some(mut plan) = self.active_install_plan.take() {
                self.source_links.finish_install(&mut plan.payload);
                let result = commit_install(plan, CommitOptions::default());
                let warnings = result
                    .as_ref()
                    .map_or_else(|_| String::new(), |o| o.warnings().join(" "));
                match result {
                    Ok(InstallOutcome::Mods(recs)) => {
                        let summary: Vec<String> = recs
                            .iter()
                            .map(|r| match &r.replaced_version {
                                Some(old) => {
                                    format!("{} updated v{old} -> v{}", r.name, r.version)
                                }
                                None => format!("{} v{} installed", r.name, r.version),
                            })
                            .collect();
                        let joined = summary.join("; ");
                        if let Some(ref mods_dir) = self.mods_dir {
                            history::record_event(mods_dir, HistoryKind::Install, joined.clone());
                        }
                        if warnings.is_empty() {
                            self.push_toast(false, joined, None);
                        } else {
                            self.push_toast(true, format!("{joined}. {warnings}"), None);
                        }
                    }
                    Ok(InstallOutcome::IdTable {
                        table_version,
                        id_count,
                        ..
                    }) => {
                        self.push_toast(
                            false,
                            format!("Installed ID table v{table_version} ({id_count} IDs)."),
                            None,
                        );
                    }
                    Err(err) => {
                        self.push_toast(true, err.to_string(), None);
                    }
                }
                self.kept_copies.rescan();
                self.refresh_all();
                self.advance_install_queue();
            }
        }
    }

    pub(super) fn render_remove_confirm_modal(&mut self, ctx: &egui::Context, _p: &Palette) {
        let Some((mod_id, name)) = self.pending_remove.clone() else {
            return;
        };
        let mut do_confirm = false;
        let mut do_cancel = false;

        egui::Window::new("Confirm removal")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!(
                    "Move '{name}' ({mod_id}) to the Recycle Bin?\nYour mod settings in _config/{mod_id}.toml will be kept."
                ));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirm remove")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(168, 52, 56)),
                        )
                        .clicked()
                    {
                        do_confirm = true;
                    }
                    if ui.button("Cancel remove").clicked() {
                        do_cancel = true;
                    }
                });
            });

        if do_cancel {
            self.pending_remove = None;
        } else if do_confirm {
            self.pending_remove = None;
            if let Some(ref mods_dir) = self.mods_dir.clone() {
                match remove_mod(mods_dir, &mod_id, false) {
                    Ok(removed) => {
                        let is_warning = removed.warning.is_some();
                        let (event, toast) = match removed.warning {
                            Some(warning) => (
                                format!("Removed '{mod_id}'. {warning}"),
                                format!("Removed '{mod_id}'. {warning}"),
                            ),
                            None => (
                                format!("Removed '{mod_id}' to Recycle Bin"),
                                format!(
                                    "Moved '{mod_id}' to the Recycle Bin (settings in _config/{mod_id}.toml kept)."
                                ),
                            ),
                        };
                        history::record_event(mods_dir, HistoryKind::Remove, event);
                        self.push_toast(is_warning, toast, None);
                        self.kept_copies.rescan();
                        self.refresh_all();
                    }
                    Err(err) => {
                        self.push_toast(true, err.to_string(), None);
                    }
                }
            }
        }
    }
}
