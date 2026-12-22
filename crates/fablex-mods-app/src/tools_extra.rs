//! Extended Offline Power Tools UI panels & overlay modals for [`crate::app::ModsApp`]:
//! - Downloads Shelf & Local Archive Scanner (`render_tools_downloads_tab`)
//! - Change History & Time Machine (`render_tools_history_tab`)
//! - Security & Mod Integrity Auditor (`render_tools_security_tab`)
//! - Mod Scaffolding & Packaging Wizard (`render_tools_mod_creator_tab`)
//! - Save Snapshot & Backup Manager section (`render_save_snapshots_section`)
//! - Color-coded Conflict Diff Viewer modal (`render_diff_viewer_modal`)
//! - Read-only Text/Script File Preview modal (`render_file_preview_modal`)
//! - `?` Keyboard Shortcuts overlay (`render_shortcuts_overlay_modal`)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui};
use fablex_scene::ModTrustLevel;

use crate::app::{render_trust_badge, ActivePage, ModsApp};
use crate::benchmark;
use crate::diff_view::DiffLineKind;
use crate::history;
use crate::inspector::InspectorTab;
use crate::mod_insights::format_bytes;
use crate::power_tools::{self, DownloadStatus, ScaffoldModRequest};
use crate::theme::{self, Palette};

impl ModsApp {
    pub(crate) fn refresh_downloads_shelf(&mut self) {
        let Some(ref mods_dir) = self.mods_dir else {
            self.tools.scanned_downloads.clear();
            return;
        };
        let scan_dir = if self.tools.downloads_scan_path.trim().is_empty() {
            mods_dir.join(power_tools::DOWNLOADS_REL_DIR)
        } else {
            PathBuf::from(self.tools.downloads_scan_path.trim())
        };
        let installed: BTreeMap<String, String> = self
            .report
            .as_ref()
            .map(|r| {
                r.mods
                    .iter()
                    .map(|m| (m.mod_id.clone(), m.version.clone()))
                    .collect()
            })
            .unwrap_or_default();
        self.tools.scanned_downloads = power_tools::scan_downloads_dir(&scan_dir, &installed);
    }

