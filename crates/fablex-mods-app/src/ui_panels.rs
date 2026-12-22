//! Full-page sidebar workspaces & safety confirmation modals for [`crate::app::ModsApp`]:
//! - Full-page Loadouts, `FMM1:` share codes, Markdown/Plain export & Backup ZIP (`render_loadouts_page`)
//! - Full-page In-app Runtime Log Viewer with Prism-style Crash Triage (`render_logs_page`)
//! - Full-page Guided DAG Crash Bisector wizard (`render_bisector_page`)
//! - Full-page Offline Tools Hub: Save Guard, Clean Vanilla Restore, MO2/Vortex Import, F10 Bridge,
//!   Support Bundle (`render_tools_page`)
//! - Full-page FableExt Doctor report (`render_doctor_page`)
//! - Full-page Offline Verified Updater & SHA-256 Checker (`render_updates_page`)
//! - Full-page Preferences workspace: Theme, Density, Launch options, Storage & Shortcuts (`render_preferences_page`)
//! - Focused modals: Launch Options, Clean Vanilla Restore confirmation, Safe Disable Guard,
//!   and `Ctrl+K` Command Palette

use std::fs;
use std::path::{Path, PathBuf};

use egui::{vec2, Color32, CornerRadius, Margin, RichText, ScrollArea, Sense, Stroke, Ui};
use fablex_install::{
    apply_full_loadout, delete_loadout, diff_loadouts, encode_loadout_code,
    export_config_backup_zip, export_portable_modpack_zip, import_loadout_code, list_loadouts,
    preview_loadout, restore_full_snapshot, save_loadout, Loadout, LOADOUT_SCHEMA_VERSION,
};
use fablex_scene::{BisectOutcome, BisectVerdict};

use crate::app::{primary_format_tag, ActivePage, ModsApp};
use crate::benchmark::BenchmarkReport;
use crate::bisector;
use crate::cosave_guard::{self, CoSaveReport, SaveModStatus};
use crate::f10_bridge;
use crate::global_config;
use crate::history::{self, HistoryKind};
use crate::importer::{self, ProfileImportPreview};
use crate::inspector::InspectorTab;
use crate::launcher::{self, LaunchMode};
use crate::log_viewer::{self, LogLevel};
use crate::mod_formats::ModFormatTag;
use crate::mod_insights::{self, format_bytes};
use crate::power_tools::{
    self, IntegrityReport, ModSecurityAudit, SaveSnapshotInfo, ScannedArchive,
};
use crate::support_bundle;
use crate::theme::{self, AccentColor, Icon, Palette, ThemeMode, UiScale, ViewDensity};
use crate::updater::{
    self, InstalledUpdate, RemoteRelease, Version, DEFAULT_GITHUB_REPO,
};

/// Active tab inside the offline Tools workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ToolsTab {
    #[default]
    SaveGuard,
    Benchmark,
    Downloads,
    History,
    Security,
    ModCreator,
    CleanVanilla,
    ImportProfile,
    RuntimeF10,
    SupportBundle,
}

/// State for the Verified Auto-Updater & offline SHA-256 Checker workspace.
#[derive(Debug, Default)]
pub(crate) struct UpdaterModalState {
    // Automatic GitHub Releases updater state
    pub(crate) checking: bool,
    pub(crate) installing: bool,
    pub(crate) up_to_date_checked: bool,
    pub(crate) available_release: Option<RemoteRelease>,
    pub(crate) installed_update: Option<InstalledUpdate>,
    pub(crate) remote_error: Option<String>,
    // Offline manual SHA-256 verifier fields
    pub(crate) candidate_version: String,
    pub(crate) package_path: String,
    pub(crate) manifest_path: String,
    pub(crate) expected_sha256: String,
    pub(crate) target_path: String,
    pub(crate) verification: Option<VerificationResult>,
}

/// Result of running SHA-256 verification on a staged update file.
#[derive(Debug, Clone)]
pub(crate) struct VerificationResult {
    pub(crate) verified: bool,
    pub(crate) actual_hex: String,
    pub(crate) summary: String,
    pub(crate) package_path: PathBuf,
}

/// State for the offline Tools workspace.
#[derive(Debug)]
pub(crate) struct ToolsModalState {
    pub(crate) tab: ToolsTab,
    // Save Guard & Save Snapshots
    pub(crate) cosaves: Vec<CoSaveReport>,
    pub(crate) cosave_path_input: String,
    pub(crate) cosave_disable_extras: bool,
    pub(crate) save_snapshot_name: String,
    pub(crate) save_snapshots: Vec<SaveSnapshotInfo>,
    // Performance Self-Benchmark
    pub(crate) benchmark_report: Option<BenchmarkReport>,
    // Downloads Shelf
    pub(crate) downloads_scan_path: String,
    pub(crate) scanned_downloads: Vec<ScannedArchive>,
    // Security & Integrity Auditor
    pub(crate) security_audits: Vec<ModSecurityAudit>,
    pub(crate) integrity_report: Option<IntegrityReport>,
    // Mod Creator Wizard
    pub(crate) creator_mod_id: String,
    pub(crate) creator_name: String,
    pub(crate) creator_version: String,
    pub(crate) creator_author: String,
    pub(crate) creator_description: String,
    pub(crate) creator_include_lua: bool,
    pub(crate) creator_include_config: bool,
    pub(crate) creator_install_now: bool,
    // MO2 / Vortex Importer
    pub(crate) import_path_input: String,
    pub(crate) import_preview: Option<ProfileImportPreview>,
    // Support Bundle
    pub(crate) support_bundle_text: String,
}

impl Default for ToolsModalState {
    fn default() -> Self {
        Self {
            tab: ToolsTab::SaveGuard,
            cosaves: Vec::new(),
            cosave_path_input: String::new(),
            cosave_disable_extras: false,
            save_snapshot_name: String::new(),
            save_snapshots: Vec::new(),
            benchmark_report: None,
            downloads_scan_path: String::new(),
            scanned_downloads: Vec::new(),
            security_audits: Vec::new(),
            integrity_report: None,
            creator_mod_id: String::new(),
            creator_name: String::new(),
            creator_version: "0.1.0".to_owned(),
            creator_author: String::new(),
            creator_description: String::new(),
            creator_include_lua: true,
            creator_include_config: true,
            creator_install_now: true,
            import_path_input: String::new(),
            import_preview: None,
            support_bundle_text: String::new(),
        }
    }
}

enum PaletteCommand {
    Navigate(ActivePage),
    OpenToolsTab(ToolsTab),
    OpenShortcuts,
    ToggleTheme,
    SetAccent(AccentColor),
    ToggleDensity,
    AutoSortOrder,
    UndoLast,
    CopyMarkdownModlist,
    BackupConfigsZip,
    Refresh,
    LaunchOptions,
    CleanVanillaPrompt,
    RemountModded,
    CheckForUpdates,
    InspectMod(String, Option<InspectorTab>),
    OpenConfigSetting(String, String),
    ToggleMod(String, bool),
}

impl ModsApp {
    pub(crate) fn render_loadouts_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let mut close = theme::page_header(
            ui,
            p,
            "Loadouts & Share Codes",
            "Snapshot mod switches, load order, pinned versions, and configs with diff preview, Markdown export, and one-click undo.",
            "Close loadouts",
        );
        let mut do_save = false;
        let mut do_undo = false;
        let mut preview_target: Option<Loadout> = None;
        let mut share_target: Option<Loadout> = None;
        let mut delete_target: Option<String> = None;
        let mut do_apply = false;
        let mut clear_preview = false;
        let mut do_import_code = false;
        let mut do_copy_markdown = false;
        let mut do_copy_plain = false;
        let mut do_backup_zip = false;
        let mut do_export_modpack = false;
        let active_match_name = self.active_matching_loadout_name();

