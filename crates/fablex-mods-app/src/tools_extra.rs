//! Extended Offline Power Tools UI panels & overlay modals for [`crate::app::ModsApp`]:
//! - Downloads Shelf & Local Archive Scanner (`render_tools_downloads_tab`)
//! - Change History & Time Machine (`render_tools_history_tab`)
//! - Security & Mod Integrity Auditor (`render_tools_security_tab`)
//! - Mod Scaffolding & Packaging Wizard (`render_tools_mod_creator_tab`)
//! - Save Snapshot & Backup Manager section (`render_save_snapshots_section`)
//! - Color-coded Conflict Diff Viewer modal (`render_diff_viewer_modal`)
//! - Read-only Text/Script File Preview modal (`render_file_preview_modal`)
//! - Apple-style `?` Keyboard Shortcuts overlay (`render_shortcuts_overlay_modal`)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui};
use fablex_scene::ModTrustLevel;

use crate::app::{render_trust_badge, ActivePage, ModsApp};
use crate::benchmark::{self, ImpactTier, FRAME_BUDGET_120_FPS_MS, FRAME_BUDGET_60_FPS_MS};
use crate::diff_view::DiffLineKind;
use crate::hash_cache::HashMode;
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
                    RichText::new("Save Snapshot & Backup Manager")
                        .size(14.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Create named .zip backups of _cosave_vault/ before testing risky mods and restore in one click.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Snapshot label");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.save_snapshot_name)
                            .desired_width(210.0)
                            .hint_text("e.g. Before Combat Overhaul"),
                    )
                    .labelled_by(lbl.id);
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Create save snapshot")
                                    .strong()
                                    .color(Color32::WHITE),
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
                    self.library_edited();
                    self.tools.save_snapshot_name.clear();
                    self.tools.save_snapshots = power_tools::list_save_snapshots(mods_dir);
                    self.push_toast(
                        false,
                        format!("Saved co-save snapshot to {}.", path.display()),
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
                        format!("Restored {n} co-save file(s) from snapshot."),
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
                    RichText::new("Downloads Shelf & Local Archive Scanner")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Scan FableExtMods/_downloads/ or your local Downloads folder offline to discover new mods, newer updates, or reinstall archives cleanly.",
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
                                RichText::new("Scan archives")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        do_scan = true;
                    }
                    if ui.button("Open _downloads").clicked() {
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
                                    "Batch queue {actionable_count} new/update archive(s)"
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
                            "No FableExt mod .zip archives found in the scanned folder. Place downloaded .zip files in FableExtMods/_downloads/ or enter a folder path above and click Scan archives.",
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
                                    .size(11.5)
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
                                    .size(11.5)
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
                        RichText::new("Change History & Time Machine")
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
                        "Every switch, reorder, install, config save, loadout apply, and game launch is logged locally with a one-click rollback snapshot.",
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
                            "No history events recorded yet. Toggle a mod, reorder, or launch Fable to start building your timeline.",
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
                                    .size(11.0)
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
                                    .small_button(format!("Restore snapshot #{idx}"))
                                    .on_hover_text(
                                        "Restore mod switches and load order to this exact point in time",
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
                            format!("Time Machine restored setup from {}.", entry.timestamp),
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => self.push_toast(true, format!("Rollback failed: {err}"), None),
                }
            }
        }
        if do_clear {
            if let Err(err) = history::clear_history(mods_dir) {
                self.push_toast(true, err, None);
            } else {
                self.library_edited();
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


        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Security & Mod Integrity Auditor")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Inspect Native DLL / Game Memory mods, SHA-256 hashes, Windows Mark-of-the-Web (MOTW), and verify installed files against a SHA-256 tamper baseline.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Record integrity baseline")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                    {
                        do_record = true;
                    }
                    if ui.button("Verify mod integrity").clicked() {
                        do_verify = true;
                    }
                    if ui.button("Re-scan security audit").clicked() {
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
                                "Integrity verified — {} file(s) match baseline ({})",
                                rep.verified_ok, rep.baseline_timestamp
                            ),
                        )
                    } else {
                        (
                            p.coral,
                            p.coral_soft,
                            format!(
                                "Integrity drift detected — {} modified, {} missing, {} added",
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
                                        .size(11.5)
                                        .monospace(),
                                );
                            }
                            for f in rep.missing.iter().take(6) {
                                ui.label(
                                    RichText::new(format!("Missing: {f}"))
                                        .size(11.5)
                                        .monospace(),
                                );
                            }
                            for f in rep.added.iter().take(6) {
                                ui.label(
                                    RichText::new(format!("Added: {f}"))
                                        .size(11.5)
                                        .monospace(),
                                );
                            }
                        });
                }
            });

        if self.is_rehashing() || (self.tools.security_audits.is_empty() && !entries.is_empty()) {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Reading DLLs…")
                    .size(12.0)
                    .color(p.text_muted),
            );
        }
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
                            .size(11.5)
                            .color(p.text_muted),
                        );
                    });
                    for bin in &audit.native_binaries {
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&bin.rel_path)
                                    .size(11.5)
                                    .monospace()
                                    .strong()
                                    .color(p.coral),
                            );
                            theme::badge_pill(
                                ui,
                                if bin.has_motw {
                                    "MOTW present"
                                } else {
                                    "Local / Unblocked"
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
                                .size(11.0)
                                .monospace()
                                .color(p.text_muted),
                            );
                        });
                    }
                });
            ui.add_space(5.0);
        }

        if do_audit {
            self.refresh_security_audits(HashMode::Rehash);
        }
        if do_record {
            match power_tools::record_integrity_baseline(mods_dir, &entries) {
                Ok(b) => {
                    self.tools.integrity_report = None;
                    self.push_toast(
                        false,
                        format!(
                            "Recorded SHA-256 integrity baseline for {} file(s).",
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
                            "Integrity check passed: all mod files match baseline.".to_owned()
                        } else {
                            "Integrity drift detected — review modified/missing files in Security."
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
                    RichText::new("Mod Scaffolding & Packaging Wizard")
                        .size(15.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.label(
                    RichText::new(
                        "Scaffold a schema-validated FableExt mod (manifest.json + Lua 5.4 script + config.defaults.toml) and pack a shareable .zip in FableExtMods/_exports/.",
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
                ui.checkbox(
                    &mut self.tools.creator_include_lua,
                    "Include starter scripts/init.lua (sandboxed Lua 5.4)",
                );
                ui.checkbox(
                    &mut self.tools.creator_include_config,
                    "Include config.defaults.toml (visual settings editor ready)",
                );
                ui.checkbox(
                    &mut self.tools.creator_install_now,
                    "Also install directly into FableExtMods/",
                );
                ui.add_space(10.0);
                if ui
                    .add_enabled(
                        !(game_running && self.tools.creator_install_now),
                        egui::Button::new(
                            RichText::new("Create & Pack Mod (.zip)")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(p.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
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
            self.release_library_files();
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

        egui::Window::new("Conflict Diff Viewer")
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
                            "+{} line(s) added in winner, -{} line(s) removed from overridden mod",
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
                                                        .size(11.5)
                                                        .monospace()
                                                        .color(fg),
                                                );
                                            });
                                    }
                                });
                        });
                }
                ui.add_space(10.0);
                if ui.button("Close diff viewer").clicked() {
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

        egui::Window::new("Read-Only File Preview")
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
                                            .size(11.8)
                                            .monospace()
                                            .color(p.text_primary),
                                    );
                                });
                        });
                }
                ui.add_space(10.0);
                if ui.button("Close file preview").clicked() {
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

        egui::Window::new("Keyboard Shortcuts")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([460.0, 290.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Navigate Fable Mod Manager without leaving the keyboard.")
                        .size(12.5)
                        .color(p.text_secondary),
                );
                ui.add_space(8.0);
                for (keys, desc) in [
                    ("Ctrl + K", "Open Spotlight Command Palette (mods, settings & actions)"),
                    ("Ctrl + F", "Focus mod library search bar"),
                    ("Ctrl + Z", "Undo last mod switch, bulk toggle, or load-order change"),
                    ("?", "Toggle this Keyboard Shortcuts cheat-sheet"),
                    ("↑ / ↓", "Select previous or next mod in the library"),
                    ("Space", "Toggle the currently selected mod on or off"),
                    ("Alt + ↑ / ↓", "Move selected mod up or down in load order"),
                    ("Delete", "Prompt Recycle Bin removal for selected managed mod"),
                ] {
                    ui.horizontal(|ui| {
                        theme::badge_pill(ui, keys, p.accent_highlight, p.bg_input);
                        ui.label(RichText::new(desc).size(12.5).color(p.text_primary));
                    });
                    ui.add_space(3.0);
                }
                ui.add_space(10.0);
                if ui.button("Close shortcuts").clicked() {
                    close = true;
                }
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
            ui.label(
                RichText::new("Select a Fable folder to benchmark your mod load order.")
                    .color(p.text_muted),
            );
            return;
        };

        let (grade_fg, grade_bg) = match report.overall_tier {
            ImpactTier::Negligible => (p.accent_highlight, p.accent_soft),
            ImpactTier::Light => (p.blue, p.blue_soft),
            ImpactTier::Moderate => (p.gold, p.gold_soft),
            ImpactTier::Heavy => (p.coral, p.coral_soft),
        };

        // 1. Hero Summary Card (Grade + Key Metrics + Measured Pipeline in one cohesive Apple card)
        theme::card_frame(p, false, 12)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // Grade badge tile (explicit compact width so vertical_centered does not consume the row)
                    egui::Frame::new()
                        .fill(grade_bg)
                        .stroke(Stroke::new(1.5, grade_fg.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(11))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(68.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(report.grade)
                                        .size(21.0)
                                        .strong()
                                        .color(grade_fg),
                                );
                                ui.label(
                                    RichText::new(report.overall_tier.label())
                                        .size(10.0)
                                        .strong()
                                        .color(grade_fg),
                                );
                            });
                        });

                    ui.add_space(6.0);

                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Performance Self-Benchmark & Expected Game Impact")
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} · {} of {} mods active",
                                report.overall_tier.expected_fps_band(),
                                report.active_mods,
                                report.total_mods
                            ))
                            .size(11.8)
                            .color(p.text_secondary),
                        );
                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Run Self-Benchmark")
                                            .size(12.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(p.accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                do_run = true;
                            }
                            if ui.button("Copy Markdown report").clicked() {
                                do_copy_md = true;
                            }
                        });
                    });
                });

                ui.add_space(7.0);

                // 3-Column Metrics Row
                let metric_cols = if ui.available_width() >= 540.0 { 3 } else { 1 };
                ui.columns(metric_cols, |cols| {
                    // Metric 1: Estimated Frame Budget
                    egui::Frame::new()
                        .fill(p.bg_input)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(&mut cols[0], |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("EST. FRAME OVERHEAD")
                                    .size(9.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            ui.label(
                                RichText::new(format!("{:.2} ms / frame", report.estimated_frame_ms))
                                    .size(15.0)
                                    .strong()
                                    .color(grade_fg),
                            );
                            let pct60 = (report.estimated_frame_ms / FRAME_BUDGET_60_FPS_MS) * 100.0;
                            let pct120 = (report.estimated_frame_ms / FRAME_BUDGET_120_FPS_MS) * 100.0;
                            ui.label(
                                RichText::new(format!(
                                    "{pct60:.1}% of 60 FPS · {pct120:.1}% of 120 FPS"
                                ))
                                .size(10.5)
                                .color(p.text_secondary),
                            );
                            ui.add_space(3.0);
                            let bar_frac =
                                (report.estimated_frame_ms / FRAME_BUDGET_120_FPS_MS).clamp(0.02, 1.0)
                                    as f32;
                            let (bar_r, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 5.0),
                                egui::Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(bar_r, CornerRadius::same(3), p.bg_card);
                            let fill_r = egui::Rect::from_min_size(
                                bar_r.min,
                                egui::vec2(bar_r.width() * bar_frac, bar_r.height()),
                            );
                            ui.painter()
                                .rect_filled(fill_r, CornerRadius::same(3), grade_fg);
                        });

                    // Metric 2: Estimated Resident VRAM & Lua VM RAM Cap
                    let col1_idx = if metric_cols == 3 { 1 } else { 0 };
                    egui::Frame::new()
                        .fill(p.bg_input)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(&mut cols[col1_idx], |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("EST. VRAM & LUA RAM CAP")
                                    .size(9.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            let vram_headline = if report.estimated_total_vram_bytes == 0 {
                                "Minimal (0 B)".to_owned()
                            } else {
                                format_bytes(report.estimated_total_vram_bytes)
                            };
                            ui.label(
                                RichText::new(vram_headline)
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Lua VM cap: {} · {} hot-tick mod(s)",
                                    format_bytes(report.estimated_lua_memory_cap_bytes as u64),
                                    report.hot_hook_mods
                                ))
                                .size(10.5)
                                .color(p.text_secondary),
                            );
                        });

                    // Metric 3: Measured Drive Throughput & Startup Load
                    let col2_idx = if metric_cols == 3 { 2 } else { 0 };
                    egui::Frame::new()
                        .fill(p.bg_input)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(&mut cols[col2_idx], |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("MEASURED STARTUP LOAD")
                                    .size(9.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            let pipeline_ms = report.timings.manifest_scan_ms
                                + report.timings.scene_solve_ms
                                + report.timings.conflict_scan_ms
                                + report.timings.estimated_full_load_ms;
                            let speed_headline = if report.timings.bytes_streamed >= 256 * 1024
                                && report.timings.disk_read_mb_s > 0.0
                            {
                                format!("{:.0} MB/s", report.timings.disk_read_mb_s)
                            } else {
                                format!("{pipeline_ms:.1} ms total")
                            };
                            ui.label(
                                RichText::new(speed_headline)
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Streamed {} in {:.1} ms",
                                    format_bytes(report.timings.total_active_disk_bytes),
                                    report.timings.disk_stream_ms
                                ))
                                .size(10.5)
                                .color(p.text_secondary),
                            );
                        });
                });

                ui.add_space(7.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("MEASURED LOCAL STARTUP PIPELINE")
                            .size(9.5)
                            .strong()
                            .color(p.text_muted),
                    );
                    theme::badge_pill(
                        ui,
                        &format!("Discover {:.1} ms", report.timings.manifest_scan_ms),
                        p.text_primary,
                        p.bg_input,
                    );
                    theme::badge_pill(
                        ui,
                        &format!("Solve {:.1} ms", report.timings.scene_solve_ms),
                        p.text_primary,
                        p.bg_input,
                    );
                    theme::badge_pill(
                        ui,
                        &format!("Conflicts {:.1} ms", report.timings.conflict_scan_ms),
                        p.text_primary,
                        p.bg_input,
                    );
                    theme::badge_pill(
                        ui,
                        &format!("Disk {:.1} ms", report.timings.disk_stream_ms),
                        p.accent_highlight,
                        p.accent_soft,
                    );
                });
                if let Some(first_tip) = report.recommendations.first() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("• {first_tip}"))
                            .size(11.3)
                            .color(p.text_secondary),
                    );
                }
            });

        ui.add_space(8.0);

        // 3. Per-Mod Impact Breakdown Table (Sorted Heaviest First)
        ui.label(
            RichText::new("PER-MOD EXPECTED IMPACT (SORTED HEAVIEST FIRST)")
                .size(10.5)
                .strong()
                .color(p.text_muted),
        );
        ui.add_space(6.0);

        if report.per_mod.is_empty() {
            ui.label(RichText::new("No mods installed to benchmark.").color(p.text_muted));
        } else {
            for m in &report.per_mod {
                let (tier_fg, tier_bg) = match m.tier {
                    ImpactTier::Negligible => (p.accent_highlight, p.accent_soft),
                    ImpactTier::Light => (p.blue, p.blue_soft),
                    ImpactTier::Moderate => (p.gold, p.gold_soft),
                    ImpactTier::Heavy => (p.coral, p.coral_soft),
                };
                theme::card_frame(p, false, 10)
                    .inner_margin(Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&m.name)
                                    .size(13.5)
                                    .strong()
                                    .color(if m.enabled {
                                        p.text_primary
                                    } else {
                                        p.text_muted
                                    }),
                            );
                            if !m.enabled {
                                theme::badge_pill(ui, "Disabled", p.text_muted, p.bg_input);
                            }
                            theme::badge_pill(
                                ui,
                                &format!("{} (score {})", m.tier.label(), m.score),
                                tier_fg,
                                tier_bg,
                            );
                            if m.estimated_frame_ms > 0.005 {
                                theme::badge_pill(
                                    ui,
                                    &format!("~{:.2} ms/frame", m.estimated_frame_ms),
                                    p.text_secondary,
                                    p.bg_input,
                                );
                            }
                            if m.estimated_vram_bytes > 0 {
                                theme::badge_pill(
                                    ui,
                                    &format!("VRAM ~{}", format_bytes(m.estimated_vram_bytes)),
                                    p.gold,
                                    p.gold_soft,
                                );
                            }
                            if m.hot_tick_hooks > 0 {
                                theme::badge_pill(
                                    ui,
                                    &format!("{} tick hook(s)", m.hot_tick_hooks),
                                    p.blue,
                                    p.blue_soft,
                                );
                            }
                            if m.has_native_dll {
                                theme::badge_pill(ui, "Native DLL", p.coral, p.coral_soft);
                            }
                            if m.observed_slow_events > 0 {
                                theme::badge_pill(
                                    ui,
                                    &format!("{} log overrun(s)", m.observed_slow_events),
                                    p.coral,
                                    p.coral_soft,
                                );
                            }
                            if ui
                                .small_button(format!("Inspect {}", m.mod_id))
                                .clicked()
                            {
                                inspect_mod_id = Some(m.mod_id.clone());
                            }
                            if !game_running {
                                let verb = if m.enabled { "Disable" } else { "Enable" };
                                if ui
                                    .small_button(format!("{verb} {}", m.mod_id))
                                    .clicked()
                                {
                                    toggle_mod_req = Some((m.mod_id.clone(), !m.enabled));
                                }
                            }
                        });

                        let detail = if m.reasons.is_empty() {
                            format!(
                                "Lightweight declarative/data mod ({} on disk).",
                                format_bytes(m.disk_bytes)
                            )
                        } else {
                            m.reasons.join(" · ")
                        };
                        ui.label(RichText::new(detail).size(11.5).color(p.text_secondary));
                    });
                ui.add_space(5.0);
            }
        }

        if report.recommendations.len() > 1 {
            ui.add_space(4.0);
            theme::card_frame(p, false, 10)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("ADDITIONAL OPTIMIZATION TIPS")
                            .size(9.5)
                            .strong()
                            .color(p.text_muted),
                    );
                    for tip in report.recommendations.iter().skip(1) {
                        ui.label(
                            RichText::new(format!("• {tip}"))
                                .size(11.5)
                                .color(p.text_secondary),
                        );
                    }
                });
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Note: Startup discovery, load-order solving, and disk throughput are benchmarked live on your drive. Expected in-game FPS & VRAM overhead are static estimates calibrated to FableExt's Lua 5.4 frame budgets and automatically factor in real FX-W410/FX-E402 runtime warnings once fablex.jsonl exists.",
            )
            .size(11.0)
            .color(p.text_muted),
        );

        if do_run {
            self.run_performance_benchmark();
            self.push_toast(
                false,
                "Completed local performance self-benchmark.".to_owned(),
                None,
            );
        }
        if do_copy_md {
            ui.ctx()
                .copy_text(benchmark::format_benchmark_markdown(&report));
            self.push_toast(
                false,
                "Copied Performance Benchmark Markdown report to clipboard.".to_owned(),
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
