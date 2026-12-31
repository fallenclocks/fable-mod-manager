//! Install preview and remove confirmation dialogs.

use crate::theme::Weight as _;
use crate::wording::count;
use fablex_install::InstallError;
use fablex_scene::Diagnostic;

use super::*;

impl ModsApp {
    /// Drops the mod waiting for confirmation and moves on to the next one.
    pub(super) fn cancel_install_plan(&mut self) {
        // Dropping the plan deletes its unpacked files.
        self.release_library_files();
        self.active_install_plan = None;
        self.install_options = None;
        self.active_install_diffs.clear();
        self.advance_install_queue();
    }

    pub(super) fn render_install_confirm_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.active_install_plan.is_none() {
            return;
        }
        let mut do_confirm = false;
        let mut do_cancel = false;
        let mut change_options = false;
        // Names of the mods in the library and of the new ones.
        let mut known: BTreeMap<String, String> = self
            .report
            .iter()
            .flat_map(|r| &r.mods)
            .map(|m| (m.mod_id.clone(), m.name.clone()))
            .collect();
        if let Some(PlannedPayload::Mods { mods, .. }) =
            self.active_install_plan.as_ref().map(|plan| &plan.payload)
        {
            known.extend(mods.iter().map(|m| (m.manifest.mod_id.clone(), m.manifest.name.clone())));
        }
        let name = |id: &str| known.get(id).cloned().unwrap_or_else(|| id.to_owned());

        theme::dialog("Install this mod?", 480.0)
            .resizable(true)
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
                    install_options_dialog::render_picked(ui, p, self.install_options.as_ref());
                    ui.separator();

                    match &plan.payload {
                        PlannedPayload::IdTable(id) => {
                            ui.label(format!(
                                "Game support data ({}) v{}: {}, {}",
                                id.game,
                                id.table_version,
                                count(id.id_count, "entry", "entries"),
                                count(id.build_count, "known game version", "known game versions")
                            ));
                            ui.label(format!("Installs to: {}", id.target_file.display()));
                        }
                        PlannedPayload::Mods { mods, check_report, existing_problems } => {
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
                                    .semibold(),
                                );
                                ui.label(ver_line);
                                ui.horizontal(|ui| {
                                    ui.label("Access:");
                                    render_trust_badge(ui, p, item.trust_level);
                                });
                                render_program_files(ui, p, &item.program_files);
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
                                                theme::stressed(ui, "What changes");
                                                ui.label(format!(
                                                    "{} added, {} changed, {} removed",
                                                    count(diff.added_files.len(), "file", "files"),
                                                    diff.modified_files.len(),
                                                    diff.removed_files.len()
                                                ));
                                                if !diff.changed_native_files.is_empty() {
                                                    ui.colored_label(
                                                        p.coral,
                                                        format!(
                                                            "Changed program files: {}",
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
                            let (old_errs, old_warns) = count_problems(existing_problems);
                            if errs == 0 && warns == 0 {
                                ui.colored_label(
                                    p.accent_highlight,
                                    if old_errs + old_warns == 0 {
                                        "No problems found."
                                    } else {
                                        "No new problems found."
                                    },
                                );
                            } else {
                                ui.colored_label(
                                    p.gold,
                                    format!("{}:", problem_counts(errs, warns)),
                                );
                                list_problems(ui, &check_report.diagnostics, &name);
                            }
                            if old_errs + old_warns > 0 {
                                egui::CollapsingHeader::new(format!(
                                    "Already in your library: {}",
                                    problem_counts(old_errs, old_warns)
                                ))
                                .id_salt(("existing_problems", plan.source_path()))
                                .show(ui, |ui| list_problems(ui, existing_problems, &name));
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
                        change_options =
                            self.install_options.is_some() && ui.button("Change options").clicked();
                        if ui.button("Cancel").clicked() {
                            do_cancel = true;
                        }
                    });
                });
            });

        if do_cancel {
            self.cancel_install_plan();
        } else if change_options {
            self.change_install_options();
        } else if do_confirm {
            self.install_confirmed_plan();
        }
    }

    /// Installs what the player has just agreed to.
    pub(super) fn install_confirmed_plan(&mut self) {
        self.active_install_diffs.clear();
        self.install_options = None;
        if let Some(mut plan) = self.active_install_plan.take() {
            self.source_links.finish_install(&mut plan.payload);
            let label = match &plan.payload {
                PlannedPayload::Mods { mods, .. } => match mods.as_slice() {
                    [only] => format!("Installing {}…", only.manifest.name),
                    all => format!("Installing {} mods…", all.len()),
                },
                PlannedPayload::IdTable(_) => "Installing game support data…".to_owned(),
            };
            let read = self.library_reader();
            let Some(mods_dir) = self.mods_dir.clone() else {
                return;
            };
            self.write_library(label, move || {
                let result = commit_install(plan, CommitOptions::default());
                let first = match &result {
                    Ok(InstallOutcome::Mods(mods)) => mods.first().map(|m| m.mod_id.clone()),
                    _ => None,
                };
                let (is_error, message) = describe_install(&mods_dir, result);
                let read = read();
                Box::new(move |app| {
                    app.push_toast(is_error, message, None);
                    app.kept_copies.rescan();
                    app.show_changed_library(read);
                    if let Some(mod_id) = first {
                        // Unsaved settings of the mod before wait, as with a click on the list.
                        app.select_mod(mod_id.clone(), None);
                        app.scroll_to_mod = Some(mod_id);
                    }
                    app.advance_install_queue();
                })
            });
        }
    }

    pub(super) fn render_remove_confirm_modal(&mut self, ctx: &egui::Context, _p: &Palette) {
        let Some((mod_id, name)) = self.pending_remove.clone() else {
            return;
        };
        let mut do_confirm = false;
        let mut do_cancel = false;

        theme::dialog("Remove this mod?", 420.0)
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
                                        .semibold()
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
                let (mods_dir, read) = (mods_dir.clone(), self.library_reader());
                self.write_library(format!("Removing {name}…"), move || {
                    let result = remove_mod(&mods_dir, &mod_id, false).map(|removed| {
                        let (event, toast) = match &removed.warning {
                            Some(warning) => {
                                let text = format!("Removed '{mod_id}'. {warning}");
                                (text.clone(), text)
                            }
                            None => (
                                format!("Removed '{mod_id}' to Recycle Bin"),
                                format!(
                                    "Moved '{mod_id}' to the Recycle Bin. Its settings are kept."
                                ),
                            ),
                        };
                        history::record_event(&mods_dir, HistoryKind::Remove, event);
                        (removed.warning.is_some(), toast, read())
                    });
                    Box::new(move |app| match result {
                        Ok((is_warning, toast, read)) => {
                            app.push_toast(is_warning, toast, None);
                            app.kept_copies.rescan();
                            app.show_changed_library(read);
                        }
                        Err(err) => app.push_toast(true, err.to_string(), None),
                    })
                });
            }
        }
    }
}