        ScrollArea::vertical()
            .id_salt("loadouts_page_scroll")
            .show(ui, |ui| {
                // Save current setup card
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label(
                                RichText::new("Loadout name")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            let edit = ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.loadout_name_input)
                                        .desired_width(240.0)
                                        .hint_text("e.g. Exploration"),
                                )
                                .labelled_by(lbl.id);
                            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                do_save = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Save loadout")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                do_save = true;
                            }
                        });
                    });

                if let Some((ref last_name, _)) = self.last_loadout_undo {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.45)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(p.gold, format!("Last applied: {last_name}"));
                                if ui.button("Undo last loadout").clicked() {
                                    do_undo = true;
                                }
                            });
                        });
                }

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("Saved loadouts ({})", self.loadouts.len()))
                            .size(13.0)
                            .strong()
                            .color(p.text_secondary),
                    );
                    if let Some(ref matched) = active_match_name {
                        theme::badge_pill(
                            ui,
                            &format!("Matches active: {matched}"),
                            p.accent_highlight,
                            p.accent_soft,
                        );
                    } else if !self.loadouts.is_empty() {
                        theme::badge_pill(ui, "Current setup modified", p.gold, p.gold_soft);
                    }
                });
                ui.add_space(6.0);

                if self.loadouts.is_empty() {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "No loadouts saved yet. Enter a name above and click Save loadout.",
                                )
                                .color(p.text_muted),
                            );
                        });
                } else {
                    for lo in &self.loadouts {
                        theme::card_frame(p, false, 11)
                            .inner_margin(Margin::symmetric(14, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&lo.name)
                                            .size(14.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    let cfg_note = if lo.configs.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" · {} cfg", lo.configs.len())
                                    };
                                    theme::badge_pill(
                                        ui,
                                        &format!("{} off{cfg_note}", lo.off.len()),
                                        p.text_secondary,
                                        p.bg_deep,
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            if theme::icon_button(
                                                ui,
                                                p,
                                                Icon::Trash,
                                                25.0,
                                                &format!("Delete {}", lo.name),
                                                &format!("Delete loadout '{}'", lo.name),
                                                false,
                                                true,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                delete_target = Some(lo.name.clone());
                                            }
                                            if ui
                                                .small_button("Share")
                                                .on_hover_text(format!(
                                                    "Copy FMM1 share code for '{}'",
                                                    lo.name
                                                ))
                                                .clicked()
                                            {
                                                share_target = Some(lo.clone());
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(format!(
                                                            "Preview {}",
                                                            lo.name
                                                        ))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.accent_highlight),
                                                    )
                                                    .fill(p.accent_soft)
                                                    .stroke(Stroke::new(1.0, p.accent)),
                                                )
                                                .clicked()
                                            {
                                                preview_target = Some(lo.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(5.0);
                    }
                }

                if let Some(ref preview) = self.loadout_preview {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(p.bg_card_selected)
                        .stroke(Stroke::new(1.5, p.accent))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(format!("Preview: {}", preview.name))
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(4.0);
                            if preview.is_empty() {
                                ui.label(
                                    "No switch, order, or config changes needed — current setup already matches this loadout.",
                                );
                            } else {
                                if !preview.switch_on.is_empty() {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!("Switch on ({})", preview.switch_on.len()),
                                    );
                                    ui.weak(preview.switch_on.join(", "));
                                }
                                if !preview.switch_off.is_empty() {
                                    ui.colored_label(
                                        p.gold,
                                        format!("Switch off ({})", preview.switch_off.len()),
                                    );
                                    ui.weak(preview.switch_off.join(", "));
                                }
                                if preview.order_changed {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!(
                                            "Load order will update ({} mods)",
                                            preview.target_load_order.len()
                                        ),
                                    );
                                }
                                if !preview.config_changes.is_empty() {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!(
                                            "Config overrides to update ({}): {}",
                                            preview.config_changes.len(),
                                            preview.config_changes.join(", ")
                                        ),
                                    );
                                }
                            }
                            if !preview.missing_mods.is_empty() {
                                ui.colored_label(
                                    p.coral,
                                    format!(
                                        "Missing pinned mods: {}",
                                        preview.missing_mods.join(", ")
                                    ),
                                );
                            }
                            if !preview.version_mismatches.is_empty() {
                                let details: Vec<String> = preview
                                    .version_mismatches
                                    .iter()
                                    .map(|(id, pin, cur)| {
                                        format!("{id} (pinned v{pin}, installed v{cur})")
                                    })
                                    .collect();
                                ui.colored_label(
                                    p.gold,
                                    format!("Version differences: {}", details.join(", ")),
                                );
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Apply loadout")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    do_apply = true;
                                }
                                if ui.button("Cancel preview").clicked() {
                                    clear_preview = true;
                                }
                            });
                        });
                }

                // Compare Two Loadouts side-by-side when 2+ loadouts exist
                if self.loadouts.len() >= 2 {
                    if self.loadout_compare_left >= self.loadouts.len() {
                        self.loadout_compare_left = 0;
                    }
                    if self.loadout_compare_right >= self.loadouts.len() {
                        self.loadout_compare_right = 1.min(self.loadouts.len() - 1);
                    }
                    if self.loadout_compare_left == self.loadout_compare_right {
                        self.loadout_compare_right =
                            (self.loadout_compare_left + 1) % self.loadouts.len();
                    }
                    ui.add_space(10.0);
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Compare Two Loadouts")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                let left_name = self.loadouts[self.loadout_compare_left].name.clone();
                                egui::ComboBox::from_label("Compare A")
                                    .selected_text(left_name)
                                    .show_ui(ui, |ui| {
                                        for (i, lo) in self.loadouts.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut self.loadout_compare_left,
                                                i,
                                                &lo.name,
                                            );
                                        }
                                    });
                                let right_name =
                                    self.loadouts[self.loadout_compare_right].name.clone();
                                egui::ComboBox::from_label("Compare B")
                                    .selected_text(right_name)
                                    .show_ui(ui, |ui| {
                                        for (i, lo) in self.loadouts.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut self.loadout_compare_right,
                                                i,
                                                &lo.name,
                                            );
                                        }
                                    });
                            });
                            let installed_ids: Vec<String> = self
                                .report
                                .as_ref()
                                .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                                .unwrap_or_default();
                            let d = diff_loadouts(
                                &self.loadouts[self.loadout_compare_left],
                                &self.loadouts[self.loadout_compare_right],
                                &installed_ids,
                            );
                            ui.add_space(6.0);
                            if d.is_identical() {
                                ui.colored_label(
                                    p.accent_highlight,
                                    "Both loadouts have identical switches, order, configs, and pinned versions.",
                                );
                            } else {
                                if !d.only_enabled_in_left.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Enabled only in {}: {}",
                                            d.left_name,
                                            d.only_enabled_in_left.join(", ")
                                        ))
                                        .size(12.0)
                                        .color(p.accent_highlight),
                                    );
                                }
                                if !d.only_enabled_in_right.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Enabled only in {}: {}",
                                            d.right_name,
                                            d.only_enabled_in_right.join(", ")
                                        ))
                                        .size(12.0)
                                        .color(p.gold),
                                    );
                                }
                                if d.order_changed {
                                    ui.label(
                                        RichText::new("Explicit load order differs between loadouts.")
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                }
                                if !d.config_diffs.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Config differences: {}",
                                            d.config_diffs.join(", ")
                                        ))
                                        .size(12.0)
                                        .color(p.blue),
                                    );
                                }
                            }
                        });
                }

                // Share / Import & Export section
                ui.add_space(10.0);
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Share, Export & Backup")
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(6.0);
                        if !self.last_share_code.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Exported code:");
                                let mut ro = self.last_share_code.clone();
                                ui.add(egui::TextEdit::singleline(&mut ro).desired_width(300.0));
                                if ui.small_button("Copy share code").clicked() {
                                    ui.ctx().copy_text(self.last_share_code.clone());
                                    self.push_toast(
                                        false,
                                        "Copied loadout share code to clipboard.".to_owned(),
                                        None,
                                    );
                                }
                            });
                            ui.add_space(4.0);
                        }
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Import share code");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.import_share_code_input)
                                    .desired_width(280.0)
                                    .hint_text("Paste FMM1:... code"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Import code").clicked() {
                                do_import_code = true;
                            }
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button("Copy Markdown modlist")
                                .on_hover_text("Copy active load order as a Markdown table for Discord or Nexus")
                                .clicked()
                            {
                                do_copy_markdown = true;
                            }
                            if ui
                                .button("Copy Plain Text modlist")
                                .on_hover_text("Copy active load order as plain text (+ / -)")
                                .clicked()
                            {
                                do_copy_plain = true;
                            }
                            if ui
                                .button("Backup configs (.zip)")
                                .on_hover_text("Archive _config/, _loadouts/, and fablex_load_order.json into FableExtMods/_backups/")
                                .clicked()
                            {
                                do_backup_zip = true;
                            }
                            if ui
                                .button("Export Modpack (.fmmpack.zip)")
                                .on_hover_text("Export a portable bundle with loadout manifest, FMM1 share code, configs, and optional sandboxed mod folders")
                                .clicked()
                            {
                                do_export_modpack = true;
                            }
                        });
                        ui.add_space(4.0);
                        ui.checkbox(
                            &mut self.modpack_include_mods,
                            "Include sandboxed mod folders in portable .fmmpack.zip (native DLLs excluded for safety)",
                        );
                    });
            });

        if do_copy_markdown {
            let entries = self.ordered_mod_entries();
            let text = mod_insights::export_modlist_markdown(&entries, false);
            ui.ctx().copy_text(text);
            self.push_toast(
                false,
                "Copied Markdown modlist table to clipboard.".to_owned(),
                None,
            );
        }
        if do_copy_plain {
            let entries = self.ordered_mod_entries();
            let text = mod_insights::export_modlist_plain(&entries, false);
            ui.ctx().copy_text(text);
            self.push_toast(
                false,
                "Copied plain-text modlist to clipboard.".to_owned(),
                None,
            );
        }
        if do_backup_zip {
            match export_config_backup_zip(&mods_dir) {
                Ok(path) => {
                    self.push_toast(
                        false,
                        format!("Saved config & loadout backup to {}.", path.display()),
                        None,
                    );
                }
                Err(err) => self.push_toast(true, format!("Backup failed: {err}"), None),
            }
        }
        if do_export_modpack {
            let pack_name = active_match_name
                .as_deref()
                .unwrap_or("Albion Modpack");
            match export_portable_modpack_zip(&mods_dir, pack_name, self.modpack_include_mods) {
                Ok(path) => {
                    self.push_toast(
                        false,
                        format!("Exported portable modpack to {}.", path.display()),
                        None,
                    );
                }
                Err(err) => self.push_toast(true, format!("Modpack export failed: {err}"), None),
            }
        }

        if do_save {
            match save_loadout(&mods_dir, &self.loadout_name_input) {
                Ok(saved) => {
                    self.loadout_name_input.clear();
                    self.loadouts = list_loadouts(&mods_dir);
                    self.push_toast(false, format!("Saved loadout '{}'.", saved.name), None);
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if let Some(target) = share_target {
            match encode_loadout_code(&target) {
                Ok(code) => {
                    ui.ctx().copy_text(code.clone());
                    self.last_share_code = code;
                    self.push_toast(
                        false,
                        format!("Generated and copied share code for '{}'.", target.name),
                        None,
                    );
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if do_import_code {
            match import_loadout_code(&mods_dir, &self.import_share_code_input) {
                Ok(imported) => {
                    self.import_share_code_input.clear();
                    self.loadouts = list_loadouts(&mods_dir);
                    let installed_ids: Vec<String> = self
                        .report
                        .as_ref()
                        .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                        .unwrap_or_default();
                    self.loadout_preview =
                        Some(preview_loadout(&mods_dir, &imported, &installed_ids));
                    self.push_toast(
                        false,
                        format!(
                            "Imported loadout '{}'. Review preview before applying.",
                            imported.name
                        ),
                        None,
                    );
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if let Some(target) = preview_target {
            let installed_ids: Vec<String> = self
                .report
                .as_ref()
                .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                .unwrap_or_default();
            self.loadout_preview = Some(preview_loadout(&mods_dir, &target, &installed_ids));
        }

        if let Some(name) = delete_target {
            match delete_loadout(&mods_dir, &name) {
                Ok(_) => {
                    if self
                        .loadout_preview
                        .as_ref()
                        .is_some_and(|p| p.name.eq_ignore_ascii_case(&name))
                    {
                        self.loadout_preview = None;
                    }
                    self.loadouts = list_loadouts(&mods_dir);
                    self.push_toast(false, format!("Deleted loadout '{name}'."), None);
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if clear_preview {
            self.loadout_preview = None;
        }

        if do_apply {
            if let Some(preview) = self.loadout_preview.take() {
                let installed_ids: Vec<String> = self
                    .report
                    .as_ref()
                    .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                    .unwrap_or_default();
                let loadout = Loadout {
                    schema_version: LOADOUT_SCHEMA_VERSION,
                    name: preview.name.clone(),
                    off: preview.target_off,
                    load_order: preview.target_load_order,
                    pinned_versions: preview.pinned_versions,
                    configs: preview.target_configs,
                };
                match apply_full_loadout(&mods_dir, &loadout, &installed_ids) {
                    Ok(snapshot) => {
                        self.last_loadout_undo = Some((preview.name.clone(), snapshot));
                        history::record_event(
                            &mods_dir,
                            HistoryKind::LoadoutApply,
                            format!("Applied loadout '{}'", preview.name),
                        );
                        close = true;
                        self.push_toast(
                            false,
                            format!(
                                "Applied loadout '{}' (applies on next game start).",
                                preview.name
                            ),
                            None,
                        );
                        self.refresh_all();
                        self.reload_selected_mod_config();
                    }
                    Err(err) => {
                        self.push_toast(true, err.to_string(), None);
                    }
                }
            }
        }

        if do_undo {
            if let Some((last_name, snapshot)) = self.last_loadout_undo.take() {
                match restore_full_snapshot(&mods_dir, &snapshot) {
                    Ok(()) => {
                        self.loadout_preview = None;
                        close = true;
                        self.push_toast(
                            false,
                            format!("Undid loadout '{last_name}' and restored previous setup."),
                            None,
                        );
                        self.refresh_all();
                        self.reload_selected_mod_config();
                    }
                    Err(err) => {
                        self.last_loadout_undo = Some((last_name, snapshot));
                        self.push_toast(true, err.to_string(), None);
                    }
                }
            }
        }

        if close {
            self.active_page = ActivePage::Mods;
            self.loadout_preview = None;
        }
    }

    pub(crate) fn render_logs_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let close = theme::page_header(
            ui,
            p,
            "Runtime Logs",
            "Live FableExt log viewer with Prism-style crash triage, severity filtering, mod cross-filtering, and raw file open.",
            "Close logs",
        );

        let mut do_refresh = false;
        let mut do_open_raw = false;
        let mut clicked_mod_id: Option<String> = None;
        let mut disable_suspect: Option<String> = None;
        let mut open_bisector = false;

        // Prism-style Crash & Error Triage summary strip when errors/warnings reference a mod
        let triage = mod_insights::triage_log_entries(&self.log_entries);
        if !triage.is_empty() {
            let installed_enabled: std::collections::BTreeSet<String> = self
                .report
                .as_ref()
                .map(|r| {
                    r.mods
                        .iter()
                        .filter(|m| !m.player_off)
                        .map(|m| m.mod_id.clone())
                        .collect()
                })
                .unwrap_or_default();

            egui::Frame::new()
                .fill(p.coral_soft)
                .stroke(Stroke::new(1.0, p.coral.linear_multiply(0.55)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(
                            p.coral,
                            RichText::new(format!(
                                "Crash & Error Triage ({} mod(s) with issues)",
                                triage.len()
                            ))
                            .strong(),
                        );
                        if ui.small_button("Open Crash Bisector").clicked() {
                            open_bisector = true;
                        }
                    });
                    ui.add_space(4.0);
                    for item in triage.iter().take(4) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&item.mod_id)
                                    .monospace()
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if item.errors > 0 {
                                theme::badge_pill(
                                    ui,
                                    &format!("{} err", item.errors),
                                    p.coral,
                                    p.bg_deep,
                                );
                            }
                            if item.warnings > 0 {
                                theme::badge_pill(
                                    ui,
                                    &format!("{} warn", item.warnings),
                                    p.gold,
                                    p.bg_deep,
                                );
                            }
                            if ui.small_button(format!("Filter {}", item.mod_id)).clicked() {
                                clicked_mod_id = Some(item.mod_id.clone());
                            }
                            if installed_enabled.contains(&item.mod_id)
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("Disable {}", item.mod_id))
                                                .size(11.5)
                                                .color(Color32::WHITE),
                                        )
                                        .fill(Color32::from_rgb(164, 52, 56)),
                                    )
                                    .clicked()
                            {
                                disable_suspect = Some(item.mod_id.clone());
                            }
                        });
                    }
                });
            ui.add_space(6.0);
        }

        egui::Frame::new()
            .fill(p.bg_card)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Level:").color(p.text_muted));
                    let levels: [(&str, Option<LogLevel>); 5] = [
                        ("All levels", None),
                        ("DEBUG", Some(LogLevel::Debug)),
                        ("INFO", Some(LogLevel::Info)),
                        ("WARN", Some(LogLevel::Warn)),
                        ("ERROR", Some(LogLevel::Error)),
                    ];
                    for (label, lvl) in levels {
                        let selected = self.log_filter.min_level == lvl;
                        if ui.selectable_label(selected, label).clicked() {
                            self.log_filter.min_level = lvl;
                        }
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Filter logs");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.log_filter.query)
                            .desired_width(250.0)
                            .hint_text("Search message, mod ID, or FX code…"),
                    )
                    .labelled_by(lbl.id);

                    if let Some(ref mod_id) = self.log_filter.mod_id.clone() {
                        ui.colored_label(p.accent_highlight, format!("Mod: {mod_id}"));
                        if ui.small_button("Clear mod filter").clicked() {
                            self.log_filter.mod_id = None;
                        }
                    }

                    if ui.button("Refresh logs").clicked() {
                        do_refresh = true;
                    }
                    if ui.button("Open raw log").clicked() {
                        do_open_raw = true;
                    }
                });
            });

        let matching: Vec<_> = self
            .log_entries
            .iter()
            .filter(|e| self.log_filter.matches(e))
            .collect();

        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Showing {} of {} recent entries",
                matching.len(),
                self.log_entries.len()
            ))
            .size(12.0)
            .color(p.text_muted),
        );
        ui.add_space(4.0);

        if self.log_entries.is_empty() {
            egui::Frame::new()
                .fill(p.bg_card)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        "No runtime log entries found yet in FableExtMods/_runtime/logs/fablex.jsonl (or fablex.log). Launch Fable once to generate runtime logs.",
                    );
                });
        } else if matching.is_empty() {
            ui.label(RichText::new("No log entries match the current filters.").color(p.text_muted));
        } else {
            egui::Frame::new()
                .fill(p.bg_card)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::both().id_salt("logs_page_scroll").show(ui, |ui| {
                        for entry in matching {
                            ui.horizontal_wrapped(|ui| {
                                let badge_color = match entry.level {
                                    LogLevel::Error => p.coral,
                                    LogLevel::Warn => p.gold,
                                    LogLevel::Info => p.accent_highlight,
                                    LogLevel::Debug => p.text_muted,
                                };
                                ui.colored_label(
                                    badge_color,
                                    RichText::new(format!("[{}]", entry.level.label()))
                                        .monospace()
                                        .strong(),
                                );
                                if let Some(ref ts) = entry.timestamp {
                                    ui.label(RichText::new(ts).monospace().color(p.text_muted));
                                }
                                if let Some(ref code) = entry.code {
                                    ui.colored_label(p.gold, RichText::new(code).monospace());
                                }
                                if let Some(ref mod_id) = entry.mod_id {
                                    if ui
                                        .small_button(format!("mod: {mod_id}"))
                                        .on_hover_text(
                                            "Filter logs to this mod and search it in your library",
                                        )
                                        .clicked()
                                    {
                                        clicked_mod_id = Some(mod_id.clone());
                                    }
                                }
                                ui.label(&entry.message);
                            });
                        }
                    });
                });
        }

        if let Some(mod_id) = disable_suspect {
            self.request_mod_toggle(mod_id, false);
        }
        if open_bisector {
            self.active_page = ActivePage::Bisector;
            return;
        }
        if let Some(mod_id) = clicked_mod_id {
            self.log_filter.mod_id = Some(mod_id.clone());
            self.search_query = mod_id;
        }
        if do_refresh {
            self.refresh_logs();
        }
        if do_open_raw {
            let log_path = log_viewer::resolve_log_file(&mods_dir)
                .unwrap_or_else(|| mods_dir.join("_runtime").join("logs").join("fablex.jsonl"));
            if let Err(err) = self.platform.open_local_path(&log_path) {
                self.push_toast(true, err, None);
            }
        }
        if close {
            self.active_page = ActivePage::Mods;
        }
    }

    pub(crate) fn render_bisector_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let close = theme::page_header(
            ui,
            p,
            "Crash Bisector",
            "Dependency-aware binary search that isolates a crashing mod in O(log N) launches while keeping dependencies active.",
            "Close bisector",
        );

        let mut do_start = false;
        let mut verdict_click: Option<BisectVerdict> = None;
        let mut do_finish: Option<Option<String>> = None;
        let mut do_launch = false;

        ScrollArea::vertical()
            .id_salt("bisector_page_scroll")
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match &self.bisect_session {
                            None => {
                                ui.label(
                                    "Ready to start. Make sure your crashing loadout is currently active, then click below. Your original setup is automatically snapshotted and restored when finished.",
                                );
                                ui.add_space(12.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Start Crash Bisector")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    do_start = true;
                                }
                            }
                            Some(session) => {
                                let outcome = session.outcome();
                                match outcome {
                                    BisectOutcome::InProgress {
                                        test_mods,
                                        disabled_for_step,
                                        suspects,
                                        estimated_steps_left,
                                    } => {
                                        ui.label(
                                            RichText::new(format!(
                                                "Step {}  •  {} suspect(s) remaining  •  ~{} test(s) left",
                                                session.history.len() + 1,
                                                suspects.len(),
                                                estimated_steps_left
                                            ))
                                            .size(15.0)
                                            .strong()
                                            .color(p.text_primary),
                                        );
                                        ui.add_space(6.0);
                                        ui.colored_label(
                                            p.accent_highlight,
                                            format!(
                                                "Active for this probe ({}): {}",
                                                test_mods.len(),
                                                test_mods.join(", ")
                                            ),
                                        );
                                        if !disabled_for_step.is_empty() {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Temporarily disabled ({}): {}",
                                                    disabled_for_step.len(),
                                                    disabled_for_step.join(", ")
                                                ))
                                                .color(p.text_muted),
                                            );
                                        }

                                        if !session.ranked_suspects.is_empty() {
                                            ui.add_space(4.0);
                                            let top: Vec<String> = session
                                                .ranked_suspects
                                                .iter()
                                                .take(3)
                                                .map(|s| {
                                                    format!("{} (score {})", s.mod_id, s.score)
                                                })
                                                .collect();
                                            ui.label(
                                                RichText::new(format!(
                                                    "Top ranked suspects: {}",
                                                    top.join(", ")
                                                ))
                                                .color(p.text_muted),
                                            );
                                        }

                                        ui.add_space(12.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if !self.in_sample_mode
                                                && ui.button("Launch Modded to Test").clicked()
                                            {
                                                do_launch = true;
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Worked (No Crash)")
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(p.accent),
                                                )
                                                .clicked()
                                            {
                                                verdict_click = Some(BisectVerdict::Good);
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Crashed / Reproduced")
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(Color32::from_rgb(164, 48, 52)),
                                                )
                                                .clicked()
                                            {
                                                verdict_click = Some(BisectVerdict::Bad);
                                            }
                                        });
                                        ui.add_space(8.0);
                                        if ui.button("Cancel & Restore Original").clicked() {
                                            do_finish = Some(None);
                                        }
                                    }
                                    BisectOutcome::Isolated {
                                        culprit,
                                        required_ancestors,
                                        steps_taken,
                                    } => {
                                        ui.colored_label(
                                            p.coral,
                                            RichText::new(format!(
                                                "Isolated culprit: {culprit} (in {steps_taken} step(s))"
                                            ))
                                            .size(15.0)
                                            .strong(),
                                        );
                                        if !required_ancestors.is_empty() {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Required dependencies loaded with it: {}",
                                                    required_ancestors.join(", ")
                                                ))
                                                .color(p.text_muted),
                                            );
                                        }
                                        ui.add_space(10.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(
                                                            "Disable culprit & restore rest",
                                                        )
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                    )
                                                    .fill(p.accent),
                                                )
                                                .clicked()
                                            {
                                                do_finish = Some(Some(culprit.clone()));
                                            }
                                            if ui.button("Restore all original mods").clicked() {
                                                do_finish = Some(None);
                                            }
                                        });
                                    }
                                    BisectOutcome::NoSingleCulprit {
                                        detail,
                                        steps_taken,
                                    } => {
                                        ui.colored_label(
                                            p.gold,
                                            format!(
                                                "No single culprit found ({steps_taken} step(s))"
                                            ),
                                        );
                                        ui.label(detail);
                                        ui.add_space(10.0);
                                        if ui.button("Restore original mods").clicked() {
                                            do_finish = Some(None);
                                        }
                                    }
                                }
                            }
                        }
                    });
            });

        if do_start {
            match bisector::start_session(&mods_dir) {
                Ok(session) => {
                    self.bisect_session = Some(session);
                    self.push_toast(
                        false,
                        "Started Crash Bisector session. Test the staged mod subset and record whether it worked or crashed.".to_owned(),
                        None,
                    );
                    self.refresh_all();
                }
                Err(err) => {
                    self.push_toast(true, err, None);
                }
            }
        }
        if do_launch {
            self.trigger_launch(LaunchMode::Modded);
        }
        if let Some(v) = verdict_click {
            if let Some(ref mut session) = self.bisect_session {
                match bisector::record_verdict(&mods_dir, session, v) {
                    Ok(_) => self.refresh_all(),
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
        if let Some(disable_culprit) = do_finish {
            if let Some(session) = self.bisect_session.take() {
                match bisector::finish_session(&mods_dir, &session, disable_culprit.as_deref()) {
                    Ok(()) => {
                        let msg = match disable_culprit {
                            Some(ref c) => format!(
                                "Bisector finished: disabled '{c}' and restored the rest of your original loadout."
                            ),
                            None => "Bisector cancelled: restored your original loadout.".to_owned(),
                        };
                        self.push_toast(false, msg, None);
                        self.refresh_all();
                    }
                    Err(err) => {
                        self.bisect_session = Some(session);
                        self.push_toast(true, err, None);
                    }
                }
            }
        }
        if close {
            self.active_page = ActivePage::Mods;
        }
    }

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

    pub(crate) fn render_preferences_page(&mut self, ui: &mut Ui, p: &Palette) {
        let close = theme::page_header(
            ui,
            p,
            "Preferences & Shortcuts",
            "Customize appearance, mod list density, launch options, storage maintenance, and keyboard shortcuts.",
            "Close preferences",
        );

        let game_dir = self.game_dir.clone();
        let mods_dir = self.mods_dir.clone();
        let bypassed = game_dir
            .as_deref()
            .is_some_and(launcher::is_vanilla_bypassed);
        let game_running = self.is_game_running();

        let mut set_theme: Option<ThemeMode> = None;
        let mut set_accent: Option<AccentColor> = None;
        let mut set_density: Option<ViewDensity> = None;
        let mut set_scale: Option<UiScale> = None;
        let mut open_shortcuts = false;
        let mut restore_proxy = false;
        let mut clean_staging = false;
        let mut backup_zip = false;
        let mut open_mods_dir = false;

        ScrollArea::vertical()
            .id_salt("preferences_page_scroll")
            .show(ui, |ui| {
                // 1. Appearance, Accent Color & View Density
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(15, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Appearance & Density")
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(7.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Theme").size(12.5).color(p.text_secondary));
                            ui.add_space(4.0);
                            for (mode, label) in [
                                (ThemeMode::Dark, "Albion Dark"),
                                (ThemeMode::Light, "Albion Light"),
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
                                let font_id = egui::FontId::new(11.5, egui::FontFamily::Proportional);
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
                                let desired = vec2(galley.size().x + 30.0, 26.0);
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
                                        CornerRadius::same(13),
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
                                RichText::new("List density")
                                    .size(12.5)
                                    .color(p.text_secondary),
                            );
                            ui.add_space(4.0);
                            for (dens, label) in [
                                (ViewDensity::Comfortable, "Comfortable cards"),
                                (ViewDensity::Compact, "Compact rows"),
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
                                RichText::new("UI scale")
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
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            let mut auto_upd = self.auto_check_updates;
                            if theme::labeled_pill_toggle(
                                ui,
                                p,
                                &mut auto_upd,
                                "Check GitHub Releases automatically on startup",
                            )
                            .changed()
                            {
                                self.auto_check_updates = auto_upd;
                                self.notify_auto_update_changed();
                            }
                        });
                    });

                ui.add_space(8.0);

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
                    ("Lua", lua_b, p.blue),
                    ("Assets", assets_b, p.gold),
                    ("Patches", patch_b, p.purple),
                    ("Native DLL", native_b, p.coral),
                    ("Other", other_b, p.accent),
                    (
                        "Staging",
                        self.storage_summary.incoming_bytes,
                        p.text_muted,
                    ),
                ];
                let grand_total = self
                    .storage_summary
                    .total_mods_bytes
                    .saturating_add(self.storage_summary.incoming_bytes);
                let incoming_entries = self.storage_summary.incoming_entries;

                let render_storage_card = |ui: &mut Ui,
                                           clean_staging: &mut bool,
                                           backup_zip: &mut bool,
                                           open_mods_dir: &mut bool| {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Storage & Maintenance")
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
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add_enabled(
                                        !game_running
                                            && mods_dir.is_some()
                                            && incoming_entries > 0,
                                        egui::Button::new("Clean staging cache"),
                                    )
                                    .clicked()
                                {
                                    *clean_staging = true;
                                }
                                if ui
                                    .add_enabled(
                                        mods_dir.is_some(),
                                        egui::Button::new("Backup configs (.zip)"),
                                    )
                                    .clicked()
                                {
                                    *backup_zip = true;
                                }
                                if ui
                                    .add_enabled(
                                        mods_dir.is_some(),
                                        egui::Button::new("Open FableExtMods"),
                                    )
                                    .clicked()
                                {
                                    *open_mods_dir = true;
                                }
                            });
                        });
                };

                let render_launch_card = |ui: &mut Ui,
                                          launch_use_steam: &mut bool,
                                          launch_extra_args: &mut String,
                                          restore_proxy: &mut bool| {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Game Launching")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(6.0);
                            ui.checkbox(
                                launch_use_steam,
                                "Launch through Steam (steam://rungameid/2769570)",
                            );
                            ui.add_enabled_ui(!*launch_use_steam, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let lbl = ui.label("Direct exe launch arguments");
                                    ui.add(
                                        egui::TextEdit::singleline(launch_extra_args)
                                            .desired_width(210.0)
                                            .hint_text("e.g. -windowed"),
                                    )
                                    .labelled_by(lbl.id);
                                });
                            });
                            if bypassed {
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        p.gold,
                                        "Proxy status: version.dll is parked (Vanilla bypass).",
                                    );
                                    if ui.button("Restore version.dll").clicked() {
                                        *restore_proxy = true;
                                    }
                                });
                            }
                        });
                };

                if ui.available_width() >= 660.0 {
                    ui.columns(2, |cols| {
                        render_storage_card(
                            &mut cols[0],
                            &mut clean_staging,
                            &mut backup_zip,
                            &mut open_mods_dir,
                        );
                        render_launch_card(
                            &mut cols[1],
                            &mut self.launch_use_steam,
                            &mut self.launch_extra_args,
                            &mut restore_proxy,
                        );
                    });
                } else {
                    render_storage_card(
                        ui,
                        &mut clean_staging,
                        &mut backup_zip,
                        &mut open_mods_dir,
                    );
                    ui.add_space(8.0);
                    render_launch_card(
                        ui,
                        &mut self.launch_use_steam,
                        &mut self.launch_extra_args,
                        &mut restore_proxy,
                    );
                }

                ui.add_space(8.0);

                // 4. Keyboard Shortcuts Guide (compact 2-column Apple reference grid)
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(14, 11))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Keyboard Shortcuts")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if ui.small_button("Open ? cheat-sheet").clicked() {
                                open_shortcuts = true;
                            }
                        });
                        ui.add_space(6.0);
                        let shortcuts = [
                            ("Ctrl + K", "Spotlight Command Palette"),
                            ("Ctrl + F", "Focus mod search bar"),
                            ("Ctrl + Z", "Undo last switch or reorder"),
                            ("↑ / ↓", "Select previous / next mod"),
                            ("Space", "Toggle selected mod on or off"),
                            ("Alt + ↑ / ↓", "Move mod up / down in load order"),
                            ("Delete", "Remove selected managed mod"),
                        ];
                        if ui.available_width() >= 580.0 {
                            for pair in shortcuts.chunks(2) {
                                ui.columns(2, |cols| {
                                    for (ci, (keys, desc)) in pair.iter().enumerate() {
                                        cols[ci].horizontal_wrapped(|ui| {
                                            theme::badge_pill(
                                                ui,
                                                keys,
                                                p.accent_highlight,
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
                                    theme::badge_pill(ui, keys, p.accent_highlight, p.bg_input);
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
        if open_shortcuts {
            self.shortcuts_overlay_open = true;
        }
        if restore_proxy {
            if let Some(ref dir) = game_dir {
                match launcher::prepare_launch_mode(dir, LaunchMode::Modded) {
                    Ok(_) => {
                        self.push_toast(
                            false,
                            "Restored version.dll from Vanilla bypass mode.".to_owned(),
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not restore version.dll: {err}"), None);
                    }
                }
            }
        }
        if clean_staging {
            if let Some(ref dir) = mods_dir {
                match mod_insights::clean_incoming_staging(dir) {
                    Ok(n) => {
                        self.push_toast(
                            false,
                            format!("Cleaned {n} stale staging entry/entries from _incoming/."),
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
        if backup_zip {
            if let Some(ref dir) = mods_dir {
                match export_config_backup_zip(dir) {
                    Ok(path) => {
                        self.push_toast(
                            false,
                            format!("Saved config & loadout backup to {}.", path.display()),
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
        if close {
            self.active_page = ActivePage::Mods;
        }
    }

    pub(crate) fn render_doctor_page(&mut self, ui: &mut Ui, p: &Palette) {
        let close = theme::page_header(
            ui,
            p,
            "FableExt Doctor",
            "Offline health check across Fable binaries, version.dll proxy, ID table, and mod manifests.",
            "Close doctor",
        );

        let text = self.doctor_report_text.clone().unwrap_or_default();
        let mut do_rerun = false;

        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("Copy report").strong().color(Color32::WHITE))
                        .fill(p.accent),
                )
                .clicked()
            {
                ui.ctx().copy_text(text.clone());
                self.push_toast(false, "Copied doctor report to clipboard.".to_owned(), None);
            }
            if ui.button("Re-run doctor").clicked() {
                do_rerun = true;
            }
        });
        ui.add_space(8.0);

        egui::Frame::new()
            .fill(p.bg_card)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::both()
                    .id_salt("doctor_page_scroll")
                    .show(ui, |ui| {
                        ui.label(RichText::new(&text).monospace().color(p.text_primary));
                    });
            });

        if do_rerun {
            self.run_doctor_now();
        }
        if close {
            self.active_page = ActivePage::Mods;
            self.doctor_report_text = None;
        }
    }

    pub(crate) fn render_updates_page(&mut self, ui: &mut Ui, p: &Palette) {
        let current_ver = Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            major: 0,
            minor: 1,
            patch: 0,
        });
        let game_running = self.is_game_running();

        let close = theme::page_header(
            ui,
            p,
            "Updates & Integrity Verification",
            &format!(
                "Fable Mod Manager v{current_ver}  •  FableExt {}  •  Verified GitHub Releases + offline SHA-256",
                self.fablex_version
            ),
            "Close updates",
        );

        let repo_slug = self
            .update_backend
            .as_ref()
            .map_or(DEFAULT_GITHUB_REPO, |b| b.repo_slug())
            .to_owned();
        let has_backend = self.update_backend.is_some();

        let mut do_check_updates = false;
        let mut install_release: Option<RemoteRelease> = None;
        let mut do_relaunch_exe: Option<PathBuf> = None;

        let mut pick_package = false;
        let mut pick_manifest = false;
        let mut do_load_manifest = false;
        let mut do_verify = false;
        let mut do_apply = false;

        ScrollArea::vertical()
            .id_salt("updates_page_scroll")
            .show(ui, |ui| {
                // 1. Automatic GitHub Releases Card (compact single-header bar when idle)
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(13, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Automatic Updates")
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            theme::badge_pill(
                                ui,
                                &format!("github.com/{repo_slug}"),
                                p.text_secondary,
                                p.bg_input,
                            );
                            let can_check =
                                has_backend && !self.updater.checking && !self.updater.installing;
                            if ui
                                .add_enabled(
                                    can_check,
                                    egui::Button::new(
                                        RichText::new(if self.updater.checking {
                                            "Checking GitHub…"
                                        } else {
                                            "Check for Updates"
                                        })
                                        .size(12.0)
                                        .strong()
                                        .color(if can_check {
                                            Color32::WHITE
                                        } else {
                                            p.text_muted
                                        }),
                                    )
                                    .fill(if can_check { p.accent } else { p.bg_input })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .on_disabled_hover_text(if !has_backend {
                                    "Online update backend is not attached in this environment."
                                } else {
                                    "An update operation is already in progress."
                                })
                                .clicked()
                            {
                                do_check_updates = true;
                            }

                            let mut auto_chk = self.auto_check_updates;
                            if theme::labeled_pill_toggle(
                                ui,
                                p,
                                &mut auto_chk,
                                "Check automatically on startup",
                            )
                            .changed()
                            {
                                self.auto_check_updates = auto_chk;
                                self.notify_auto_update_changed();
                            }

                            if self.updater.checking {
                                theme::badge_pill(ui, "Checking…", p.blue, p.blue_soft);
                            } else if self.updater.installing {
                                theme::badge_pill(
                                    ui,
                                    "Downloading & verifying SHA-256…",
                                    p.gold,
                                    p.gold_soft,
                                );
                            } else if let Some(ref inst) = self.updater.installed_update {
                                theme::badge_pill(
                                    ui,
                                    &format!("Ready: v{}", inst.version),
                                    p.accent_highlight,
                                    p.accent_soft,
                                );
                            } else if let Some(ref rel) = self.updater.available_release {
                                theme::badge_pill(
                                    ui,
                                    &format!("Update available: v{}", rel.version),
                                    p.accent_highlight,
                                    p.accent_soft,
                                );
                            } else if self.updater.up_to_date_checked {
                                theme::badge_pill(
                                    ui,
                                    &format!("Up to date (v{current_ver})"),
                                    p.accent_highlight,
                                    p.accent_soft,
                                );
                            }
                        });

                        if let Some(ref err) = self.updater.remote_error {
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(err).size(12.0).color(p.gold));
                                });
                        }

                        if let Some(ref inst) = self.updater.installed_update.clone() {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(p.accent_soft)
                                .stroke(Stroke::new(1.0, p.accent.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(format!(
                                            "Fable Mod Manager v{} was SHA-256 verified and installed!",
                                            inst.version
                                        ))
                                        .strong()
                                        .color(p.accent_highlight),
                                    );
                                    ui.add_space(5.0);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(format!(
                                                    "Restart & Launch v{}",
                                                    inst.version
                                                ))
                                                .strong()
                                                .color(Color32::WHITE),
                                            )
                                            .fill(p.accent)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(8)),
                                        )
                                        .clicked()
                                    {
                                        do_relaunch_exe = Some(inst.exe_path.clone());
                                    }
                                });
                        } else if let Some(ref rel) = self.updater.available_release.clone() {
                            ui.add_space(8.0);
                            egui::Frame::new()
                                .fill(p.bg_input)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&rel.title)
                                                .size(13.5)
                                                .strong()
                                                .color(p.text_primary),
                                        );
                                        theme::badge_pill(
                                            ui,
                                            &format!("v{current_ver} → v{}", rel.version),
                                            p.accent_highlight,
                                            p.accent_soft,
                                        );
                                        if rel.asset_size_bytes > 0 {
                                            theme::badge_pill(
                                                ui,
                                                &format_bytes(rel.asset_size_bytes),
                                                p.text_secondary,
                                                p.bg_card,
                                            );
                                        }
                                    });
                                    if !rel.body.is_empty() {
                                        ui.add_space(4.0);
                                        let preview = if rel.body.len() > 420 {
                                            format!("{}…", &rel.body[..420])
                                        } else {
                                            rel.body.clone()
                                        };
                                        ui.label(
                                            RichText::new(preview)
                                                .size(11.8)
                                                .color(p.text_secondary),
                                        );
                                    }
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        let can_install = !game_running
                                            && !self.updater.installing
                                            && rel.sha256_download_url.is_some();
                                        if ui
                                            .add_enabled(
                                                can_install,
                                                egui::Button::new(
                                                    RichText::new(format!(
                                                        "Download, Verify & Install v{}",
                                                        rel.version
                                                    ))
                                                    .strong()
                                                    .color(if can_install {
                                                        Color32::WHITE
                                                    } else {
                                                        p.text_muted
                                                    }),
                                                )
                                                .fill(if can_install {
                                                    p.accent
                                                } else {
                                                    p.bg_card
                                                })
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(8)),
                                            )
                                            .on_disabled_hover_text(if game_running {
                                                "Close Fable before installing an update."
                                            } else if rel.sha256_download_url.is_none() {
                                                "Release is missing a companion .sha256 manifest required for verified auto-install."
                                            } else {
                                                "Update installation is already running."
                                            })
                                            .clicked()
                                        {
                                            install_release = Some(rel.clone());
                                        }
                                        if !rel.html_url.is_empty() {
                                            ui.hyperlink_to("View on GitHub ↗", &rel.html_url);
                                        }
                                    });
                                });
                        }
                    });

                ui.add_space(6.0);
                // 2. Manual Offline SHA-256 Verification & Atomic Apply Card
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(13, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Manual Offline SHA-256 Verification")
                                .size(13.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Candidate version");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.candidate_version)
                                    .desired_width(140.0)
                                    .hint_text("e.g. 0.2.0"),
                            )
                            .labelled_by(lbl.id);

                            let trimmed = self.updater.candidate_version.trim();
                            if !trimmed.is_empty() {
                                match Version::parse(trimmed) {
                                    Some(cand) if cand.is_newer_than(current_ver) => {
                                        ui.colored_label(
                                            p.accent_highlight,
                                            format!("Update available (v{cand} > v{current_ver})"),
                                        );
                                    }
                                    Some(cand) if cand == current_ver => {
                                        ui.colored_label(p.blue, format!("Up to date (v{cand})"));
                                    }
                                    Some(cand) => {
                                        ui.colored_label(
                                            p.gold,
                                            format!("Older version (v{cand} < v{current_ver})"),
                                        );
                                    }
                                    None => {
                                        ui.colored_label(
                                            p.coral,
                                            "Enter a valid version like 0.2.0 or v0.2.0",
                                        );
                                    }
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Update package path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.package_path)
                                    .desired_width(300.0)
                                    .hint_text("Path to downloaded archive or binary"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Browse package…").clicked() {
                                pick_package = true;
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Checksum manifest path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.manifest_path)
                                    .desired_width(240.0)
                                    .hint_text("Optional .sha256 file"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Browse .sha256…").clicked() {
                                pick_manifest = true;
                            }
                            if ui.button("Load manifest").clicked() {
                                do_load_manifest = true;
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Expected SHA-256");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.expected_sha256)
                                    .desired_width(320.0)
                                    .hint_text("64-character hex digest (optional to compute only)"),
                            )
                            .labelled_by(lbl.id);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Verify SHA-256")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                do_verify = true;
                            }
                        });

                        if let Some(ref res) = self.updater.verification {
                            ui.add_space(4.0);
                            let (fill, col) = if res.verified {
                                (p.accent_soft, p.accent_highlight)
                            } else {
                                (p.coral_soft, p.coral)
                            };
                            egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0, col.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.colored_label(col, RichText::new(&res.summary).strong());
                                    ui.label(
                                        RichText::new(format!("SHA-256: {}", res.actual_hex))
                                            .size(11.5)
                                            .monospace(),
                                    );
                                });
                        }

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);

                        let can_apply = !game_running
                            && !self.updater.target_path.trim().is_empty()
                            && self
                                .updater
                                .verification
                                .as_ref()
                                .is_some_and(|v| v.verified);
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Target file path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.updater.target_path)
                                    .desired_width(280.0)
                                    .hint_text(
                                        "Optional target file to replace atomically (.bak kept)",
                                    ),
                            )
                            .labelled_by(lbl.id);
                            if ui
                                .add_enabled(can_apply, egui::Button::new("Apply verified update"))
                                .on_disabled_hover_text(
                                    "Verify the package SHA-256 against an expected hash and enter a target path first (while the game is closed).",
                                )
                                .clicked()
                            {
                                do_apply = true;
                            }
                        });
                    });
            });

        if do_check_updates {
            self.start_remote_update_check(ui.ctx(), false);
        }
        if let Some(rel) = install_release {
            self.start_remote_update_install(ui.ctx(), rel);
        }
        if let Some(exe_path) = do_relaunch_exe {
            if let Some(ref backend) = self.update_backend.clone() {
                match backend.relaunch_exe(&exe_path) {
                    Ok(()) => {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(err) => {
                        self.push_toast(true, err, None);
                    }
                }
            }
        }

        if pick_package {
            if let Some(path) = self
                .platform
                .pick_any_file("Choose downloaded update package")
            {
                self.updater.package_path = path.display().to_string();
                self.updater.verification = None;
            }
        }

        if pick_manifest {
            if let Some(path) = self.platform.pick_any_file("Choose .sha256 checksum file") {
                self.updater.manifest_path = path.display().to_string();
                do_load_manifest = true;
            }
        }

        if do_load_manifest {
            let manifest_p = PathBuf::from(self.updater.manifest_path.trim());
            let pkg_p = PathBuf::from(self.updater.package_path.trim());
            let filename = pkg_p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if filename.is_empty() {
                self.push_toast(
                    true,
                    "Choose the update package path before loading its checksum from a .sha256 manifest.".to_owned(),
                    None,
                );
            } else {
                match fs::read_to_string(&manifest_p) {
                    Ok(content) => {
                        if let Some(hash) = updater::parse_sha256_manifest(&content, filename) {
                            self.updater.expected_sha256 = hash;
                            self.push_toast(
                                false,
                                format!("Loaded expected SHA-256 for '{filename}'."),
                                None,
                            );
                        } else {
                            self.push_toast(
                                true,
                                format!(
                                    "No matching SHA-256 entry for '{filename}' found in manifest."
                                ),
                                None,
                            );
                        }
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not read manifest: {err}"), None);
                    }
                }
            }
        }

        if do_verify {
            let pkg_p = PathBuf::from(self.updater.package_path.trim());
            let expected = self.updater.expected_sha256.trim().to_owned();
            if pkg_p.as_os_str().is_empty() {
                self.push_toast(
                    true,
                    "Enter or browse an update package path.".to_owned(),
                    None,
                );
            } else if expected.is_empty() {
                match updater::sha256_file_hex(&pkg_p) {
                    Ok(actual) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: false,
                            actual_hex: actual,
                            summary:
                                "Computed file digest (enter Expected SHA-256 to verify a match)."
                                    .to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not hash package: {err}"), None);
                    }
                }
            } else {
                match (
                    updater::sha256_file_hex(&pkg_p),
                    updater::verify_sha256(&pkg_p, &expected),
                ) {
                    (Ok(actual), Ok(true)) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: true,
                            actual_hex: actual,
                            summary: "SHA-256 verified — package matches expected checksum."
                                .to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    (Ok(actual), Ok(false)) => {
                        self.updater.verification = Some(VerificationResult {
                            verified: false,
                            actual_hex: actual,
                            summary: "SHA-256 mismatch — do not apply this file.".to_owned(),
                            package_path: pkg_p,
                        });
                    }
                    (Err(err), _) | (_, Err(err)) => {
                        self.push_toast(true, format!("Could not verify package: {err}"), None);
                    }
                }
            }
        }

        if do_apply {
            if let Some(ref res) = self.updater.verification {
                if res.verified {
                    let target = Path::new(self.updater.target_path.trim());
                    match updater::apply_with_backup(&res.package_path, target) {
                        Ok(Some(bak)) => {
                            self.updater.verification = None;
                            self.push_toast(
                                false,
                                format!(
                                    "Applied verified update to {} (rollback backup saved at {}).",
                                    target.display(),
                                    bak.display()
                                ),
                                None,
                            );
                        }
                        Ok(None) => {
                            self.updater.verification = None;
                            self.push_toast(
                                false,
                                format!("Applied verified update to {}.", target.display()),
                                None,
                            );
                        }
                        Err(err) => {
                            self.push_toast(true, format!("Could not apply update: {err}"), None);
                        }
                    }
                }
            }
        }

        if close {
            self.active_page = ActivePage::Mods;
        }
    }

    pub(crate) fn render_launch_options_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.launch_options_open {
            return;
        }
        let game_dir = self.game_dir.clone();
        let bypassed = game_dir
            .as_deref()
            .is_some_and(launcher::is_vanilla_bypassed);
        let mut close = false;
        let mut restore_proxy = false;

        egui::Window::new("Launch Options")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([440.0, 220.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.checkbox(
                    &mut self.launch_use_steam,
                    "Launch through Steam (steam://rungameid/2769570)",
                );
                ui.weak("Uncheck to launch Fable.exe directly with custom arguments.");
                ui.add_space(6.0);

                ui.add_enabled_ui(!self.launch_use_steam, |ui| {
                    let lbl = ui.label("Extra launch arguments");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.launch_extra_args)
                            .desired_width(320.0)
                            .hint_text("e.g. -windowed"),
                    )
                    .labelled_by(lbl.id);
                });

                ui.separator();
                if bypassed {
                    ui.colored_label(
                        p.gold,
                        "Proxy status: version.dll is currently parked in Vanilla bypass mode (version.dll.fmm-disabled).",
                    );
                    if ui.button("Restore version.dll").clicked() {
                        restore_proxy = true;
                    }
                } else {
                    ui.label("Proxy status: normal (Modded ready if version.dll is installed).");
                }

                ui.add_space(8.0);
                if ui.button("Close launch options").clicked() {
                    close = true;
                }
            });

        if restore_proxy {
            if let Some(ref dir) = game_dir {
                match launcher::prepare_launch_mode(dir, LaunchMode::Modded) {
                    Ok(true) => {
                        self.push_toast(
                            false,
                            "Restored version.dll from Vanilla bypass mode.".to_owned(),
                            None,
                        );
                        self.refresh_all();
                    }
                    Ok(false) => {}
                    Err(err) => {
                        self.push_toast(true, format!("Could not restore version.dll: {err}"), None);
                    }
                }
            }
        }

        if close {
            self.launch_options_open = false;
        }
    }

    pub(crate) fn render_vanilla_restore_confirm_modal(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
    ) {
        if !self.confirm_vanilla_restore_open {
            return;
        }
        let mut do_confirm = false;
        let mut do_cancel = false;

        egui::Window::new("Clean Vanilla Restore?")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([450.0, 210.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("This will safely unmount your modded setup to pure vanilla:")
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "• Parks version.dll → version.dll.fmm-disabled\n• Snapshots switches and load order for one-click re-mount\n• Clears active load order, bisect session, and stale _incoming/ staging\n• Keeps every installed mod folder and _config/*.toml untouched",
                    )
                    .color(p.text_secondary),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirm Clean Vanilla Restore")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(168, 52, 56)),
                        )
                        .clicked()
                    {
                        do_confirm = true;
                    }
                    if ui.button("Cancel vanilla restore").clicked() {
                        do_cancel = true;
                    }
                });
            });

        if do_cancel {
            self.confirm_vanilla_restore_open = false;
        } else if do_confirm {
            self.confirm_vanilla_restore_open = false;
            self.execute_clean_vanilla_restore();
        }
    }

    pub(crate) fn render_disable_guard_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((mod_id, name, dependents)) = self.pending_disable_guard.clone() else {
            return;
        };
        let mut disable_all = false;
        let mut disable_only = false;
        let mut cancel = false;

        egui::Window::new("Active Dependents Warning")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_size([450.0, 190.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!(
                        "'{name}' ({mod_id}) is required by {} active mod(s):",
                        dependents.len()
                    ))
                    .strong()
                    .color(p.gold),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(dependents.join(", "))
                        .monospace()
                        .color(p.text_primary),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Disabling this mod alone will stop dependent mods from loading cleanly on the next launch.",
                    )
                    .size(12.0)
                    .color(p.text_secondary),
                );
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Disable with dependents")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(168, 52, 56)),
                        )
                        .clicked()
                    {
                        disable_all = true;
                    }
                    if ui.button(format!("Disable only {mod_id}")).clicked() {
                        disable_only = true;
                    }
                    if ui.button("Cancel disable").clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel {
            self.pending_disable_guard = None;
        } else if disable_all {
            self.pending_disable_guard = None;
            let mut ids = vec![mod_id];
            ids.extend(dependents);
            self.apply_bulk_mod_switch(&ids, false, "disable mod & dependents");
        } else if disable_only {
            self.pending_disable_guard = None;
            self.commit_single_mod_toggle(mod_id, false);
        }
    }

    pub(crate) fn render_command_palette_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.command_palette_open {
            return;
        }

        let has_ready_mods = self.has_ready_mods_dir();
        let needle = self.command_palette_query.trim().to_ascii_lowercase();
        let next_theme_label = match self.theme_mode() {
            ThemeMode::Dark => "Switch to Albion Light theme",
            ThemeMode::Light => "Switch to Albion Dark theme",
        };
        let next_density_label = match self.view_density() {
            ViewDensity::Comfortable => "Switch to Compact row density",
            ViewDensity::Compact => "Switch to Comfortable card density",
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
                items.push((
                    "Go to Data & Conflicts".to_owned(),
                    "Page",
                    Icon::DataTree,
                    PaletteCommand::Navigate(ActivePage::DataConflicts),
                ));
                items.push((
                    "Go to Runtime Logs".to_owned(),
                    "Page",
                    Icon::Logs,
                    PaletteCommand::Navigate(ActivePage::Logs),
                ));
                items.push((
                    "Go to Crash Bisector".to_owned(),
                    "Page",
                    Icon::Bisector,
                    PaletteCommand::Navigate(ActivePage::Bisector),
                ));
                items.push((
                    "Go to Tools".to_owned(),
                    "Page",
                    Icon::Tools,
                    PaletteCommand::Navigate(ActivePage::Tools),
                ));
                items.push((
                    "Run Performance Self-Benchmark & Impact Analyzer".to_owned(),
                    "Tool",
                    Icon::Doctor,
                    PaletteCommand::OpenToolsTab(ToolsTab::Benchmark),
                ));
                items.push((
                    "Open Downloads Shelf & Archive Scanner".to_owned(),
                    "Tool",
                    Icon::Folder,
                    PaletteCommand::OpenToolsTab(ToolsTab::Downloads),
                ));
                items.push((
                    "Open Change History (Time Machine)".to_owned(),
                    "Tool",
                    Icon::Refresh,
                    PaletteCommand::OpenToolsTab(ToolsTab::History),
                ));
                items.push((
                    "Open Security & Integrity Auditor".to_owned(),
                    "Tool",
                    Icon::Doctor,
                    PaletteCommand::OpenToolsTab(ToolsTab::Security),
                ));
                items.push((
                    "Open Mod Creator & Packaging Wizard".to_owned(),
                    "Tool",
                    Icon::Tools,
                    PaletteCommand::OpenToolsTab(ToolsTab::ModCreator),
                ));
                items.push((
                    "Auto-sort load order by dependencies".to_owned(),
                    "Action",
                    Icon::Refresh,
                    PaletteCommand::AutoSortOrder,
                ));
                items.push((
                    "Copy Markdown modlist".to_owned(),
                    "Export",
                    Icon::Loadouts,
                    PaletteCommand::CopyMarkdownModlist,
                ));
                items.push((
                    "Backup configs & loadouts (.zip)".to_owned(),
                    "Backup",
                    Icon::Folder,
                    PaletteCommand::BackupConfigsZip,
                ));
            }
            items.push((
                "Go to Preferences".to_owned(),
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
                        "Re-mount modded setup".to_owned(),
                        "Vanilla",
                        Icon::Play,
                        PaletteCommand::RemountModded,
                    ));
                } else {
                    items.push((
                        "Clean Vanilla Restore".to_owned(),
                        "Vanilla",
                        Icon::Tools,
                        PaletteCommand::CleanVanillaPrompt,
                    ));
                }
            }
        }
        items.push((
            "Run FableExt Doctor".to_owned(),
            "Page",
            Icon::Doctor,
            PaletteCommand::Navigate(ActivePage::Doctor),
        ));
        items.push((
            "Updates & SHA-256 Verification".to_owned(),
            "Page",
            Icon::Updates,
            PaletteCommand::Navigate(ActivePage::Updates),
        ));
        if self.update_backend.is_some() {
            items.push((
                "Check for App Updates (GitHub Releases)".to_owned(),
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
            "Keyboard Shortcuts Cheat-Sheet (?)".to_owned(),
            "Help",
            Icon::Preferences,
            PaletteCommand::OpenShortcuts,
        ));

        // Global Mod Settings Search inside Spotlight!
        if !needle.is_empty() {
            for hit in global_config::search_global_configs(&self.global_config_index, &needle, 6) {
                items.push((
                    format!(
                        "Setting: {} › {} ({})",
                        hit.mod_name, hit.qualified_key, hit.current_display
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
                let verb = if m.player_off { "Enable" } else { "Disable" };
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
            .filter(|(_, (title, kind, _, _))| {
                needle.is_empty()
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
                ui.set_min_width(480.0);
                // Spotlight Header Caption + ESC pill
                let mut search_lbl_id = egui::Id::NULL;
                ui.horizontal(|ui| {
                    let lbl = ui.label(
                        RichText::new("Command search")
                            .size(11.0)
                            .strong()
                            .color(p.text_muted),
                    );
                    search_lbl_id = lbl.id;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("ESC")
                                        .size(10.5)
                                        .strong()
                                        .color(p.text_muted),
                                )
                                .fill(p.bg_card)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_text("Close Spotlight palette")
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
                        .max_height(265.0)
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
                            .size(11.0)
                            .color(p.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Close palette")
                                        .size(11.5)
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
                PaletteCommand::OpenToolsTab(tab) => {
                    self.tools.tab = tab;
                    self.navigate_to_page(ActivePage::Tools);
                }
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
                PaletteCommand::CopyMarkdownModlist => {
                    let entries = self.ordered_mod_entries();
                    ctx.copy_text(mod_insights::export_modlist_markdown(&entries, false));
                    self.push_toast(
                        false,
                        "Copied Markdown modlist table to clipboard.".to_owned(),
                        None,
                    );
                }
                PaletteCommand::BackupConfigsZip => {
                    if let Some(ref mods_dir) = self.mods_dir.clone() {
                        match export_config_backup_zip(mods_dir) {
                            Ok(path) => self.push_toast(
                                false,
                                format!("Saved config backup to {}.", path.display()),
                                None,
                            ),
                            Err(err) => {
                                self.push_toast(true, format!("Backup failed: {err}"), None)
                            }
                        }
                    }
                }
                PaletteCommand::Refresh => self.refresh_all(),
                PaletteCommand::LaunchOptions => self.launch_options_open = true,
                PaletteCommand::CleanVanillaPrompt => {
                    self.active_page = ActivePage::Tools;
                    self.tools.tab = ToolsTab::CleanVanilla;
                    self.confirm_vanilla_restore_open = true;
                }
                PaletteCommand::RemountModded => self.execute_remount_modded(),
                PaletteCommand::CheckForUpdates => {
                    self.navigate_to_page(ActivePage::Updates);
                    self.start_remote_update_check(ctx, false);
                }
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
