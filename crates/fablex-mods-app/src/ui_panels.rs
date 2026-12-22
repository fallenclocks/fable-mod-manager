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
use crate::hash_cache::HashMode;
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
use crate::save_backups_ui::SaveBackupsState;
use crate::support_bundle;
use crate::theme::{self, AccentColor, Icon, Palette, ThemeMode, UiScale, ViewDensity};
use crate::updater::{
    self, InstalledUpdate, RemoteRelease, Version, DEFAULT_GITHUB_REPO,
};

mod bisector_page;
mod command_palette;
mod dialogs;
mod doctor_page;
mod loadouts_page;
mod logs_page;
mod preferences_page;
mod tools_page;
mod updates_page;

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
    pub(crate) save_backups: SaveBackupsState,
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
            save_backups: SaveBackupsState::default(),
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