    pub(crate) fn render_save_snapshots_section(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods_dir: &Path,
    ) {
        let mut create_snap = false;
        let mut restore_path: Option<PathBuf> = None;

        ui.add_space(10.0);
        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Copies of your saves")
                        .size(14.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Make a copy before you try new mods, and go back to it if something breaks.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Name");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.save_snapshot_name)
                            .desired_width(210.0)
                            .hint_text("e.g. Before Combat Overhaul"),
                    )
                    .labelled_by(lbl.id);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Make a copy")
                                    .strong()
                                    .color(p.on_accent),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        create_snap = true;
                    }
                });

                if !self.tools.save_snapshots.is_empty() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    for snap in &self.tools.save_snapshots {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&snap.file_name)
                                    .monospace()
                                    .strong()
                                    .color(p.text_primary),
                            );
                            theme::badge_pill(
                                ui,
                                &format!(
                                    "{} file(s) · {}",
                                    snap.file_count,
                                    format_bytes(snap.size_bytes)
                                ),
                                p.text_secondary,
                                p.bg_input,
                            );
                            if ui
                                .small_button(format!("Restore {}", snap.file_name))
                                .clicked()
                            {
                                restore_path = Some(snap.path.clone());
                            }
                        });
                        ui.add_space(3.0);
                    }
                }
            });

        if create_snap {
            match power_tools::create_save_snapshot(mods_dir, &self.tools.save_snapshot_name, None)
            {
                Ok(path) => {
                    self.tools.save_snapshot_name.clear();
                    self.tools.save_snapshots = power_tools::list_save_snapshots(mods_dir);
                    self.push_toast(
                        false,
                        format!("Copy saved to {}.", path.display()),
                        None,
                    );
                }
                Err(err) => self.push_toast(true, err, None),
            }
        }
        if let Some(zip_path) = restore_path {
            match power_tools::restore_save_snapshot(mods_dir, &zip_path) {
                Ok(n) => {
                    self.tools.cosaves = crate::cosave_guard::scan_cosave_vault(mods_dir);
                    self.push_toast(
                        false,
                        format!("Restored {n} save file(s)."),
                        None,
                    );
                }
                Err(err) => self.push_toast(true, format!("Restore failed: {err}"), None),
            }
        }
    }

    pub(crate) fn render_tools_downloads_tab(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods_dir: &Path,
    ) {
        let game_running = self.is_game_running();
        let mut do_scan = false;
        let mut browse_dir = false;
        let mut install_single: Option<PathBuf> = None;
        let mut batch_install_all = false;
        let mut open_shelf = false;

        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Downloaded mods")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Find mod zips in a folder on this PC. Nothing is downloaded.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Downloads folder");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.downloads_scan_path)
                            .desired_width(280.0)
                            .hint_text("Leave blank for FableExtMods/_downloads/"),
                    )
                    .labelled_by(lbl.id);
                    if ui.button("Browse folder…").clicked() {
                        browse_dir = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Find mods")
                                    .strong()
                                    .color(p.on_accent),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        do_scan = true;
                    }
                    if ui.button("Open folder").clicked() {
                        open_shelf = true;
                    }
                });

                let actionable_count = self
                    .tools
                    .scanned_downloads
                    .iter()
                    .filter(|a| {
                        matches!(
                            a.status,
                            DownloadStatus::New | DownloadStatus::UpdateAvailable { .. }
                        )
                    })
                    .count();
                if actionable_count > 0 {
                    ui.add_space(6.0);
                    if ui
                        .add_enabled(
                            !game_running,
                            egui::Button::new(
                                RichText::new(format!(
                                    "Install {actionable_count} new or updated mod(s)"
                                ))
                                .strong()
                                .color(p.accent_highlight),
                            )
                            .fill(p.accent_soft)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        batch_install_all = true;
                    }
                }
            });

        ui.add_space(8.0);
        if self.tools.scanned_downloads.is_empty() {
            theme::card_frame(p, false, 11)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            "No mod zips found here. Choose another folder and press Find mods.",
                        )
                        .color(p.text_muted),
                    );
                });
        } else {
            for item in &self.tools.scanned_downloads {
                theme::card_frame(p, false, 11)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&item.name)
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(format!("v{} · {}", item.version, item.mod_id))
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                            match &item.status {
                                DownloadStatus::New => {
                                    theme::badge_pill(ui, "New", p.accent_highlight, p.accent_soft);
                                }
                                DownloadStatus::UpdateAvailable { installed_version } => {
                                    theme::badge_pill(
                                        ui,
                                        &format!("Update (installed v{installed_version})"),
                                        p.gold,
                                        p.gold_soft,
                                    );
                                }
                                DownloadStatus::InstalledSame => {
                                    theme::badge_pill(
                                        ui,
                                        "Installed",
                                        p.text_secondary,
                                        p.bg_input,
                                    );
                                }
                                DownloadStatus::OlderVersion { installed_version } => {
                                    theme::badge_pill(
                                        ui,
                                        &format!("Older (installed v{installed_version})"),
                                        p.text_muted,
                                        p.bg_input,
                                    );
                                }
                            }
                            ui.label(
                                RichText::new(format_bytes(item.size_bytes))
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                            let action_lbl = match item.status {
                                DownloadStatus::New => format!("Install {}", item.mod_id),
                                DownloadStatus::UpdateAvailable { .. } => {
                                    format!("Update {}", item.mod_id)
                                }
                                _ => format!("Reinstall {}", item.mod_id),
                            };
                            if ui
                                .add_enabled(!game_running, egui::Button::new(action_lbl))
                                .clicked()
                            {
                                install_single = Some(item.archive_path.clone());
                            }
                        });
                    });
                ui.add_space(5.0);
            }
        }

        if browse_dir {
            if let Some(dir) = self.platform.pick_mod_folder() {
                self.tools.downloads_scan_path = dir.display().to_string();
                do_scan = true;
            }
        }
        if open_shelf {
            let dir = mods_dir.join(power_tools::DOWNLOADS_REL_DIR);
            let _ = std::fs::create_dir_all(&dir);
            if let Err(err) = self.platform.open_local_path(&dir) {
                self.push_toast(true, err, None);
            }
        }
        if do_scan {
            self.refresh_downloads_shelf();
        }
        if let Some(path) = install_single {
            self.queue_install_path(path);
        }
        if batch_install_all {
            let paths: Vec<PathBuf> = self
                .tools
                .scanned_downloads
                .iter()
                .filter(|a| {
                    matches!(
                        a.status,
                        DownloadStatus::New | DownloadStatus::UpdateAvailable { .. }
                    )
                })
                .map(|a| a.archive_path.clone())
                .collect();
            for path in paths {
                self.queue_install_path(path);
            }
        }
    }

    pub(crate) fn render_tools_history_tab(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods_dir: &Path,
    ) {
        let mut rollback_idx: Option<usize> = None;
        let mut do_clear = false;

        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("What changed")
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    theme::badge_pill(
                        ui,
                        &format!("{} event(s)", self.history_entries.len()),
                        p.accent_highlight,
                        p.accent_soft,
                    );
                    if !self.history_entries.is_empty() && ui.small_button("Clear history").clicked()
                    {
                        do_clear = true;
                    }
                });
                ui.label(
                    RichText::new(
                        "Switches, order, installs, settings and game starts. The list stays on this PC.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
            });

        ui.add_space(8.0);
        if self.history_entries.is_empty() {
            theme::card_frame(p, false, 11)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            "Nothing yet. Changes you make appear here.",
                        )
                        .color(p.text_muted),
                    );
                });
        } else {
            for (idx, item) in self.history_entries.iter().take(60).enumerate() {
                theme::card_frame(p, false, 10)
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            theme::badge_pill(
                                ui,
                                item.kind.label(),
                                p.accent_highlight,
                                p.accent_soft,
                            );
                            ui.label(
                                RichText::new(&item.timestamp)
                                    .size(12.0)
                                    .monospace()
                                    .color(p.text_muted),
                            );
                            ui.label(
                                RichText::new(&item.summary)
                                    .size(12.5)
                                    .color(p.text_primary),
                            );
                            if item.snapshot_off.is_some()
                                && ui
                                    .small_button(format!("Go back to #{idx}"))
                                    .on_hover_text(
                                        "Restores mod switches and load order from that moment",
                                    )
                                    .clicked()
                            {
                                rollback_idx = Some(idx);
                            }
                        });
                    });
                ui.add_space(4.0);
            }
        }

        if let Some(idx) = rollback_idx {
            if let Some(entry) = self.history_entries.get(idx).cloned() {
                match history::rollback_to_entry(mods_dir, self.game_dir.as_deref(), &entry) {
                    Ok(()) => {
                        self.push_toast(
                            false,
                            format!("Went back to your setup from {}.", entry.timestamp),
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => self.push_toast(true, format!("Could not go back: {err}"), None),
                }
            }
        }
        if do_clear {
            if let Err(err) = history::clear_history(mods_dir) {
                self.push_toast(true, err, None);
            } else {
                self.history_entries.clear();
                self.push_toast(false, "Cleared local change history.".to_owned(), None);
            }
        }
    }

    pub(crate) fn render_tools_security_tab(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods_dir: &Path,
    ) {
        let entries = self.ordered_mod_entries();
        let mut do_audit = false;
        let mut do_record = false;
        let mut do_verify = false;

        if self.tools.security_audits.is_empty() && !entries.is_empty() {
            self.tools.security_audits = power_tools::audit_installed_mods(&entries);
        }

        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Check mod files")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Remember how your mod files look now, and check later whether any were changed.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Remember current files")
                                    .strong()
                                    .color(p.on_accent),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        do_record = true;
                    }
                    if ui.button("Check for changes").clicked() {
                        do_verify = true;
                    }
                    if ui.button("Scan again").clicked() {
                        do_audit = true;
                    }
                });

                if let Some(ref rep) = self.tools.integrity_report {
                    ui.add_space(8.0);
                    let (col, bg, title) = if rep.is_clean() {
                        (
                            p.accent_highlight,
                            p.accent_soft,
                            format!(
                                "No changes. {} file(s) are the same as on {}.",
                                rep.verified_ok, rep.baseline_timestamp
                            ),
                        )
                    } else {
                        (
                            p.coral,
                            p.coral_soft,
                            format!(
                                "Files changed: {} modified, {} missing, {} added",
                                rep.modified.len(),
                                rep.missing.len(),
                                rep.added.len()
                            ),
                        )
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.colored_label(col, RichText::new(title).strong());
                            for f in rep.modified.iter().take(6) {
                                ui.label(
                                    RichText::new(format!("Modified: {f}"))
                                        .size(12.0)
                                        .monospace(),
                                );
                            }
                            for f in rep.missing.iter().take(6) {
                                ui.label(
                                    RichText::new(format!("Missing: {f}"))
                                        .size(12.0)
                                        .monospace(),
                                );
                            }
                            for f in rep.added.iter().take(6) {
                                ui.label(
                                    RichText::new(format!("Added: {f}"))
                                        .size(12.0)
                                        .monospace(),
                                );
                            }
                        });
                }
            });

        ui.add_space(8.0);
        for audit in &self.tools.security_audits {
            let elevated = audit.trust_level != ModTrustLevel::Sandboxed;
            theme::card_frame(p, false, 11)
                .stroke(Stroke::new(
                    1.0,
                    if elevated {
                        p.coral.linear_multiply(0.45)
                    } else {
                        p.border_subtle
                    },
                ))
                .inner_margin(Margin::symmetric(13, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&audit.name)
                                .size(13.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        render_trust_badge(ui, p, audit.trust_level);
                        ui.label(
                            RichText::new(format!(
                                "{} · {} file(s)",
                                audit.mod_id, audit.total_files
                            ))
                            .size(12.0)
                            .color(p.text_muted),
                        );
                    });
                    for bin in &audit.native_binaries {
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&bin.rel_path)
                                    .size(12.0)
                                    .monospace()
                                    .strong()
                                    .color(p.coral),
                            );
                            theme::badge_pill(
                                ui,
                                if bin.has_motw {
                                    "From the internet"
                                } else {
                                    "Not blocked by Windows"
                                },
                                if bin.has_motw {
                                    p.gold
                                } else {
                                    p.text_secondary
                                },
                                if bin.has_motw {
                                    p.gold_soft
                                } else {
                                    p.bg_input
                                },
                            );
                            ui.label(
                                RichText::new(format!(
                                    "SHA-256: {}… ({})",
                                    &bin.sha256[..bin.sha256.len().min(16)],
                                    format_bytes(bin.size_bytes)
                                ))
                                .size(12.0)
                                .monospace()
                                .color(p.text_muted),
                            );
                        });
                    }
                });
            ui.add_space(5.0);
        }

        if do_audit {
            self.tools.security_audits = power_tools::audit_installed_mods(&entries);
        }
        if do_record {
            match power_tools::record_integrity_baseline(mods_dir, &entries) {
                Ok(b) => {
                    self.tools.integrity_report = None;
                    self.push_toast(
                        false,
                        format!(
                            "Remembered {} file(s).",
                            b.files.len()
                        ),
                        None,
                    );
                }
                Err(err) => self.push_toast(true, err, None),
            }
        }
        if do_verify {
            match power_tools::verify_integrity_baseline(mods_dir, &entries) {
                Ok(rep) => {
                    let clean = rep.is_clean();
                    self.tools.integrity_report = Some(rep);
                    self.push_toast(
                        !clean,
                        if clean {
                            "No mod files changed.".to_owned()
                        } else {
                            "Some mod files changed. See the list on this page."
                                .to_owned()
                        },
                        None,
                    );
                }
                Err(err) => self.push_toast(true, err, None),
            }
        }
    }

    pub(crate) fn render_tools_mod_creator_tab(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods_dir: &Path,
    ) {
        let mut do_create = false;
        let game_running = self.is_game_running();

        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Your new mod")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Creates the files a mod needs and a zip you can share (in FableExtMods/_exports/).",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(10.0);

                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Mod ID");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.creator_mod_id)
                            .desired_width(180.0)
                            .hint_text("e.g. hero_tweaks"),
                    )
                    .labelled_by(lbl.id);

                    let lbl2 = ui.label("Display name");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.creator_name)
                            .desired_width(210.0)
                            .hint_text("e.g. Hero Tweaks"),
                    )
                    .labelled_by(lbl2.id);
                });
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Version");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.creator_version)
                            .desired_width(110.0)
                            .hint_text("0.1.0"),
                    )
                    .labelled_by(lbl.id);

                    let lbl2 = ui.label("Author");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.creator_author)
                            .desired_width(200.0)
                            .hint_text("Your name"),
                    )
                    .labelled_by(lbl2.id);
                });
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Description");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.creator_description)
                            .desired_width(390.0)
                            .hint_text("Short summary shown on mod cards"),
                    )
                    .labelled_by(lbl.id);
                });
                ui.add_space(8.0);
                theme::checkbox(
                    ui,
                    p,
                    &mut self.tools.creator_include_lua,
                    "Add an example script (scripts/init.lua)",
                );
                theme::checkbox(
                    ui,
                    p,
                    &mut self.tools.creator_include_config,
                    "Add example settings (config.defaults.toml)",
                );
                theme::checkbox(
                    ui,
                    p,
                    &mut self.tools.creator_install_now,
                    "Also install it now",
                );
                ui.add_space(10.0);
                if theme::primary_button(
                    ui,
                    p,
                    None,
                    "Create mod",
                    !(game_running && self.tools.creator_install_now),
                    "Close the game first.",
                )
                    .clicked()
                {
                    do_create = true;
                }
            });

        if do_create {
            let req = ScaffoldModRequest {
                mod_id: self.tools.creator_mod_id.clone(),
                name: self.tools.creator_name.clone(),
                version: if self.tools.creator_version.trim().is_empty() {
                    "0.1.0".to_owned()
                } else {
                    self.tools.creator_version.clone()
                },
                author: self.tools.creator_author.clone(),
                description: self.tools.creator_description.clone(),
                include_lua: self.tools.creator_include_lua,
                include_config: self.tools.creator_include_config,
                install_into_library: self.tools.creator_install_now,
            };
            match power_tools::scaffold_and_pack_mod(mods_dir, &req) {
                Ok(res) => {
                    let msg = if res.installed_dir.is_some() {
                        format!(
                            "Created, installed, and packed {}.",
                            res.zip_path.display()
                        )
                    } else {
                        format!("Packed new mod archive to {}.", res.zip_path.display())
                    };
                    if res.installed_dir.is_some() {
                        history::record_event(
                            mods_dir,
                            history::HistoryKind::Install,
                            format!("Created & installed '{}'", req.mod_id),
                        );
                        self.refresh_all();
                    }
                    self.push_toast(false, msg, None);
                }
                Err(err) => self.push_toast(true, err, None),
            }
        }
    }

    pub(crate) fn render_diff_viewer_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(ref diff) = self.active_diff_view else {
            return;
        };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        egui::Window::new("Compare files")
            .collapsible(false)
            .resizable(true)
            .order(egui::Order::Foreground)
            .default_size([660.0, 440.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&diff.rel_path)
                            .monospace()
                            .strong()
                            .color(p.text_primary),
                    );
                    theme::badge_pill(
                        ui,
                        &format!("- {} ({})", diff.left_label, format_bytes(diff.left_bytes)),
                        p.coral,
                        p.coral_soft,
                    );
                    theme::badge_pill(
                        ui,
                        &format!("+ {} ({})", diff.right_label, format_bytes(diff.right_bytes)),
                        p.accent_highlight,
                        p.accent_soft,
                    );
                });
                ui.add_space(6.0);
                if diff.is_binary {
                    ui.label(
                        RichText::new(if diff.identical {
                            "Binary asset files are byte-for-byte identical."
                        } else {
                            "Binary asset files differ in content (line diff is available for text/Lua/TOML/JSON files)."
                        })
                        .color(p.text_secondary),
                    );
                } else if diff.identical {
                    ui.colored_label(
                        p.accent_highlight,
                        "Both files are identical line-for-line (safe overlap).",
                    );
                } else {
                    ui.label(
                        RichText::new(format!(
                            "{} line(s) only in the file in use, {} line(s) only in the other file",
                            diff.added_count, diff.removed_count
                        ))
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(p.bg_input)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ScrollArea::both()
                                .id_salt("conflict_diff_scroll")
                                .max_height(310.0)
                                .show(ui, |ui| {
                                    for line in diff.lines.iter().take(400) {
                                        let (prefix, fg, bg) = match line.kind {
                                            DiffLineKind::Context => {
                                                (" ", p.text_secondary, Color32::TRANSPARENT)
                                            }
                                            DiffLineKind::Removed => ("-", p.coral, p.coral_soft),
                                            DiffLineKind::Added => {
                                                ("+", p.accent_highlight, p.accent_soft)
                                            }
                                        };
                                        egui::Frame::new()
                                            .fill(bg)
                                            .inner_margin(Margin::symmetric(4, 1))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.label(
                                                    RichText::new(format!("{prefix} {}", line.text))
                                                        .size(12.0)
                                                        .monospace()
                                                        .color(fg),
                                                );
                                            });
                                    }
                                });
                        });
                }
                ui.add_space(10.0);
                if ui.button("Close").clicked() {
                    close = true;
                }
            });

        if close {
            self.active_diff_view = None;
        }
    }

    pub(crate) fn render_file_preview_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(ref preview) = self.active_file_preview else {
            return;
        };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        egui::Window::new("File preview")
            .collapsible(false)
            .resizable(true)
            .order(egui::Order::Foreground)
            .default_size([640.0, 420.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("{}/{}", preview.mod_id, preview.rel_path))
                            .monospace()
                            .strong()
                            .color(p.text_primary),
                    );
                    theme::badge_pill(
                        ui,
                        &format_bytes(preview.size_bytes),
                        p.text_secondary,
                        p.bg_input,
                    );
                    if preview.truncated {
                        theme::badge_pill(ui, "Truncated at 256 KiB", p.gold, p.gold_soft);
                    }
                });
                ui.add_space(6.0);
                if preview.is_binary {
                    ui.label(
                        RichText::new("Binary file — preview is available for UTF-8 text, Lua, TOML, and JSON files.")
                            .color(p.text_muted),
                    );
                } else {
                    egui::Frame::new()
                        .fill(p.bg_input)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ScrollArea::both()
                                .id_salt("file_preview_scroll")
                                .max_height(310.0)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&preview.content)
                                            .size(12.0)
                                            .monospace()
                                            .color(p.text_primary),
                                    );
                                });
                        });
                }
                ui.add_space(10.0);
                if ui.button("Close").clicked() {
                    close = true;
                }
            });

        if close {
            self.active_file_preview = None;
        }
    }

    pub(crate) fn render_shortcuts_overlay_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.shortcuts_overlay_open {
            return;
        }
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));

        egui::Window::new("Keyboard shortcuts")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([460.0, 290.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    ui.label(
                        RichText::new("Tab moves between buttons. Enter or Space presses them. Escape closes dialogs.")
                            .size(12.5)
                            .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                    for (keys, desc) in [
                        ("Ctrl + K", "Search mods, settings and actions"),
                        ("Ctrl + F", "Search your mods"),
                        ("Ctrl + Z", "Undo the last switch or order change"),
                        ("?", "Show or hide this list"),
                        ("↑ / ↓", "Previous or next mod"),
                        ("Space", "Switch the selected mod on or off"),
                        ("Alt + ↑ / ↓", "Move selected mod up or down in load order"),
                        ("Delete", "Move the selected mod to the Recycle Bin (asks first)"),
                    ] {
                        ui.horizontal(|ui| {
                            theme::badge_pill(ui, keys, p.accent_highlight, p.bg_input);
                            ui.label(RichText::new(desc).size(12.5).color(p.text_primary));
                        });
                        ui.add_space(3.0);
                    }
                    ui.add_space(10.0);
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });

        if close {
            self.shortcuts_overlay_open = false;
        }
    }

    pub(crate) fn run_performance_benchmark(&mut self) {
        let Some(ref mods_dir) = self.mods_dir.clone() else {
            self.tools.benchmark_report = None;
            return;
        };
        // Pull fresh runtime logs first so any FX-W410 / FX-E402 warnings are reflected immediately.
        self.refresh_logs();
        let ordered = self.ordered_mod_entries();
        let report = benchmark::run_self_benchmark(
            mods_dir,
            &ordered,
            &self.conflict_report,
            &self.log_entries,
        );
        self.tools.benchmark_report = Some(report);
    }

    pub(crate) fn render_tools_benchmark_tab(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        _mods_dir: &Path,
    ) {
        let game_running = self.is_game_running();
        let mut do_run = false;
        let mut do_copy_md = false;
        let mut inspect_mod_id: Option<String> = None;
        let mut toggle_mod_req: Option<(String, bool)> = None;

        if self.tools.benchmark_report.is_none() {
            self.run_performance_benchmark();
        }

        let Some(report) = self.tools.benchmark_report.clone() else {
            ui.label(RichText::new("Choose your game folder first.").color(p.text_muted));
            return;
        };

        ui.horizontal_wrapped(|ui| {
            if theme::primary_button(ui, p, None, "Measure again", true, "").clicked() {
                do_run = true;
            }
            if ui.button("Copy report").clicked() {
                do_copy_md = true;
            }
        });
        ui.add_space(8.0);

        let t = &report.timings;
        theme::card_frame(p, false, 10)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Measured on this PC")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(format!(
                        "{} of {} mods on. The game itself is not started or timed.",
                        report.active_mods, report.total_mods
                    ))
                    .color(p.text_secondary),
                );
                ui.add_space(6.0);
                egui::Grid::new("load_times_grid")
                    .num_columns(2)
                    .spacing([24.0, 4.0])
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("Find mods", format!("{:.1} ms", t.manifest_scan_ms)),
                            ("Work out load order", format!("{:.1} ms", t.scene_solve_ms)),
                            ("Check file conflicts", format!("{:.1} ms", t.conflict_scan_ms)),
                            (
                                "Read mod files",
                                format!(
                                    "{:.1} ms for {}",
                                    t.disk_stream_ms,
                                    format_bytes(t.bytes_streamed)
                                ),
                            ),
                        ] {
                            ui.label(RichText::new(label).color(p.text_secondary));
                            ui.label(RichText::new(value).strong().color(p.text_primary));
                            ui.end_row();
                        }
                    });
                if t.total_active_disk_bytes > t.bytes_streamed {
                    ui.label(
                        RichText::new(format!(
                            "Your active mods hold {}. Only the first part was read.",
                            format_bytes(t.total_active_disk_bytes)
                        ))
                        .size(12.0)
                        .color(p.text_secondary),
                    );
                }
            });
        ui.add_space(12.0);

        ui.label(
            RichText::new("What each mod contains")
                .size(15.0)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(4.0);
        if report.per_mod.is_empty() {
            ui.label(RichText::new("No mods installed.").color(p.text_muted));
        }
        for m in &report.per_mod {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&m.name).strong().color(p.text_primary));
                ui.label(
                    RichText::new(format!(
                        "{}, {}",
                        if m.enabled { "On" } else { "Off" },
                        format_bytes(m.disk_bytes)
                    ))
                    .color(p.text_secondary),
                );
                if ui.small_button(format!("Inspect {}", m.mod_id)).clicked() {
                    inspect_mod_id = Some(m.mod_id.clone());
                }
                if !game_running {
                    let verb = if m.enabled { "Switch off" } else { "Switch on" };
                    if ui.small_button(format!("{verb} {}", m.mod_id)).clicked() {
                        toggle_mod_req = Some((m.mod_id.clone(), !m.enabled));
                    }
                }
            });
            if !m.notes.is_empty() {
                ui.label(
                    RichText::new(m.notes.join(". "))
                        .size(12.5)
                        .color(if m.observed_slow_events > 0 {
                            p.gold
                        } else {
                            p.text_secondary
                        }),
                );
            }
            ui.add_space(4.0);
            ui.separator();
        }

        if do_run {
            self.run_performance_benchmark();
            self.push_toast(
                false,
                "Load times measured.".to_owned(),
                None,
            );
        }
        if do_copy_md {
            ui.ctx()
                .copy_text(benchmark::format_benchmark_markdown(&report));
            self.push_toast(
                false,
                "Report copied.".to_owned(),
                None,
            );
        }
        if let Some(mid) = inspect_mod_id {
            self.active_page = ActivePage::Mods;
            self.select_mod(mid, Some(InspectorTab::Overview));
            self.compact_inspector_open = true;
        }
        if let Some((mid, enable)) = toggle_mod_req {
            self.request_mod_toggle(mid, enable);
            self.run_performance_benchmark();
        }
    }
}