/// Records an install that has ended and says how it went (`true` for a problem).
pub(super) fn describe_install(
    mods_dir: &Path,
    result: Result<InstallOutcome, InstallError>,
) -> (bool, String) {
    let warnings = result
        .as_ref()
        .map_or_else(|_| String::new(), |o| o.warnings().join(" "));
    match result {
        Ok(InstallOutcome::Mods(mods)) => {
            let summary: Vec<String> = mods
                .iter()
                .map(|r| match &r.replaced_version {
                    Some(old) => format!("{} updated v{old} -> v{}", r.name, r.version),
                    None => format!("{} v{} installed", r.name, r.version),
                })
                .collect();
            let joined = summary.join("; ");
            history::record_event(mods_dir, HistoryKind::Install, joined.clone());
            if warnings.is_empty() {
                (false, joined)
            } else {
                (true, format!("{joined}. {warnings}"))
            }
        }
        Ok(InstallOutcome::IdTable {
            table_version,
            id_count,
            ..
        }) => (
            false,
            format!("Game support data v{table_version} installed ({id_count} entries)."),
        ),
        Err(err) => (true, err.to_string()),
    }
}

/// Number of errors and of warnings.
fn count_problems(diagnostics: &[Diagnostic]) -> (usize, usize) {
    let count = |severity| diagnostics.iter().filter(|d| d.severity == severity).count();
    (count(Severity::Error), count(Severity::Warning))
}

/// "2 problems, 1 warning", without the one there is none of.
fn problem_counts(errors: usize, warnings: usize) -> String {
    let errs = (errors > 0).then(|| count(errors, "problem", "problems"));
    let warns = (warnings > 0).then(|| count(warnings, "warning", "warnings"));
    errs.into_iter().chain(warns).collect::<Vec<_>>().join(", ")
}

pub(super) fn list_problems(ui: &mut Ui, diagnostics: &[Diagnostic], name: &dyn Fn(&str) -> String) {
    const SHOWN: usize = 8;
    let problems = || diagnostics.iter().filter(|d| d.severity != Severity::Info);
    for d in problems().take(SHOWN) {
        let code = d.code.as_str();
        let said = wording::problem(code, &d.what, &d.why, name);
        ui.label(format!("• {} {}", said.text, said.fix))
            .on_hover_text(format!("{}\n{} ({code})", d.what, d.why));
    }
    let more = problems().count().saturating_sub(SHOWN);
    if more > 0 {
        ui.label(format!("and {more} more"));
    }
}

/// What the player must have seen before installing, however long the details are.
fn render_install_warnings(ui: &mut Ui, p: &Palette, payload: &PlannedPayload) {
    let PlannedPayload::Mods { mods, check_report, .. } = payload else {
        return;
    };
    let native = mods.iter().filter(|m| m.has_native_files).count();
    if native > 0 {
        ui.colored_label(
            p.gold,
            match (native, mods.len()) {
                (1, 1) => "This mod contains a DLL that FableExt loads. It can do anything on your PC that the game can. Install it only if you trust the author.".to_owned(),
                (_, all) => format!("{native} of these {all} mods contain DLLs that FableExt loads. They can do anything on your PC that the game can. Install them only if you trust the authors."),
            },
        );
    }
    let idle = mods
        .iter()
        .filter(|m| !m.has_native_files && !m.program_files.is_empty())
        .count();
    if idle > 0 {
        ui.colored_label(
            p.gold,
            match (idle, mods.len()) {
                (1, 1) => "This mod contains program files that FableExt does not normally load. They can still do harm if something starts them. Install it only if you trust the author.".to_owned(),
                (_, all) => format!("{idle} of these {all} mods contain program files that FableExt does not normally load. They can still do harm if something starts them. Install them only if you trust the authors."),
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
            match errors {
                1 => "The check found 1 problem. It is listed above.".to_owned(),
                n => format!("The check found {n} problems. They are listed above."),
            },
        );
    }
}
