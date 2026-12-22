//! Install preview and remove confirmation dialogs.

use super::*;

impl ModsApp {
    /// Drops the mod waiting for confirmation and moves on to the next one.
    pub(super) fn cancel_install_plan(&mut self) {
        // Dropping the plan deletes its unpacked files.
        self.release_library_files();
        self.active_install_plan = None;
        self.active_install_diffs.clear();
        self.advance_install_queue();
    }

    pub(super) fn render_install_confirm_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.active_install_plan.is_none() {
            return;
        }
        let mut do_confirm = false;
        let mut do_cancel = false;

        egui::Window::new("Install this mod?")
            .collapsible(false)
            .resizable(true)
            .default_width(480.0)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let mut blocked_unmanaged = false;
                let mut links_ok = true;
                let Some(ref plan) = self.active_install_plan else {
                    return;
                };
                theme::dialog_body(ui, |ui| {
                    ui.label(
                        RichText::new(format!("From: {}", plan.source_path().display()))
                            .size(12.0)
                            .color(p.text_muted),
                    );
                    ui.separator();

                    match &plan.payload {
                        PlannedPayload::IdTable(id) => {
                            ui.label(format!(
                                "Game support data ({}) v{}: {} entries, {} known game version(s)",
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
                                    ui.label("Access:");
                                    render_trust_badge(ui, p, item.trust_level);
                                });
                                if item.has_native_files {
                                    ui.colored_label(p.gold, "Contains a DLL");
                                }
                                if item.already_installed && !item.existing_has_marker {
                                    blocked_unmanaged = true;
                                    ui.colored_label(
                                        p.coral,
                                        "This mod is already here, but it was not installed by this app. Update it where you installed it, or remove it first.",
                                    );
                                }

                                links_ok &=
                                    self.source_links.install_field(ui, p, idx, &item.manifest.name);

                                if let Some(Some(diff)) = self.active_install_diffs.get(idx) {
                                    if !diff.is_empty() {
                                        egui::Frame::new()
                                            .fill(p.bg_card)
                                            .stroke(Stroke::new(1.0, p.border_subtle))
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::same(8))
                                            .show(ui, |ui| {
                                                ui.strong("What changes");
                                                ui.label(format!(
                                                    "{} file(s) added, {} changed, {} removed",
                                                    diff.added_files.len(),
                                                    diff.modified_files.len(),
                                                    diff.removed_files.len()
                                                ));
                                                if !diff.changed_native_files.is_empty() {
                                                    ui.colored_label(
                                                        p.coral,
                                                        format!(
                                                            "Changed DLLs: {}",
                                                            diff.changed_native_files.join(", ")
                                                        ),
                                                    );
                                                }
                                                if !diff.new_config_keys.is_empty() {
                                                    ui.colored_label(
                                                        p.accent_highlight,
                                                        format!(
                                                            "New settings: {}",
                                                            diff.new_config_keys.join(", ")
                                                        ),
                                                    );
                                                }
                                                if !diff.added_dependencies.is_empty() {
                                                    ui.colored_label(
                                                        p.gold,
                                                        format!(
                                                            "Also needs: {}",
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
                                    "No problems found.",
                                );
                            } else {
                                ui.colored_label(
                                    p.gold,
                                    format!("{errs} problem(s), {warns} warning(s):"),
                                );
                                for d in check_report
                                    .diagnostics
                                    .iter()
                                    .filter(|d| d.severity != Severity::Info)
                                    .take(8)
                                {
                                    let code = d.code.as_str();
                                    let title = codes::lookup(code).map_or("", |h| h.title);
                                    ui.label(format!("• {title}: {} ({code})", d.what));
                                }
                            }
                        }
                    }

                });
                theme::dialog_footer(ui, |ui| {
                    // Nobody has to scroll to reach the button, so what matters most is next to it.
                    render_install_warnings(ui, p, &plan.payload);
                    ui.horizontal(|ui| {
                        if theme::primary_button(
                            ui,
                            p,
                            None,
                            "Install",
                            !blocked_unmanaged && links_ok,
                            "See the message above.",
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
            self.cancel_install_plan();
        } else if do_confirm {
            self.active_install_diffs.clear();
            if let Some(mut plan) = self.active_install_plan.take() {
                self.source_links.finish_install(&mut plan.payload);
                self.release_library_files();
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
                            format!("Game support data v{table_version} installed ({id_count} entries)."),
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

        egui::Window::new("Remove this mod?")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    ui.label(format!(
                        "Move '{name}' ({mod_id}) to the Recycle Bin?\nIts settings are kept."
                    ));
                });
                theme::dialog_footer(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Move to Recycle Bin")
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
            self.pending_remove = None;
        } else if do_confirm {
            self.pending_remove = None;
            if let Some(ref mods_dir) = self.mods_dir.clone() {
                self.release_library_files();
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
                                    "Moved '{mod_id}' to the Recycle Bin. Its settings are kept."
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

/// What the player must have seen before installing, however long the details are.
fn render_install_warnings(ui: &mut Ui, p: &Palette, payload: &PlannedPayload) {
    let PlannedPayload::Mods { mods, check_report } = payload else {
        return;
    };
    let native = mods.iter().filter(|m| m.has_native_files).count();
    if native > 0 {
        ui.colored_label(
            p.gold,
            match (native, mods.len()) {
                (1, 1) => "This mod contains a DLL. It can do anything on your PC that the game can. Install it only if you trust the author.".to_owned(),
                (_, all) => format!("DLL files are in {native} of these {all} mods. They can do anything on your PC that the game can. Install them only if you trust the authors."),
            },
        );
    }
    let blocked: Vec<&str> = mods
        .iter()
        .filter(|m| m.already_installed && !m.existing_has_marker)
        .map(|m| m.manifest.name.as_str())
        .collect();
    if let [first, rest @ ..] = blocked.as_slice() {
        let more = if rest.is_empty() {
            String::new()
        } else {
            format!(" and {} more", rest.len())
        };
        ui.colored_label(
            p.coral,
            format!("Can't install: '{first}'{more} was not installed by this app."),
        );
    }
    let errors = check_report.summary.errors;
    if errors > 0 {
        ui.colored_label(
            p.gold,
            format!("The check found {errors} problem(s). They are listed above."),
        );
    }
}
