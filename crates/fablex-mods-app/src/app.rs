//! Core `egui` / `eframe` application state and UI for `Fable Mod Manager` / `FableExt Mods` (`#287`).
//!
//! Styled with the dual **Albion Dark (Obsidian & Emerald)** and **Albion Light (Warm Parchment)**
//! design system ([`crate::theme`]): collapsible labeled navigation sidebar, full-page workspaces
//! (`Mods`, `Loadouts`, `Data & Conflicts`, `Logs`, `Bisector`, `Tools`, `Doctor`, `Updates`,
//! `Preferences`), Pre-Flight Launch Readiness popover, Quick Loadout Switcher, `Ctrl+K` Command
//! Palette, floating bottom-right Toast Stack with inline `Ctrl+Z` Undo, Visual Mod Emblem cards
//! with Comfortable/Compact density & sorting, right-click context menus, Safe Disable Guard,
//! colored category separators with batch controls, Live Health Summary Strip, format-tier pills,
//! favorites & notes, live drag-and-drop overlay, and Clean Vanilla Restore.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use egui::{
    pos2, vec2, Align, Color32, CornerRadius, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
};
use fablex_cli::codes;
use fablex_cli::commands::doctor::{format_report_text, run_doctor, DoctorOptions, Status};
use fablex_cli::ModManager;
use fablex_install::{
    clear_load_order, commit_install, compute_dependency_graph, enable_with_dependencies,
    find_matching_loadout, inspect_mod_dependencies, list_loadouts, list_mods, load_layout,
    load_mods_state, prepare_install, preview_loadout, read_load_order_ids, remove_mod,
    save_layout, save_load_order, set_mod_enabled, ArchiveLimits, CategorySeparator, CommitOptions,
    DependencyGraph, InstallOutcome, InstallPlan, LoadOrderPin, Loadout, LoadoutPreview,
    LoadoutUndoSnapshot, ModLayout, ModListEntry, ModListReport, ModLoadState, PlannedPayload,
};
use fablex_scene::{BisectSessionState, ModTrustLevel, Severity};

use crate::bisector;
use crate::bootstrap::{self, InstallStatus};
use crate::config_editor::ModConfigDocument;
use crate::conflicts::{self, ConflictReport, ConflictScanMod};
use crate::cosave_guard;
use crate::data_explorer::DataExplorerState;
use crate::diff_view::{self, FileDiffResult, TextPreview};
use crate::discovery::{self, DiscoveredInstall};
use crate::global_config::{self, GlobalConfigHit};
use crate::history::{self, HistoryEntry, HistoryKind};
use crate::inspector::InspectorTab;
use crate::install_diff::{self, ModUpdateDiff};
use crate::ipc::IpcServer;
use crate::launcher::{self, LaunchMode};
use crate::log_viewer::{self, LogEntry, LogFilter, LogLevel};
use crate::mod_formats::{self, ModFormatTag};
use crate::mod_insights::{
    self, evaluate_launch_readiness, format_bytes, CheckState, ReadinessInput, StorageSummary,
    UndoEntry,
};
use crate::power_tools;
use crate::theme::{
    self, AccentColor, Icon, Palette, ThemeMode, ToastAction, ToastItem, UiScale, ViewDensity,
};
use crate::ui_panels::{ToolsModalState, ToolsTab, UpdaterModalState};
use crate::update_shield::{self, GameUpdateStatus};
use crate::updater::{
    self, InstalledUpdate, RemoteRelease, UpdateBackend, UpdateCheckOutcome, Version,
};
use crate::vanilla_restore;
use crate::win_shell;

type SampleLibraryOpener = Box<dyn FnMut() -> Result<PathBuf, String>>;
type GameDirChangedCallback = Box<dyn FnMut(&Path)>;
type ThemeChangedCallback = Box<dyn FnMut(ThemeMode)>;
type AccentChangedCallback = Box<dyn FnMut(AccentColor)>;
type DensityChangedCallback = Box<dyn FnMut(ViewDensity)>;
type ScaleChangedCallback = Box<dyn FnMut(UiScale)>;
type AutoUpdateChangedCallback = Box<dyn FnMut(bool)>;

pub(crate) enum UpdateWorkerEvent {
    CheckFinished {
        silent: bool,
        result: Result<UpdateCheckOutcome, String>,
    },
    InstallFinished(Result<InstalledUpdate, String>),
}

/// Active full-page workspace selected in the sidebar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ActivePage {
    Home,
    #[default]
    Mods,
    Loadouts,
    DataConflicts,
    Logs,
    Bisector,
    Tools,
    Doctor,
    Updates,
    Preferences,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModListFilter {
    All,
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ModSortMode {
    #[default]
    LoadOrder,
    NameAsc,
    ConflictsDesc,
    SizeDesc,
    RecentDesc,
}

impl ModSortMode {
    const fn label(self) -> &'static str {
        match self {
            Self::LoadOrder => "Load order",
            Self::NameAsc => "Name (A–Z)",
            Self::ConflictsDesc => "Most conflicts",
            Self::SizeDesc => "Disk size",
            Self::RecentDesc => "Recently installed",
        }
    }
}

/// Abstraction over native shell pickers, discovery, launching, and folder/file openers so
/// `egui_kittest` tests can drive every workflow deterministically without opening OS modal dialogs
/// or spawning external game processes.
pub trait AppPlatform: std::fmt::Debug {
    /// Opens a file picker for a mod `.zip` archive or `fablex-ids.json`.
    fn pick_mod_archive(&mut self) -> Option<PathBuf>;
    /// Opens a folder picker for an unpacked mod folder.
    fn pick_mod_folder(&mut self) -> Option<PathBuf>;
    /// Opens a local folder or log file in Explorer / default viewer.
    fn open_local_path(&mut self, path: &Path) -> Result<(), String>;
    /// Opens a folder picker for a *Fable* installation or `FableExtMods` folder.
    fn pick_game_folder(&mut self) -> Option<PathBuf> {
        None
    }
    /// Opens a file picker for update packages, `.sha256` manifests, `.fxcs` saves, or profiles.
    fn pick_any_file(&mut self, _title: &str) -> Option<PathBuf> {
        None
    }
    /// Launches *Fable* in the requested [`LaunchMode`].
    fn launch_game(
        &mut self,
        _game_dir: &Path,
        _mode: LaunchMode,
        _use_steam: bool,
        _extra_args: &[String],
    ) -> Result<(), String> {
        Err("Launching the game is not available in this platform backend.".to_owned())
    }
    /// Discovers *Fable* installations across supported storefronts.
    fn discover_installs(&mut self) -> Vec<DiscoveredInstall> {
        Vec::new()
    }
}

/// Production Windows shell implementation backed by Win32 COM dialogs, `ShellExecuteW`,
/// storefront discovery, and [`crate::launcher::launch`].
#[derive(Debug, Default)]
pub struct WinShellPlatform;

impl AppPlatform for WinShellPlatform {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        win_shell::pick_mod_archive()
    }

    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        win_shell::pick_mod_folder()
    }

    fn open_local_path(&mut self, path: &Path) -> Result<(), String> {
        win_shell::open_local_path(path)
    }

    fn pick_game_folder(&mut self) -> Option<PathBuf> {
        win_shell::pick_game_folder()
    }

    fn pick_any_file(&mut self, title: &str) -> Option<PathBuf> {
        win_shell::pick_any_file(title)
    }

    fn launch_game(
        &mut self,
        game_dir: &Path,
        mode: LaunchMode,
        use_steam: bool,
        extra_args: &[String],
    ) -> Result<(), String> {
        launcher::launch(game_dir, mode, use_steam, extra_args)
            .map_err(|err| format!("Could not launch Fable ({}): {err}", mode.label()))
    }

    fn discover_installs(&mut self) -> Vec<DiscoveredInstall> {
        discovery::discover_all()
    }
}

/// Complete state of the `Fable Mod Manager` / `FableExt Mods` window.
pub struct ModsApp {
    pub(crate) game_dir: Option<PathBuf>,
    pub(crate) mods_dir: Option<PathBuf>,
    install_status: InstallStatus,
    pub(crate) in_sample_mode: bool,
    discovered_installs: Vec<DiscoveredInstall>,
    pub(crate) report: Option<ModListReport>,
    pub(crate) fablex_version: String,
    pub(crate) id_table_status: String,
    pending_sources: VecDeque<PathBuf>,
    active_install_plan: Option<InstallPlan>,
    active_install_diffs: Vec<Option<ModUpdateDiff>>,
    pending_remove: Option<(String, String)>,
    pub(crate) pending_disable_guard: Option<(String, String, Vec<String>)>,
    pub(crate) doctor_report_text: Option<String>,
    last_refresh: Instant,
    auto_refresh_enabled: bool,
    // Floating Toast Notifications & Undo stack
    toasts: Vec<ToastItem>,
    next_toast_id: u64,
    pub(crate) undo_stack: Vec<UndoEntry>,
    // Navigation, theming, density & command palette
    pub(crate) active_page: ActivePage,
    theme_mode: ThemeMode,
    applied_theme: Option<ThemeMode>,
    accent_color: AccentColor,
    applied_accent: Option<AccentColor>,
    ui_scale: UiScale,
    applied_scale: Option<UiScale>,
    view_density: ViewDensity,
    sidebar_collapsed_override: Option<bool>,
    pub(crate) command_palette_open: bool,
    pub(crate) command_palette_query: String,
    pub(crate) command_palette_focus_pending: bool,
    pub(crate) command_palette_selected: usize,
    pub(crate) config_search_query: String,
    pub(crate) config_dirty: bool,
    pub(crate) shortcuts_overlay_open: bool,
    pub(crate) active_diff_view: Option<FileDiffResult>,
    pub(crate) active_file_preview: Option<TextPreview>,
    pub(crate) history_entries: Vec<HistoryEntry>,
    pub(crate) global_config_index: Vec<GlobalConfigHit>,
    pub(crate) loadout_compare_left: usize,
    pub(crate) loadout_compare_right: usize,
    pub(crate) modpack_include_mods: bool,
    search_focus_pending: bool,
    last_visible_mod_ids: Vec<String>,
    // Filters, sorting & metadata
    mod_filter: ModListFilter,
    sort_mode: ModSortMode,
    format_filter: Option<ModFormatTag>,
    favorites_only: bool,
    conflicts_only: bool,
    pub(crate) search_query: String,
    pub(crate) mod_formats: BTreeMap<String, Vec<ModFormatTag>>,
    pub(crate) dependency_graph: DependencyGraph,
    pub(crate) out_of_order_mods: BTreeMap<String, Vec<String>>,
    pub(crate) storage_summary: StorageSummary,
    // Clean Vanilla Restore ("Nuclear Unmount")
    pub(crate) vanilla_unmounted: bool,
    pub(crate) confirm_vanilla_restore_open: bool,
    // Data & Conflicts Explorer
    pub(crate) data_explorer: DataExplorerState,
    // P1: Master-Detail Inspector + Visual Config + Conflicts + Load Order + Categories + Bulk
    pub(crate) selected_mod_id: Option<String>,
    pub(crate) inspector_tab: InspectorTab,
    pub(crate) compact_inspector_open: bool,
    pub(crate) selected_mod_config: Option<ModConfigDocument>,
    pub(crate) conflict_report: ConflictReport,
    mod_disabled_deps: BTreeMap<String, Vec<String>>,
    explicit_load_order: Option<Vec<String>>,
    pub(crate) mod_layout: ModLayout,
    categories_bar_open: bool,
    new_category_input: String,
    new_category_color: String,
    bulk_select_mode: bool,
    bulk_selected: BTreeSet<String>,
    // P0: Launcher state
    pub(crate) launch_use_steam: bool,
    pub(crate) launch_extra_args: String,
    pub(crate) launch_options_open: bool,
    // P0: In-app Log Viewer state
    pub(crate) log_entries: Vec<LogEntry>,
    pub(crate) log_filter: LogFilter,
    // P0/P1: Full-state Loadouts & share codes
    pub(crate) loadouts: Vec<Loadout>,
    pub(crate) loadout_name_input: String,
    pub(crate) loadout_preview: Option<LoadoutPreview>,
    pub(crate) last_loadout_undo: Option<(String, LoadoutUndoSnapshot)>,
    pub(crate) last_share_code: String,
    pub(crate) import_share_code_input: String,
    // P1: Crash Bisector
    pub(crate) bisect_session: Option<BisectSessionState>,
    // P2: Game-Update Shield & Offline Tools Hub
    pub(crate) game_update_status: GameUpdateStatus,
    pub(crate) tools: ToolsModalState,
    // P0: Verified Updater & Auto-Update state
    pub(crate) updater: UpdaterModalState,
    pub(crate) update_backend: Option<Arc<dyn UpdateBackend>>,
    pub(crate) auto_check_updates: bool,
    startup_update_check_started: bool,
    update_events_rx: Option<mpsc::Receiver<UpdateWorkerEvent>>,
    update_target_exe_override: Option<PathBuf>,
    // P0: Single-instance IPC server
    ipc_server: Option<IpcServer>,
    // Hooks provided by desktop shell
    sample_library_opener: Option<SampleLibraryOpener>,
    on_game_dir_changed: Option<GameDirChangedCallback>,
    on_theme_changed: Option<ThemeChangedCallback>,
    on_accent_changed: Option<AccentChangedCallback>,
    on_density_changed: Option<DensityChangedCallback>,
    on_scale_changed: Option<ScaleChangedCallback>,
    on_auto_update_changed: Option<AutoUpdateChangedCallback>,
    pub(crate) platform: Box<dyn AppPlatform>,
}

impl fmt::Debug for ModsApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModsApp")
            .field("game_dir", &self.game_dir)
            .field("mods_dir", &self.mods_dir)
            .field("install_status", &self.install_status)
            .field("in_sample_mode", &self.in_sample_mode)
            .field("active_page", &self.active_page)
            .field("theme_mode", &self.theme_mode)
            .field("accent_color", &self.accent_color)
            .field("ui_scale", &self.ui_scale)
            .field("view_density", &self.view_density)
            .field("selected_mod_id", &self.selected_mod_id)
            .field("has_ipc_server", &self.ipc_server.is_some())
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

impl ModsApp {
    /// Builds a new [`ModsApp`] using the resolved `game_dir`, optional queued initial install
    /// paths (e.g. dropped onto the executable), and platform backend.
    #[must_use]
    pub fn new(
        game_dir: Option<PathBuf>,
        initial_install_paths: Vec<PathBuf>,
        mut platform: Box<dyn AppPlatform>,
    ) -> Self {
        let discovered_installs = if game_dir.is_none() {
            platform.discover_installs()
        } else {
            Vec::new()
        };
        let mods_dir = derive_mods_dir(game_dir.as_deref());
        let install_status = inspect_game_root(game_dir.as_deref());

        let mut app = Self {
            game_dir,
            mods_dir,
            install_status,
            in_sample_mode: false,
            discovered_installs,
            report: None,
            fablex_version: fablex_cli::CLI_VERSION.to_owned(),
            id_table_status: "Checking...".to_owned(),
            pending_sources: VecDeque::from(initial_install_paths),
            active_install_plan: None,
            active_install_diffs: Vec::new(),
            pending_remove: None,
            pending_disable_guard: None,
            doctor_report_text: None,
            last_refresh: Instant::now(),
            auto_refresh_enabled: true,
            toasts: Vec::new(),
            next_toast_id: 1,
            undo_stack: Vec::new(),
            active_page: ActivePage::Mods,
            theme_mode: ThemeMode::Dark,
            applied_theme: None,
            accent_color: AccentColor::Emerald,
            applied_accent: None,
            ui_scale: UiScale::Default100,
            applied_scale: None,
            view_density: ViewDensity::Comfortable,
            sidebar_collapsed_override: None,
            command_palette_open: false,
            command_palette_query: String::new(),
            command_palette_focus_pending: false,
            command_palette_selected: 0,
            config_search_query: String::new(),
            config_dirty: false,
            shortcuts_overlay_open: false,
            active_diff_view: None,
            active_file_preview: None,
            history_entries: Vec::new(),
            global_config_index: Vec::new(),
            loadout_compare_left: 0,
            loadout_compare_right: 1,
            modpack_include_mods: false,
            search_focus_pending: false,
            last_visible_mod_ids: Vec::new(),
            mod_filter: ModListFilter::All,
            sort_mode: ModSortMode::LoadOrder,
            format_filter: None,
            favorites_only: false,
            conflicts_only: false,
            search_query: String::new(),
            mod_formats: BTreeMap::new(),
            dependency_graph: DependencyGraph::default(),
            out_of_order_mods: BTreeMap::new(),
            storage_summary: StorageSummary::default(),
            vanilla_unmounted: false,
            confirm_vanilla_restore_open: false,
            data_explorer: DataExplorerState::default(),
            selected_mod_id: None,
            inspector_tab: InspectorTab::Overview,
            compact_inspector_open: false,
            selected_mod_config: None,
            conflict_report: ConflictReport::default(),
            mod_disabled_deps: BTreeMap::new(),
            explicit_load_order: None,
            mod_layout: ModLayout::default(),
            categories_bar_open: false,
            new_category_input: String::new(),
            new_category_color: "emerald".to_owned(),
            bulk_select_mode: false,
            bulk_selected: BTreeSet::new(),
            launch_use_steam: false,
            launch_extra_args: String::new(),
            launch_options_open: false,
            log_entries: Vec::new(),
            log_filter: LogFilter::default(),
            loadouts: Vec::new(),
            loadout_name_input: String::new(),
            loadout_preview: None,
            last_loadout_undo: None,
            last_share_code: String::new(),
            import_share_code_input: String::new(),
            bisect_session: None,
            game_update_status: GameUpdateStatus::NoExecutable,
            tools: ToolsModalState::default(),
            updater: UpdaterModalState::default(),
            update_backend: None,
            auto_check_updates: true,
            startup_update_check_started: false,
            update_events_rx: None,
            update_target_exe_override: None,
            ipc_server: None,
            sample_library_opener: None,
            on_game_dir_changed: None,
            on_theme_changed: None,
            on_accent_changed: None,
            on_density_changed: None,
            on_scale_changed: None,
            on_auto_update_changed: None,
            platform,
        };
        app.refresh_all();
        app.advance_install_queue();
        app
    }

    /// Returns the active [`ThemeMode`] (`Dark` or `Light`).
    #[must_use]
    pub const fn theme_mode(&self) -> ThemeMode {
        self.theme_mode
    }

    /// Sets the active [`ThemeMode`] (`Dark` or `Light`).
    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
    }

    /// Registers a callback notified whenever the user switches the visual [`ThemeMode`].
    pub fn set_on_theme_changed<F>(&mut self, callback: F)
    where
        F: FnMut(ThemeMode) + 'static,
    {
        self.on_theme_changed = Some(Box::new(callback));
    }

    /// Returns the active [`AccentColor`] preset.
    #[must_use]
    pub const fn accent_color(&self) -> AccentColor {
        self.accent_color
    }

    /// Sets the active [`AccentColor`] preset.
    pub fn set_accent_color(&mut self, accent: AccentColor) {
        self.accent_color = accent;
    }

    /// Registers a callback notified whenever the user switches the [`AccentColor`].
    pub fn set_on_accent_changed<F>(&mut self, callback: F)
    where
        F: FnMut(AccentColor) + 'static,
    {
        self.on_accent_changed = Some(Box::new(callback));
    }

    /// Returns the active mod list [`ViewDensity`] (`Comfortable` or `Compact`).
    #[must_use]
    pub const fn view_density(&self) -> ViewDensity {
        self.view_density
    }

    /// Sets the active mod list [`ViewDensity`] (`Comfortable` or `Compact`).
    pub fn set_view_density(&mut self, density: ViewDensity) {
        self.view_density = density;
    }

    /// Registers a callback notified whenever the user switches [`ViewDensity`].
    pub fn set_on_density_changed<F>(&mut self, callback: F)
    where
        F: FnMut(ViewDensity) + 'static,
    {
        self.on_density_changed = Some(Box::new(callback));
    }

    /// Returns the active [`UiScale`] zoom preset.
    #[must_use]
    pub const fn ui_scale(&self) -> UiScale {
        self.ui_scale
    }

    /// Sets the active [`UiScale`] zoom preset (`90%`, `100%`, `110%`, `125%`).
    pub fn set_ui_scale(&mut self, scale: UiScale) {
        self.ui_scale = scale;
    }

    /// Registers a callback notified whenever the user switches [`UiScale`].
    pub fn set_on_scale_changed<F>(&mut self, callback: F)
    where
        F: FnMut(UiScale) + 'static,
    {
        self.on_scale_changed = Some(Box::new(callback));
    }

    /// Registers the opt-in **Try sample library** opener callback for the welcome screen.
    pub fn set_sample_library<F>(&mut self, opener: F)
    where
        F: FnMut() -> Result<PathBuf, String> + 'static,
    {
        self.sample_library_opener = Some(Box::new(opener));
    }

    /// Registers a callback notified whenever the user opens a non-sample game folder.
    pub fn set_on_game_dir_changed<F>(&mut self, callback: F)
    where
        F: FnMut(&Path) + 'static,
    {
        self.on_game_dir_changed = Some(Box::new(callback));
    }

    /// Attaches a running single-instance [`IpcServer`] polled automatically on each frame.
    pub fn set_ipc_server(&mut self, server: IpcServer) {
        self.ipc_server = Some(server);
    }

    /// Disables periodic background polling (used in headless `egui_kittest` tests so
    /// `Harness::run()` settles immediately without infinite repaint loops).
    pub fn set_auto_refresh(&mut self, enabled: bool) {
        self.auto_refresh_enabled = enabled;
    }

    /// Attaches a release transport backend (e.g. GitHub Releases over Windows HTTPS) for
    /// in-app automatic update checks and self-updating.
    pub fn set_update_backend(&mut self, backend: Arc<dyn UpdateBackend>) {
        self.update_backend = Some(backend);
    }

    /// Overrides the target executable path replaced by self-updates (primarily for automated tests).
    pub fn set_update_target_exe(&mut self, exe_path: PathBuf) {
        self.update_target_exe_override = Some(exe_path);
    }

    /// Enables or disables automatic update checks on app startup.
    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.auto_check_updates = enabled;
    }

    /// Returns whether automatic startup update checks are enabled.
    #[must_use]
    pub const fn auto_check_updates(&self) -> bool {
        self.auto_check_updates
    }

    /// Registers a callback notified whenever the user toggles automatic update checks.
    pub fn set_on_auto_update_changed<F>(&mut self, callback: F)
    where
        F: FnMut(bool) + 'static,
    {
        self.on_auto_update_changed = Some(Box::new(callback));
    }

    pub(crate) fn notify_auto_update_changed(&mut self) {
        if let Some(cb) = self.on_auto_update_changed.as_mut() {
            cb(self.auto_check_updates);
        }
    }

    /// Starts a non-blocking background update check against the attached [`UpdateBackend`].
    pub(crate) fn start_remote_update_check(&mut self, ctx: &egui::Context, silent: bool) {
        if self.updater.checking || self.updater.installing {
            return;
        }
        let Some(backend) = self.update_backend.clone() else {
            if !silent {
                self.updater.remote_error = Some(
                    "Automatic GitHub update transport is not attached in this build. Use manual offline SHA-256 verification below."
                        .to_owned(),
                );
            }
            return;
        };
        let current = Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            major: 0,
            minor: 1,
            patch: 0,
        });
        let (tx, rx) = mpsc::channel();
        self.update_events_rx = Some(rx);
        self.updater.checking = true;
        self.updater.remote_error = None;
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let result = backend.check_latest(current);
            let _ = tx.send(UpdateWorkerEvent::CheckFinished { silent, result });
            ctx_clone.request_repaint();
        });
    }

    /// Downloads, SHA-256 verifies, and atomically installs `release` on a background thread.
    pub(crate) fn start_remote_update_install(
        &mut self,
        ctx: &egui::Context,
        release: RemoteRelease,
    ) {
        if self.updater.installing || self.updater.checking {
            return;
        }
        if self.is_game_running() {
            self.push_toast(
                true,
                "Close Fable before installing a Fable Mod Manager update.".to_owned(),
                None,
            );
            return;
        }
        let Some(backend) = self.update_backend.clone() else {
            return;
        };
        let target_exe = match self
            .update_target_exe_override
            .clone()
            .or_else(|| std::env::current_exe().ok())
        {
            Some(p) => p,
            None => {
                self.updater.remote_error =
                    Some("Could not locate the running executable path to update.".to_owned());
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        self.update_events_rx = Some(rx);
        self.updater.installing = true;
        self.updater.remote_error = None;
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let stage_parent = std::env::temp_dir()
                    .join(format!("fmm-dl-stage-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&stage_parent);
                std::fs::create_dir_all(&stage_parent)
                    .map_err(|e| format!("Could not create temp update folder: {e}"))?;
                let outcome = match backend.download_release(&release, &stage_parent) {
                    Ok((zip_path, expected_sha)) => updater::stage_and_apply_zip_update(
                        &zip_path,
                        &expected_sha,
                        &target_exe,
                        release.version,
                    ),
                    Err(err) => Err(err),
                };
                let _ = std::fs::remove_dir_all(&stage_parent);
                outcome
            })();
            let _ = tx.send(UpdateWorkerEvent::InstallFinished(res));
            ctx_clone.request_repaint();
        });
    }

    fn poll_update_jobs(&mut self, ctx: &egui::Context) {
        if self.auto_check_updates
            && !self.startup_update_check_started
            && self.update_backend.is_some()
        {
            self.startup_update_check_started = true;
            self.start_remote_update_check(ctx, true);
        }

        let Some(ref rx) = self.update_events_rx else {
            return;
        };
        let mut received = Vec::new();
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(ev) => received.push(ev),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected || !received.is_empty() {
            self.update_events_rx = None;
        } else if self.updater.checking || self.updater.installing {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        for ev in received {
            match ev {
                UpdateWorkerEvent::CheckFinished { silent, result } => {
                    self.updater.checking = false;
                    match result {
                        Ok(UpdateCheckOutcome::UpdateAvailable(rel)) => {
                            let ver = rel.version;
                            self.updater.available_release = Some(rel);
                            self.updater.up_to_date_checked = false;
                            self.updater.remote_error = None;
                            self.push_toast(
                                false,
                                format!(
                                    "Fable Mod Manager v{ver} is available! Open Updates to install."
                                ),
                                None,
                            );
                        }
                        Ok(UpdateCheckOutcome::UpToDate { latest, .. }) => {
                            self.updater.available_release = None;
                            self.updater.up_to_date_checked = true;
                            self.updater.remote_error = None;
                            if !silent {
                                self.push_toast(
                                    false,
                                    format!("You're up to date (v{latest})."),
                                    None,
                                );
                            }
                        }
                        Err(err) => {
                            if !silent {
                                self.updater.remote_error = Some(err);
                            }
                        }
                    }
                }
                UpdateWorkerEvent::InstallFinished(result) => {
                    self.updater.installing = false;
                    match result {
                        Ok(installed) => {
                            let ver = installed.version;
                            self.updater.installed_update = Some(installed);
                            self.updater.available_release = None;
                            self.updater.remote_error = None;
                            self.push_toast(
                                false,
                                format!(
                                    "Verified & installed v{ver}! Click Restart & Launch to switch to the new version."
                                ),
                                None,
                            );
                        }
                        Err(err) => {
                            self.updater.remote_error = Some(err.clone());
                            self.push_toast(true, format!("Update failed: {err}"), None);
                        }
                    }
                }
            }
        }
    }

    /// Current `FableExtMods` path, if detected.
    #[must_use]
    pub fn mods_dir(&self) -> Option<&Path> {
        self.mods_dir.as_deref()
    }

    /// Current game installation folder, if selected.
    #[must_use]
    pub fn game_dir(&self) -> Option<&Path> {
        self.game_dir.as_deref()
    }

    /// Latest mod list report, if loaded.
    #[must_use]
    pub fn report(&self) -> Option<&ModListReport> {
        self.report.as_ref()
    }

    pub(crate) fn notify_theme_changed(&mut self) {
        if let Some(cb) = self.on_theme_changed.as_mut() {
            cb(self.theme_mode);
        }
    }

    pub(crate) fn notify_accent_changed(&mut self) {
        if let Some(cb) = self.on_accent_changed.as_mut() {
            cb(self.accent_color);
        }
    }

    pub(crate) fn notify_density_changed(&mut self) {
        if let Some(cb) = self.on_density_changed.as_mut() {
            cb(self.view_density);
        }
    }

    pub(crate) fn notify_scale_changed(&mut self) {
        if let Some(cb) = self.on_scale_changed.as_mut() {
            cb(self.ui_scale);
        }
    }

    pub(crate) fn active_matching_loadout_name(&self) -> Option<String> {
        let mods_dir = self.mods_dir.as_deref()?;
        if self.loadouts.is_empty() {
            return None;
        }
        let installed: Vec<String> = self
            .report
            .as_ref()
            .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
            .unwrap_or_default();
        find_matching_loadout(mods_dir, &self.loadouts, &installed).map(|lo| lo.name.clone())
    }

    pub(crate) fn open_conflict_diff(&mut self, rel_path: &str, left_id: &str, right_id: &str) {
        let Some(ref rep) = self.report else {
            return;
        };
        let Some(left_mod) = rep.mods.iter().find(|m| m.mod_id == left_id) else {
            return;
        };
        let Some(right_mod) = rep.mods.iter().find(|m| m.mod_id == right_id) else {
            return;
        };
        let sep_rel = rel_path.replace('/', std::path::MAIN_SEPARATOR_STR);
        let left_path = left_mod.path.join(&sep_rel);
        let right_path = right_mod.path.join(&sep_rel);
        match diff_view::compare_mod_files(rel_path, left_id, &left_path, right_id, &right_path) {
            Ok(diff) => self.active_diff_view = Some(diff),
            Err(err) => self.push_toast(true, err, None),
        }
    }

    pub(crate) fn toggle_theme(&mut self) {
        self.theme_mode = self.theme_mode.toggled();
        self.notify_theme_changed();
    }

    pub(crate) fn toggle_density(&mut self) {
        self.view_density = self.view_density.toggled();
        self.notify_density_changed();
    }

    pub(crate) fn push_toast(&mut self, is_error: bool, message: String, undo: Option<UndoEntry>) {
        let can_undo = undo.is_some();
        if let Some(entry) = undo {
            self.undo_stack.push(entry);
            if self.undo_stack.len() > 25 {
                self.undo_stack.remove(0);
            }
        }
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        // Keep only the latest toast active so the bottom-right corner stays super crisp & readable.
        self.toasts.clear();
        self.toasts.push(ToastItem {
            id,
            is_error,
            message,
            can_undo,
        });
    }

    pub(crate) fn execute_undo(&mut self) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let Some(entry) = self.undo_stack.pop() else {
            return;
        };
        match entry.apply(&mods_dir, self.game_dir.as_deref()) {
            Ok(msg) => {
                self.push_toast(false, msg, None);
                self.refresh_all();
            }
            Err(err) => {
                self.push_toast(true, format!("Could not undo: {err}"), None);
            }
        }
    }

    pub(crate) fn toggle_favorite(&mut self, mod_id: &str) {
        if self.mod_layout.favorites.contains(mod_id) {
            self.mod_layout.favorites.remove(mod_id);
        } else {
            self.mod_layout.favorites.insert(mod_id.to_owned());
        }
        if let Some(ref mods_dir) = self.mods_dir {
            let _ = save_layout(mods_dir, &self.mod_layout);
        }
    }

    pub(crate) fn navigate_to_page(&mut self, page: ActivePage) {
        self.active_page = page;
        match page {
            ActivePage::Loadouts => {
                if let Some(ref dir) = self.mods_dir {
                    self.loadouts = list_loadouts(dir);
                }
            }
            ActivePage::Logs => {
                self.refresh_logs();
            }
            ActivePage::Tools => {
                if let Some(ref dir) = self.mods_dir.clone() {
                    match self.tools.tab {
                        ToolsTab::SaveGuard => {
                            self.tools.cosaves = cosave_guard::scan_cosave_vault(dir);
                            self.tools.save_snapshots = power_tools::list_save_snapshots(dir);
                        }
                        ToolsTab::Benchmark => {
                            if self.tools.benchmark_report.is_none() {
                                self.run_performance_benchmark();
                            }
                        }
                        ToolsTab::Downloads => self.refresh_downloads_shelf(),
                        ToolsTab::History => {
                            self.history_entries = history::load_history(dir);
                        }
                        ToolsTab::Security => {
                            let ordered = self.ordered_mod_entries();
                            self.tools.security_audits = power_tools::audit_installed_mods(&ordered);
                        }
                        _ => {}
                    }
                }
            }
            ActivePage::Doctor => {
                self.run_doctor_now();
            }
            ActivePage::Home
            | ActivePage::Mods
            | ActivePage::DataConflicts
            | ActivePage::Bisector
            | ActivePage::Updates
            | ActivePage::Preferences => {}
        }
    }

    pub(crate) fn request_mod_toggle(&mut self, mod_id: String, new_enabled: bool) {
        if !new_enabled {
            let enabled_set: BTreeSet<String> = self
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
            let dependents = self
                .dependency_graph
                .active_dependents(&mod_id, &enabled_set);
            if !dependents.is_empty() {
                let name = self
                    .report
                    .as_ref()
                    .and_then(|r| r.mods.iter().find(|m| m.mod_id == mod_id))
                    .map_or_else(|| mod_id.clone(), |m| m.name.clone());
                self.pending_disable_guard = Some((mod_id, name, dependents));
                return;
            }
        }
        self.commit_single_mod_toggle(mod_id, new_enabled);
    }

    pub(crate) fn commit_single_mod_toggle(&mut self, mod_id: String, new_enabled: bool) {
        let Some(ref mods_dir) = self.mods_dir.clone() else {
            return;
        };
        match set_mod_enabled(mods_dir, &mod_id, new_enabled) {
            Ok(_) => {
                let verb = if new_enabled { "ON" } else { "OFF" };
                history::record_event(
                    mods_dir,
                    HistoryKind::ModToggle,
                    format!("Switched '{mod_id}' {verb}"),
                );
                let undo = UndoEntry::ModSwitch {
                    mod_id: mod_id.clone(),
                    previous_enabled: !new_enabled,
                    label: format!("switching '{mod_id}' {verb}"),
                };
                self.push_toast(
                    false,
                    format!("Switched '{mod_id}' {verb} (applies on next start)."),
                    Some(undo),
                );
                self.refresh_all();
            }
            Err(err) => {
                self.push_toast(true, err.to_string(), None);
            }
        }
    }

    pub(crate) fn apply_bulk_mod_switch(&mut self, ids: &[String], enable_val: bool, label: &str) {
        let Some(ref mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let previous_off = load_mods_state(mods_dir).0.off;
        let mut count = 0usize;
        for id in ids {
            if set_mod_enabled(mods_dir, id, enable_val).is_ok() {
                count += 1;
            }
        }
        let verb = if enable_val { "ON" } else { "OFF" };
        history::record_event(
            mods_dir,
            HistoryKind::BulkToggle,
            format!("Switched {count} mod(s) {verb} ({label})"),
        );
        self.push_toast(
            false,
            format!("Switched {count} mod(s) {verb} (applies on next start)."),
            Some(UndoEntry::BulkSwitches {
                previous_off,
                label: label.to_owned(),
            }),
        );
        self.refresh_all();
    }

    pub(crate) fn auto_sort_load_order(&mut self) {
        let current: Vec<String> = self
            .ordered_mod_entries()
            .into_iter()
            .map(|m| m.mod_id)
            .collect();
        if current.len() < 2 {
            return;
        }
        let sorted = self.dependency_graph.topological_sort_with_rules(
            &current,
            &self.mod_layout.pinned_positions,
            &self.mod_layout.after_rules,
        );
        if sorted == current && self.out_of_order_mods.is_empty() {
            self.push_toast(
                false,
                "Load order already satisfies all dependencies and user rules.".to_owned(),
                None,
            );
            return;
        }
        self.apply_new_mod_order(sorted, "auto-sorting load order");
    }

    pub(crate) fn execute_clean_vanilla_restore(&mut self) {
        let (Some(game_dir), Some(mods_dir)) = (self.game_dir.clone(), self.mods_dir.clone())
        else {
            return;
        };
        match vanilla_restore::clean_vanilla_restore(&game_dir, &mods_dir) {
            Ok(outcome) => {
                let mut notes = Vec::new();
                if outcome.parked_proxy {
                    notes.push("parked version.dll".to_owned());
                }
                if outcome.cleared_load_order {
                    notes.push("cleared load order".to_owned());
                }
                if outcome.cleared_bisect_state {
                    notes.push("cleared bisect session".to_owned());
                }
                if outcome.cleaned_staging_entries > 0 {
                    notes.push(format!(
                        "cleaned {} stale staging item(s)",
                        outcome.cleaned_staging_entries
                    ));
                }
                let detail = if notes.is_empty() {
                    "snapshot saved".to_owned()
                } else {
                    notes.join(", ")
                };
                history::record_event(
                    &mods_dir,
                    HistoryKind::VanillaMount,
                    format!("Clean Vanilla Restore ({detail})"),
                );
                self.push_toast(
                    false,
                    format!("Clean Vanilla Restore complete ({detail})."),
                    None,
                );
                self.refresh_all();
            }
            Err(err) => {
                self.push_toast(true, err, None);
            }
        }
    }

    pub(crate) fn execute_remount_modded(&mut self) {
        let (Some(game_dir), Some(mods_dir)) = (self.game_dir.clone(), self.mods_dir.clone())
        else {
            return;
        };
        match vanilla_restore::remount_modded_setup(&game_dir, &mods_dir) {
            Ok(()) => {
                history::record_event(
                    &mods_dir,
                    HistoryKind::VanillaMount,
                    "Re-mounted modded setup",
                );
                self.push_toast(
                    false,
                    "Re-mounted modded setup (version.dll, switches, and load order restored).".to_owned(),
                    None,
                );
                self.refresh_all();
            }
            Err(err) => {
                self.push_toast(true, err, None);
            }
        }
    }

    /// Switches the active game directory (real installation or sample practice library).
    pub fn open_game_dir(&mut self, dir: PathBuf, is_sample: bool) {
        self.mods_dir = derive_mods_dir(Some(&dir));
        self.game_dir = Some(dir.clone());
        self.in_sample_mode = is_sample;
        self.active_page = ActivePage::Mods;
        self.active_install_plan = None;
        self.active_install_diffs.clear();
        self.pending_remove = None;
        self.pending_disable_guard = None;
        self.toasts.clear();
        self.undo_stack.clear();
        self.loadout_preview = None;
        self.last_loadout_undo = None;
        self.selected_mod_id = None;
        self.selected_mod_config = None;
        self.bulk_select_mode = false;
        self.bulk_selected.clear();
        self.mod_filter = ModListFilter::All;
        self.sort_mode = ModSortMode::LoadOrder;
        self.format_filter = None;
        self.favorites_only = false;
        self.conflicts_only = false;
        self.search_query.clear();
        self.tools.benchmark_report = None;
        if !is_sample {
            if let Some(cb) = self.on_game_dir_changed.as_mut() {
                cb(&dir);
            }
        }
        self.refresh_all();
        self.advance_install_queue();
    }

    /// Polls the attached [`IpcServer`] (if any) and queues forwarded archive/folder paths.
    pub fn poll_ipc(&mut self) -> usize {
        let incoming = match self.ipc_server.as_ref() {
            Some(server) => server.poll_paths(),
            None => return 0,
        };
        let count = incoming.len();
        if count == 0 {
            return 0;
        }
        if self.is_game_running() {
            self.push_toast(
                true,
                "Close the game before installing forwarded archives or folders.".to_owned(),
                None,
            );
            return count;
        }
        if !self.has_ready_mods_dir() {
            self.push_toast(
                true,
                "Choose or set up a Fable folder before installing forwarded mods.".to_owned(),
                None,
            );
            return count;
        }
        for path in incoming {
            self.pending_sources.push_back(path);
        }
        if self.active_install_plan.is_none() {
            self.advance_install_queue();
        }
        count
    }

    /// Refreshes installed mod inventory, load order, dependency graph, disk storage, conflicts,
    /// format badges, categories, bisector session, Clean Vanilla state, Game-Update Shield, and
    /// ID-table status.
    pub fn refresh_all(&mut self) {
        self.last_refresh = Instant::now();
        self.install_status = inspect_game_root(self.game_dir.as_deref());

        let Some(mods_dir) = self.mods_dir.clone() else {
            self.report = None;
            self.loadouts.clear();
            self.log_entries.clear();
            self.conflict_report = ConflictReport::default();
            self.mod_disabled_deps.clear();
            self.mod_formats.clear();
            self.dependency_graph = DependencyGraph::default();
            self.out_of_order_mods.clear();
            self.storage_summary = StorageSummary::default();
            self.explicit_load_order = None;
            self.mod_layout = ModLayout::default();
            self.bisect_session = None;
            self.vanilla_unmounted = false;
            self.game_update_status = GameUpdateStatus::NoExecutable;
            self.id_table_status = "Not selected".to_owned();
            return;
        };

        if !mods_dir.is_dir() {
            self.report = None;
            self.loadouts.clear();
            self.log_entries.clear();
            self.conflict_report = ConflictReport::default();
            self.mod_disabled_deps.clear();
            self.mod_formats.clear();
            self.dependency_graph = DependencyGraph::default();
            self.out_of_order_mods.clear();
            self.storage_summary = StorageSummary::default();
            self.explicit_load_order = None;
            self.bisect_session = None;
            self.vanilla_unmounted = false;
            self.game_update_status = GameUpdateStatus::NoExecutable;
            self.id_table_status = match self.install_status {
                InstallStatus::Vanilla => "Vanilla (not set up)".to_owned(),
                _ => "FableExtMods missing".to_owned(),
            };
            return;
        }

        match list_mods(&mods_dir) {
            Ok(rep) => self.report = Some(rep),
            Err(err) => {
                self.push_toast(true, format!("Could not read mods: {err}"), None);
            }
        }

        self.explicit_load_order = read_load_order_ids(&mods_dir);
        self.mod_layout = load_layout(&mods_dir);
        self.loadouts = list_loadouts(&mods_dir);
        self.bisect_session = bisector::load_session(&mods_dir);
        self.vanilla_unmounted = vanilla_restore::is_unmounted(&mods_dir);
        self.dependency_graph = compute_dependency_graph(&mods_dir);
        self.history_entries = history::load_history(&mods_dir);
        self.tools.save_snapshots = power_tools::list_save_snapshots(&mods_dir);

        let ordered = self.ordered_mod_entries();
        self.global_config_index = global_config::build_global_config_index(&mods_dir, &ordered);
        self.tools.security_audits = power_tools::audit_installed_mods(&ordered);
        let ordered_ids: Vec<String> = ordered.iter().map(|m| m.mod_id.clone()).collect();
        self.out_of_order_mods = self.dependency_graph.out_of_order_mods(&ordered_ids);

        let storage_pairs: Vec<(String, PathBuf)> = ordered
            .iter()
            .map(|m| (m.mod_id.clone(), m.path.clone()))
            .collect();
        self.storage_summary = mod_insights::compute_storage_summary(&mods_dir, &storage_pairs);

        let scan_mods: Vec<ConflictScanMod> = ordered
            .iter()
            .map(|m| ConflictScanMod {
                mod_id: m.mod_id.clone(),
                path: m.path.clone(),
                enabled: !m.player_off,
            })
            .collect();
        self.conflict_report = conflicts::analyze_conflicts(&scan_mods);
        self.mod_disabled_deps.clear();
        self.mod_formats.clear();
        for m in &ordered {
            let tags =
                mod_formats::detect_mod_formats(&m.path, m.trust_level == ModTrustLevel::Native);
            self.mod_formats.insert(m.mod_id.clone(), tags);
            if !m.player_off {
                let dep_res = inspect_mod_dependencies(&mods_dir, &m.mod_id);
                if !dep_res.disabled_deps.is_empty() {
                    self.mod_disabled_deps
                        .insert(m.mod_id.clone(), dep_res.disabled_deps);
                }
            }
        }

        if let Some(ref cur) = self.selected_mod_id {
            if !ordered.iter().any(|m| &m.mod_id == cur) {
                self.selected_mod_id = ordered.first().map(|m| m.mod_id.clone());
                self.reload_selected_mod_config();
            }
        } else if let Some(first) = ordered.first() {
            self.selected_mod_id = Some(first.mod_id.clone());
            self.reload_selected_mod_config();
        }

        if !self.in_sample_mode {
            if let Some(ref game_dir) = self.game_dir {
                self.game_update_status = update_shield::check_game_update(game_dir, &mods_dir)
                    .unwrap_or(GameUpdateStatus::NoExecutable);
            }
        } else {
            self.game_update_status = GameUpdateStatus::NoExecutable;
        }

        self.refresh_logs();
        self.refresh_id_table_status();
    }

    pub(crate) fn refresh_logs(&mut self) {
        if let Some(ref mods_dir) = self.mods_dir {
            self.log_entries = log_viewer::read_recent_entries(mods_dir, 500);
        } else {
            self.log_entries.clear();
        }
    }

    fn refresh_id_table_status(&mut self) {
        if self.in_sample_mode {
            self.id_table_status = "Sample mode".to_owned();
            return;
        }
        let Some(ref game_dir) = self.game_dir else {
            self.id_table_status = "Not selected".to_owned();
            return;
        };
        let doc = run_doctor(&DoctorOptions {
            game_dir: Some(game_dir.clone()),
            mods_dir: self.mods_dir.clone(),
            exe: None,
            mod_manager: Some(ModManager::Auto),
            no_hash: true,
            reset_asset_strikes: false,
        });
        if let Some(check) = doc.checks.iter().find(|c| c.id == "id_table") {
            let tag = match check.status {
                Status::Ok => "OK",
                Status::Warn => "Warning",
                Status::Fail => "Mismatch",
                Status::Info => "Info",
            };
            self.id_table_status = format!("{tag}: {}", check.title);
        } else {
            self.id_table_status = "Unknown".to_owned();
        }
    }

    pub(crate) fn ordered_mod_entries(&self) -> Vec<ModListEntry> {
        let Some(ref rep) = self.report else {
            return Vec::new();
        };
        let Some(ref order) = self.explicit_load_order else {
            return rep.mods.clone();
        };
        let mut by_id: BTreeMap<&str, &ModListEntry> =
            rep.mods.iter().map(|m| (m.mod_id.as_str(), m)).collect();
        let mut ordered = Vec::with_capacity(rep.mods.len());
        for id in order {
            if let Some(entry) = by_id.remove(id.as_str()) {
                ordered.push(entry.clone());
            }
        }
        for (_, remaining) in by_id {
            ordered.push(remaining.clone());
        }
        ordered
    }

    fn apply_new_mod_order(&mut self, new_order: Vec<String>, undo_label: &str) {
        let Some(ref mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let prev = self.explicit_load_order.clone();
        match save_load_order(mods_dir, &new_order, self.game_dir.as_deref(), None) {
            Ok(_) => {
                history::record_event(
                    mods_dir,
                    HistoryKind::LoadOrder,
                    format!("Updated load order ({undo_label})"),
                );
                self.push_toast(
                    false,
                    "Saved load order to fablex_load_order.json (applies on next start)."
                        .to_owned(),
                    Some(UndoEntry::LoadOrder {
                        previous_order: prev,
                        label: undo_label.to_owned(),
                    }),
                );
                self.refresh_all();
            }
            Err(err) => {
                self.push_toast(true, format!("Could not save load order: {err}"), None);
            }
        }
    }

    pub(crate) fn move_mod_by(&mut self, mod_id: &str, delta: isize) {
        let mut order: Vec<String> = self
            .ordered_mod_entries()
            .into_iter()
            .map(|m| m.mod_id)
            .collect();
        let Some(pos) = order.iter().position(|id| id == mod_id) else {
            return;
        };
        let target = pos
            .saturating_add_signed(delta)
            .min(order.len().saturating_sub(1));
        if target == pos {
            return;
        }
        let item = order.remove(pos);
        order.insert(target, item);
        self.apply_new_mod_order(order, &format!("moving '{mod_id}'"));
    }

    fn move_mod_to_edge(&mut self, mod_id: &str, to_top: bool) {
        let mut order: Vec<String> = self
            .ordered_mod_entries()
            .into_iter()
            .map(|m| m.mod_id)
            .collect();
        let Some(pos) = order.iter().position(|id| id == mod_id) else {
            return;
        };
        let target = if to_top {
            0
        } else {
            order.len().saturating_sub(1)
        };
        if target == pos {
            return;
        }
        let item = order.remove(pos);
        order.insert(target, item);
        let edge = if to_top { "top" } else { "bottom" };
        self.apply_new_mod_order(order, &format!("moving '{mod_id}' to {edge}"));
    }

    pub(crate) fn move_mod_after(&mut self, mod_id: &str, anchor_id: &str) {
        let mut order: Vec<String> = self
            .ordered_mod_entries()
            .into_iter()
            .map(|m| m.mod_id)
            .collect();
        let Some(from_idx) = order.iter().position(|id| id == mod_id) else {
            return;
        };
        let item = order.remove(from_idx);
        let Some(anchor_idx) = order.iter().position(|id| id == anchor_id) else {
            order.push(item);
            self.apply_new_mod_order(order, &format!("promoting '{mod_id}'"));
            return;
        };
        order.insert(anchor_idx + 1, item);
        self.apply_new_mod_order(order, &format!("promoting '{mod_id}' over '{anchor_id}'"));
    }

    /// Queues a local `.zip` or folder path for staged preview and user confirmation.
    pub fn queue_install_path(&mut self, path: PathBuf) {
        self.pending_sources.push_back(path);
        if self.active_install_plan.is_none() {
            self.advance_install_queue();
        }
    }

    fn advance_install_queue(&mut self) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.pending_sources.clear();
            return;
        };
        if !mods_dir.is_dir() {
            return;
        }
        while self.active_install_plan.is_none() {
            let Some(next) = self.pending_sources.pop_front() else {
                break;
            };
            match prepare_install(&mods_dir, &next, &ArchiveLimits::default()) {
                Ok(plan) => {
                    self.active_install_diffs = match &plan.payload {
                        PlannedPayload::Mods { mods, .. } => {
                            mods.iter().map(install_diff::compute_update_diff).collect()
                        }
                        PlannedPayload::IdTable(_) => Vec::new(),
                    };
                    self.active_install_plan = Some(plan);
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }
    }

    pub(crate) fn is_game_running(&self) -> bool {
        self.report.as_ref().is_some_and(|r| r.game_running)
    }

    pub(crate) fn has_ready_mods_dir(&self) -> bool {
        self.mods_dir.as_deref().is_some_and(Path::is_dir)
    }

    fn any_modal_open(&self) -> bool {
        self.active_install_plan.is_some()
            || self.pending_remove.is_some()
            || self.pending_disable_guard.is_some()
            || self.launch_options_open
            || self.confirm_vanilla_restore_open
            || self.command_palette_open
            || self.active_diff_view.is_some()
            || self.active_file_preview.is_some()
            || self.shortcuts_overlay_open
    }

    pub(crate) fn trigger_launch(&mut self, mode: LaunchMode) {
        let Some(game_dir) = self.game_dir.clone() else {
            self.push_toast(
                true,
                "Choose a Fable folder before launching.".to_owned(),
                None,
            );
            return;
        };
        let extra_args: Vec<String> = self
            .launch_extra_args
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        match self
            .platform
            .launch_game(&game_dir, mode, self.launch_use_steam, &extra_args)
        {
            Ok(()) => {
                let note = match mode {
                    LaunchMode::Modded => "Launched Fable (Modded).".to_owned(),
                    LaunchMode::Vanilla => {
                        "Launched Fable (Vanilla — version.dll safely parked if present)."
                            .to_owned()
                    }
                };
                if let Some(ref mods_dir) = self.mods_dir {
                    history::record_event(mods_dir, HistoryKind::Launch, note.clone());
                }
                self.push_toast(false, note, None);
                self.refresh_all();
            }
            Err(err) => {
                self.push_toast(true, err, None);
            }
        }
    }

    fn run_bootstrap(&mut self) {
        let Some(game_dir) = self.game_dir.clone() else {
            return;
        };
        match bootstrap::bootstrap_layout(&game_dir) {
            Ok(outcome) => {
                let mut msg = if outcome.created_dirs.is_empty() {
                    "FableExtMods layout verified — all required folders exist.".to_owned()
                } else {
                    format!(
                        "Set up FableExtMods ({} folder(s) created).",
                        outcome.created_dirs.len()
                    )
                };
                if !outcome.proxy_present {
                    msg.push_str(
                        " Place FableExt's version.dll next to Fable.exe to load mods in-game.",
                    );
                }
                self.push_toast(false, msg, None);
                self.refresh_all();
                self.advance_install_queue();
            }
            Err(err) => {
                self.push_toast(true, format!("Could not set up FableExtMods: {err}"), None);
            }
        }
    }

    fn pick_and_open_game_folder(&mut self) {
        if let Some(picked) = self.platform.pick_game_folder() {
            let is_mods_dir = picked
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("FableExtMods"))
                && picked.is_dir();
            if is_mods_dir || discovery::is_valid_game_or_vanilla(&picked) {
                self.open_game_dir(picked, false);
            } else {
                self.push_toast(
                    true,
                    "That folder does not contain Fable.exe or FableExtMods/. Choose your Fable game directory.".to_owned(),
                    None,
                );
            }
        }
    }

    fn fix_all_disabled_deps(&mut self) {
        let Some(ref mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let ids: Vec<String> = self.mod_disabled_deps.keys().cloned().collect();
        let mut total_enabled = Vec::new();
        for id in ids {
            if let Ok(enabled) = enable_with_dependencies(mods_dir, &id) {
                total_enabled.extend(enabled);
            }
        }
        if !total_enabled.is_empty() {
            total_enabled.sort();
            total_enabled.dedup();
            self.push_toast(
                false,
                format!("Enabled required dependencies: {}.", total_enabled.join(", ")),
                None,
            );
            self.refresh_all();
        }
    }

    /// Renders the complete UI inside `ui` (called by both [`eframe::App::ui`] and
    /// `egui_kittest::Harness`).
    pub fn render(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();

        if self.applied_theme != Some(self.theme_mode)
            || self.applied_accent != Some(self.accent_color)
        {
            theme::apply_albion_theme(&ctx, self.theme_mode, self.accent_color);
            self.applied_theme = Some(self.theme_mode);
            self.applied_accent = Some(self.accent_color);
        }
        if self.applied_scale != Some(self.ui_scale) {
            ctx.set_zoom_factor(self.ui_scale.factor());
            self.applied_scale = Some(self.ui_scale);
        }
        let p = theme::palette(self.theme_mode, self.accent_color);

        // Poll single-instance IPC handoff paths every frame.
        if self.poll_ipc() > 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        // Poll background GitHub auto-update checks & verified installs.
        self.poll_update_jobs(&ctx);

        if self.auto_refresh_enabled {
            if self.last_refresh.elapsed() >= Duration::from_secs(2) {
                self.refresh_all();
                ctx.request_repaint_after(Duration::from_secs(2));
            } else if self.ipc_server.is_some() {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }

        // Global shortcuts: Ctrl+K (Command Palette), Ctrl+F (Search), Ctrl+Z (Undo)
        let wants_kb = ctx.egui_wants_keyboard_input();
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
            self.command_palette_open = !self.command_palette_open;
            if self.command_palette_open {
                self.command_palette_query.clear();
                self.command_palette_selected = 0;
                self.command_palette_focus_pending = true;
            }
        }
        if !self.any_modal_open() {
            if self.has_ready_mods_dir()
                && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F))
            {
                self.active_page = ActivePage::Mods;
                self.search_focus_pending = true;
            }
            if !wants_kb
                && !self.undo_stack.is_empty()
                && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z))
            {
                self.execute_undo();
            }
            if !wants_kb
                && ctx.input(|i| {
                    i.events
                        .iter()
                        .any(|ev| matches!(ev, egui::Event::Text(t) if t == "?"))
                })
            {
                self.shortcuts_overlay_open = true;
            }
        }

        // Mod-list keyboard navigation (Up/Down select, Space toggle, Alt+Up/Down reorder, Delete remove)
        if self.active_page == ActivePage::Mods
            && self.has_ready_mods_dir()
            && !self.any_modal_open()
            && !wants_kb
        {
            let (alt_up, alt_down, up, down, space, delete) = ctx.input(|i| {
                (
                    i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp),
                    i.modifiers.alt && i.key_pressed(egui::Key::ArrowDown),
                    !i.modifiers.alt && !i.modifiers.command && i.key_pressed(egui::Key::ArrowUp),
                    !i.modifiers.alt
                        && !i.modifiers.command
                        && i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Space),
                    i.key_pressed(egui::Key::Delete),
                )
            });
            if alt_up && !self.is_game_running() {
                if let Some(id) = self.selected_mod_id.clone() {
                    self.move_mod_by(&id, -1);
                }
            } else if alt_down && !self.is_game_running() {
                if let Some(id) = self.selected_mod_id.clone() {
                    self.move_mod_by(&id, 1);
                }
            } else if (up || down) && !self.last_visible_mod_ids.is_empty() {
                let cur_idx = self
                    .selected_mod_id
                    .as_deref()
                    .and_then(|id| self.last_visible_mod_ids.iter().position(|x| x == id));
                let next_idx = match (cur_idx, down) {
                    (Some(i), true) => (i + 1).min(self.last_visible_mod_ids.len() - 1),
                    (Some(i), false) => i.saturating_sub(1),
                    (None, _) => 0,
                };
                let target = self.last_visible_mod_ids[next_idx].clone();
                self.select_mod(target, None);
            } else if space {
                if let Some(sel) = self.selected_mod_id.clone() {
                    if let Some(cur_off) = self
                        .report
                        .as_ref()
                        .and_then(|r| r.mods.iter().find(|m| m.mod_id == sel))
                        .map(|m| m.player_off)
                    {
                        self.request_mod_toggle(sel, cur_off);
                    }
                }
            } else if delete && !self.is_game_running() {
                if let Some(sel) = self.selected_mod_id.clone() {
                    if let Some(entry) = self
                        .report
                        .as_ref()
                        .and_then(|r| r.mods.iter().find(|m| m.mod_id == sel))
                    {
                        if entry.managed_by_installer {
                            self.pending_remove = Some((entry.mod_id.clone(), entry.name.clone()));
                        }
                    }
                }
            }
        }

        // Accept drag-and-drop archives or folders onto the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            if self.is_game_running() {
                self.push_toast(
                    true,
                    "Close the game before installing dropped archives or folders.".to_owned(),
                    None,
                );
            } else if !self.has_ready_mods_dir() {
                self.push_toast(
                    true,
                    "Set up FableExtMods first before installing dropped mods.".to_owned(),
                    None,
                );
            } else {
                for path in dropped {
                    self.pending_sources.push_back(path);
                }
                if self.active_install_plan.is_none() {
                    self.advance_install_queue();
                }
            }
        }

        let game_running = self.is_game_running();
        let has_ready_mods = self.has_ready_mods_dir();
        let has_exe = self
            .game_dir
            .as_deref()
            .is_some_and(bootstrap::has_game_executable);
        let can_launch_vanilla = !self.in_sample_mode
            && !game_running
            && self.game_dir.is_some()
            && (self.launch_use_steam || has_exe);
        let can_launch_modded = can_launch_vanilla && has_ready_mods;
        let viewport_w = ctx.content_rect().width();

        let recent_log_errors = self
            .log_entries
            .iter()
            .filter(|e| e.level == LogLevel::Error)
            .count();
        let readiness_checks = evaluate_launch_readiness(&ReadinessInput {
            game_dir: self.game_dir.as_deref(),
            install_status: &self.install_status,
            in_sample_mode: self.in_sample_mode,
            launch_use_steam: self.launch_use_steam,
            vanilla_unmounted: self.vanilla_unmounted,
            game_update_status: &self.game_update_status,
            id_table_status: &self.id_table_status,
            disabled_dep_mods: self.mod_disabled_deps.len(),
            out_of_order_mods: self.out_of_order_mods.len(),
            conflict_count: self.conflict_report.all_conflicts.len(),
            recent_log_errors,
        });

        let mut exit_sample = false;
        let mut launch_request: Option<LaunchMode> = None;
        let mut quick_preview_loadout: Option<Loadout> = None;
        let mut toggle_theme_clicked = false;
        let mut readiness_fix: Option<&'static str> = None;

        // 1. Sleek single-row App Header Bar
        let header_frame = egui::Frame::new()
            .fill(p.bg_panel)
            .inner_margin(Margin::symmetric(14, 9))
            .stroke(Stroke::new(1.0, p.border_subtle));
        egui::Panel::top("toolbar")
            .frame(header_frame)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Official Fable Mod Manager FM brand emblem + title
                    let (logo_rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                    theme::draw_brand_logo(ui, logo_rect);
                    ui.label(
                        RichText::new("Fable Mod Manager")
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );

                    if let Some(ref rel) = self.updater.available_release.clone() {
                        ui.add_space(6.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("Update v{}", rel.version))
                                        .size(11.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(p.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(11)),
                            )
                            .on_hover_text(format!(
                                "Fable Mod Manager v{} is available — click to review & install",
                                rel.version
                            ))
                            .clicked()
                        {
                            self.navigate_to_page(ActivePage::Updates);
                        }
                    }

                    if self.in_sample_mode {
                        ui.add_space(6.0);
                        theme::badge_pill(ui, "Sample library", p.gold, p.gold_soft);
                        if ui.button("Exit sample").clicked() {
                            exit_sample = true;
                        }
                    } else if self.game_dir.is_some() {
                        ui.add_space(8.0);
                        let play_modded = theme::primary_button(
                            ui,
                            &p,
                            Some(Icon::Play),
                            "Play Modded",
                            can_launch_modded,
                            if game_running {
                                "Fable is already running."
                            } else if !has_ready_mods {
                                "Set up FableExtMods before launching Modded."
                            } else {
                                "Fable.exe not found (or enable Steam launch in Launch options)."
                            },
                        );
                        if play_modded.clicked() {
                            launch_request = Some(LaunchMode::Modded);
                        }

                        let play_vanilla = ui
                            .add_enabled(can_launch_vanilla, egui::Button::new("Play Vanilla"))
                            .on_disabled_hover_text(if game_running {
                                "Fable is already running."
                            } else {
                                "Fable.exe not found (or enable Steam launch in Launch options)."
                            });
                        if play_vanilla.clicked() {
                            launch_request = Some(LaunchMode::Vanilla);
                        }

                        if theme::icon_button(
                            ui,
                            &p,
                            Icon::Gear,
                            28.0,
                            "Launch options",
                            "Launch options (Steam / direct exe / proxy status)",
                            self.launch_options_open,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.launch_options_open = true;
                        }

                        // Pre-Flight Launch Readiness Popover (BG3MM / DMM style)
                        if has_ready_mods && viewport_w >= 840.0 {
                            let issues = readiness_checks
                                .iter()
                                .filter(|c| c.state != CheckState::Pass)
                                .count();
                            let has_fail = readiness_checks
                                .iter()
                                .any(|c| c.state == CheckState::Fail);
                            let btn_text = if issues == 0 {
                                format!(
                                    "Readiness {}/{}",
                                    readiness_checks.len(),
                                    readiness_checks.len()
                                )
                            } else {
                                format!("Readiness ({issues})")
                            };
                            let col = if has_fail {
                                p.coral
                            } else if issues > 0 {
                                p.gold
                            } else {
                                p.accent_highlight
                            };
                            ui.menu_button(RichText::new(btn_text).size(12.0).strong().color(col), |ui| {
                                ui.set_min_width(310.0);
                                ui.label(
                                    RichText::new("Pre-Flight Launch Readiness")
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.separator();
                                for chk in &readiness_checks {
                                    let (glyph, c) = match chk.state {
                                        CheckState::Pass => ("✓", p.accent_highlight),
                                        CheckState::Warn => ("!", p.gold),
                                        CheckState::Fail => ("×", p.coral),
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(c, RichText::new(glyph).strong());
                                        ui.label(RichText::new(&chk.title).strong());
                                        ui.label(
                                            RichText::new(&chk.detail)
                                                .size(11.5)
                                                .color(p.text_secondary),
                                        );
                                        if chk.state != CheckState::Pass {
                                            let fix_lbl = match chk.id {
                                                "proxy" if self.vanilla_unmounted => Some("Re-mount"),
                                                "proxy"
                                                    if self.game_dir.as_deref().is_some_and(
                                                        launcher::is_vanilla_bypassed,
                                                    ) =>
                                                {
                                                    Some("Restore DLL")
                                                }
                                                "deps" => Some("Enable deps"),
                                                "order" => Some("Auto-sort"),
                                                "conflicts" => Some("Open explorer"),
                                                "logs" => Some("Inspect logs"),
                                                _ => None,
                                            };
                                            if let Some(lbl) = fix_lbl {
                                                if ui.small_button(lbl).clicked() {
                                                    readiness_fix = Some(chk.id);
                                                    ui.close();
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                        }
                    }

                    // Right-aligned primary actions + Quick Loadout Switcher + Command Palette
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if self.game_dir.is_some() {
                            let folder_btn = ui
                                .add_enabled(
                                    has_ready_mods && !game_running,
                                    egui::Button::new("Install folder…"),
                                )
                                .on_disabled_hover_text(if game_running {
                                    "Close the game before installing mods."
                                } else if self.install_status == InstallStatus::Vanilla {
                                    "Click \"Set up FableExtMods\" first."
                                } else {
                                    "Game folder not detected."
                                });
                            if folder_btn.clicked() {
                                if let Some(path) = self.platform.pick_mod_folder() {
                                    self.queue_install_path(path);
                                }
                            }

                            let install_btn = ui
                                .add_enabled(
                                    has_ready_mods && !game_running,
                                    egui::Button::new(
                                        RichText::new("Install mod…")
                                            .strong()
                                            .color(if has_ready_mods && !game_running {
                                                p.accent_highlight
                                            } else {
                                                p.text_muted
                                            }),
                                    )
                                    .fill(if has_ready_mods && !game_running {
                                        p.accent_soft
                                    } else {
                                        p.bg_card
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .on_disabled_hover_text(if game_running {
                                    "Close the game before installing mods."
                                } else if self.install_status == InstallStatus::Vanilla {
                                    "Click \"Set up FableExtMods\" first."
                                } else {
                                    "Game folder not detected."
                                });
                            if install_btn.clicked() {
                                if let Some(path) = self.platform.pick_mod_archive() {
                                    self.queue_install_path(path);
                                }
                            }

                            // Quick Loadout Switcher dropdown when loadouts exist
                            if has_ready_mods && !self.loadouts.is_empty() && viewport_w >= 920.0 {
                                ui.menu_button("Quick loadout ▾", |ui| {
                                    ui.label(
                                        RichText::new("Preview & switch loadout")
                                            .size(11.5)
                                            .color(p.text_muted),
                                    );
                                    ui.separator();
                                    for lo in &self.loadouts {
                                        if ui.button(&lo.name).clicked() {
                                            quick_preview_loadout = Some(lo.clone());
                                            ui.close();
                                        }
                                    }
                                });
                            }

                            if viewport_w >= 700.0
                                && theme::icon_button(
                                    ui,
                                    &p,
                                    Icon::Search,
                                    28.0,
                                    "Command palette",
                                    "Quick jump to any mod, page, or action (Ctrl+K)",
                                    self.command_palette_open,
                                    false,
                                    true,
                                )
                                .clicked()
                            {
                                self.command_palette_open = true;
                                self.command_palette_query.clear();
                                self.command_palette_selected = 0;
                                self.command_palette_focus_pending = true;
                            }
                        } else {
                            // Welcome header: Updates, Run doctor, and Theme toggle
                            let (theme_icon, theme_label) = match self.theme_mode {
                                ThemeMode::Dark => (Icon::Sun, "Light mode"),
                                ThemeMode::Light => (Icon::Moon, "Dark mode"),
                            };
                            if theme::icon_button(
                                ui,
                                &p,
                                theme_icon,
                                28.0,
                                theme_label,
                                "Switch between Albion Dark and Albion Light themes",
                                false,
                                false,
                                true,
                            )
                            .clicked()
                            {
                                toggle_theme_clicked = true;
                            }
                            if ui.button("Updates").clicked() {
                                self.navigate_to_page(ActivePage::Updates);
                            }
                            if ui.button("Run doctor").clicked() {
                                self.navigate_to_page(ActivePage::Doctor);
                            }
                        }
                    });
                });
            });

        if toggle_theme_clicked {
            self.toggle_theme();
        }

        if let Some(fix_id) = readiness_fix {
            match fix_id {
                "proxy" if self.vanilla_unmounted => self.execute_remount_modded(),
                "proxy" => {
                    if let Some(ref dir) = self.game_dir.clone() {
                        if launcher::prepare_launch_mode(dir, LaunchMode::Modded).is_ok() {
                            self.push_toast(
                                false,
                                "Restored version.dll from Vanilla bypass mode.".to_owned(),
                                None,
                            );
                            self.refresh_all();
                        }
                    }
                }
                "deps" => self.fix_all_disabled_deps(),
                "order" => self.auto_sort_load_order(),
                "conflicts" => self.navigate_to_page(ActivePage::DataConflicts),
                "logs" => self.navigate_to_page(ActivePage::Logs),
                _ => {}
            }
        }

        if let Some(lo) = quick_preview_loadout {
            if let Some(ref mods_dir) = self.mods_dir {
                let installed_ids: Vec<String> = self
                    .report
                    .as_ref()
                    .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                    .unwrap_or_default();
                self.loadout_preview = Some(preview_loadout(mods_dir, &lo, &installed_ids));
                self.active_page = ActivePage::Loadouts;
            }
        }

        if exit_sample {
            self.game_dir = None;
            self.mods_dir = None;
            self.in_sample_mode = false;
            self.active_page = ActivePage::Mods;
            self.report = None;
            self.loadouts.clear();
            self.loadout_preview = None;
            self.last_loadout_undo = None;
            self.log_entries.clear();
            self.bisect_session = None;
            self.vanilla_unmounted = false;
            self.toasts.clear();
            self.undo_stack.clear();
            self.selected_mod_id = None;
            self.selected_mod_config = None;
            self.conflict_report = ConflictReport::default();
            self.mod_disabled_deps.clear();
            self.mod_formats.clear();
            self.dependency_graph = DependencyGraph::default();
            self.out_of_order_mods.clear();
            self.storage_summary = StorageSummary::default();
            self.install_status = InstallStatus::NotFable;
            self.id_table_status = "Not selected".to_owned();
            self.discovered_installs = self.platform.discover_installs();
        }

        if let Some(mode) = launch_request {
            self.trigger_launch(mode);
        }

        // 2. Clean single-line Bottom Status Bar
        let status_frame = egui::Frame::new()
            .fill(p.bg_panel)
            .inner_margin(Margin::symmetric(14, 5))
            .stroke(Stroke::new(1.0, p.border_subtle));
        egui::Panel::bottom("status_bar")
            .frame(status_frame)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dot_col = if game_running || self.vanilla_unmounted {
                        p.gold
                    } else if has_ready_mods {
                        p.accent_highlight
                    } else {
                        p.text_muted
                    };
                    let (dot_r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(dot_r.center(), 3.5, dot_col);

                    let folder_display = if self.in_sample_mode {
                        "Practice Library (Samples)".to_owned()
                    } else {
                        self.game_dir
                            .as_deref()
                            .map_or_else(|| "No folder selected".to_owned(), compact_path_label)
                    };
                    let folder_lbl = ui.label(
                        RichText::new(folder_display)
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    if let Some(ref full) = self.game_dir {
                        folder_lbl.on_hover_text(full.display().to_string());
                    }

                    ui.separator();
                    let short_ver = self
                        .fablex_version
                        .split_whitespace()
                        .next()
                        .unwrap_or(&self.fablex_version);
                    ui.label(
                        RichText::new(format!("FableExt {short_ver}"))
                            .size(11.5)
                            .color(p.text_muted),
                    );

                    ui.separator();
                    let id_col = if self.id_table_status.starts_with("OK") || self.in_sample_mode {
                        p.text_secondary
                    } else if self.id_table_status.starts_with("Mismatch") {
                        p.coral
                    } else {
                        p.gold
                    };
                    ui.label(
                        RichText::new(format!("ID table: {}", self.id_table_status))
                            .size(11.5)
                            .color(id_col),
                    );

                    if self.storage_summary.total_mods_bytes > 0 && viewport_w >= 820.0 {
                        ui.separator();
                        ui.label(
                            RichText::new(format_bytes(self.storage_summary.total_mods_bytes))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if !self.conflict_report.all_conflicts.is_empty() {
                            theme::badge_pill(
                                ui,
                                &format!(
                                    "{} file conflict(s)",
                                    self.conflict_report.all_conflicts.len()
                                ),
                                p.gold,
                                p.gold_soft,
                            );
                        }
                        if viewport_w >= 860.0 {
                            ui.label(
                                RichText::new("Ctrl+K Palette · Ctrl+Z Undo")
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        }
                    });
                });
            });

        // 3. Collapsible Labeled Sidebar
        if self.game_dir.is_some() {
            let expanded = self
                .sidebar_collapsed_override
                .map_or(viewport_w >= 920.0, |collapsed| !collapsed);
            let compact_h = ctx.content_rect().height() < 460.0;
            let rail_w = if expanded { 158.0 } else { 48.0 };
            let total_mods = self.report.as_ref().map_or(0, |r| r.mods.len());
            let enabled_mods = self
                .report
                .as_ref()
                .map_or(0, |r| r.mods.iter().filter(|m| !m.player_off).count());
            let mods_badge = (total_mods > 0).then(|| format!("{enabled_mods}/{total_mods}"));
            let loadouts_badge =
                (!self.loadouts.is_empty()).then(|| self.loadouts.len().to_string());
            let conflicts_badge = (!self.conflict_report.all_conflicts.is_empty())
                .then(|| self.conflict_report.all_conflicts.len().to_string());

            let mut nav_target: Option<ActivePage> = None;
            let mut sidebar_theme_toggle = false;
            let mut open_mods_folder = false;
            let mut change_folder = false;
            let mut do_refresh = false;
            let mut toggle_collapse = false;

            let rail_frame = egui::Frame::new()
                .fill(p.bg_panel)
                .inner_margin(Margin::symmetric(8, if compact_h { 5 } else { 8 }))
                .stroke(Stroke::new(1.0, p.border_subtle));
            egui::Panel::left("nav_rail")
                .exact_size(rail_w)
                .frame(rail_frame)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = if compact_h { 1.5 } else { 3.5 };

                    // Sidebar header + collapse toggle
                    if expanded {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("WORKSPACE")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if theme::icon_button(
                                    ui,
                                    &p,
                                    Icon::SidebarToggle,
                                    22.0,
                                    "Toggle sidebar",
                                    "Collapse sidebar",
                                    false,
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    toggle_collapse = true;
                                }
                            });
                        });
                    } else {
                        ui.vertical_centered(|ui| {
                            if theme::icon_button(
                                ui,
                                &p,
                                Icon::SidebarToggle,
                                if compact_h { 20.0 } else { 28.0 },
                                "Toggle sidebar",
                                "Expand sidebar",
                                false,
                                false,
                                true,
                            )
                            .clicked()
                            {
                                toggle_collapse = true;
                            }
                        });
                    }
                    if !compact_h {
                        ui.add_space(2.0);
                    }

                    let nav_body = |ui: &mut Ui| {
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Home,
                            "Home",
                            "Albion dashboard, storage breakdown & quick actions",
                            expanded,
                            self.active_page == ActivePage::Home,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Home);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Mods,
                            "Mods",
                            "Installed mods, load order & inspector",
                            expanded,
                            self.active_page == ActivePage::Mods,
                            mods_badge.as_deref(),
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Mods);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Loadouts,
                            "Loadouts",
                            "Loadouts, Markdown export & FMM1 share codes",
                            expanded,
                            self.active_page == ActivePage::Loadouts,
                            loadouts_badge.as_deref(),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Loadouts);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::DataTree,
                            "Data & Conflicts",
                            "Global Conflict Matrix & Virtual Data Tree (MO2 Data view)",
                            expanded,
                            self.active_page == ActivePage::DataConflicts,
                            conflicts_badge.as_deref(),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::DataConflicts);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Logs,
                            "Logs",
                            "Runtime log viewer & Crash Triage",
                            expanded,
                            self.active_page == ActivePage::Logs,
                            None,
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Logs);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Bisector,
                            "Bisector",
                            "Guided Crash Bisector (find crashing mod)",
                            expanded,
                            self.active_page == ActivePage::Bisector
                                || self.bisect_session.is_some(),
                            self.bisect_session.is_some().then_some("Live"),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Bisector);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Tools,
                            "Tools",
                            "Save Guard, Clean Vanilla, MO2/Vortex Import, F10 Bridge, Support Bundle",
                            expanded,
                            self.active_page == ActivePage::Tools,
                            self.vanilla_unmounted.then_some("Vanilla"),
                            has_ready_mods,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Tools);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Doctor,
                            "Run doctor",
                            "Run FableExt Doctor diagnostics",
                            expanded,
                            self.active_page == ActivePage::Doctor,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Doctor);
                        }

                        let updates_badge = self
                            .updater
                            .available_release
                            .as_ref()
                            .map(|r| format!("v{}", r.version))
                            .or_else(|| {
                                self.updater
                                    .installed_update
                                    .as_ref()
                                    .map(|_| "Restart".to_owned())
                            });
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Updates,
                            "Updates",
                            "Automatic GitHub updates & offline SHA-256 verification",
                            expanded,
                            self.active_page == ActivePage::Updates,
                            updates_badge.as_deref(),
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Updates);
                        }

                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Preferences,
                            "Preferences",
                            "Theme, list density, launch options, storage & keyboard shortcuts",
                            expanded,
                            self.active_page == ActivePage::Preferences,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            nav_target = Some(ActivePage::Preferences);
                        }
                    };

                    if expanded {
                        let reserve = if compact_h { 70.0 } else { 142.0 };
                        ScrollArea::vertical()
                            .id_salt("expanded_nav_scroll")
                            .max_height((ui.available_height() - reserve).max(140.0))
                            .show(ui, nav_body);
                    } else if compact_h {
                        ScrollArea::vertical()
                            .id_salt("compact_nav_scroll")
                            .max_height((ui.available_height() - 62.0).max(120.0))
                            .show(ui, |ui| {
                                ui.vertical_centered(nav_body);
                            });
                    } else {
                        ScrollArea::vertical()
                            .id_salt("collapsed_nav_scroll")
                            .max_height((ui.available_height() - 150.0).max(160.0))
                            .show(ui, |ui| {
                                ui.vertical_centered(nav_body);
                            });
                    }

                    // Bottom-pinned utilities
                    let bottom_align = if expanded { Align::Min } else { Align::Center };
                    ui.with_layout(egui::Layout::bottom_up(bottom_align), |ui| {
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            Icon::Refresh,
                            "Refresh",
                            "Refresh mod list, conflicts & status",
                            expanded,
                            false,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            do_refresh = true;
                        }

                        if !self.in_sample_mode
                            && !compact_h
                            && theme::sidebar_nav_button(
                                ui,
                                &p,
                                Icon::ChangeFolder,
                                "Change folder…",
                                "Switch Fable installation folder",
                                expanded,
                                false,
                                None,
                                true,
                            )
                            .clicked()
                        {
                            change_folder = true;
                        }

                        if !compact_h
                            && theme::sidebar_nav_button(
                                ui,
                                &p,
                                Icon::Folder,
                                "Open mods folder",
                                "Open FableExtMods in Explorer",
                                expanded,
                                false,
                                None,
                                has_ready_mods,
                            )
                            .clicked()
                        {
                            open_mods_folder = true;
                        }

                        let (theme_icon, theme_label) = match self.theme_mode {
                            ThemeMode::Dark => (Icon::Sun, "Light mode"),
                            ThemeMode::Light => (Icon::Moon, "Dark mode"),
                        };
                        if theme::sidebar_nav_button(
                            ui,
                            &p,
                            theme_icon,
                            theme_label,
                            "Switch between Albion Dark and Albion Light themes",
                            expanded,
                            false,
                            None,
                            true,
                        )
                        .clicked()
                        {
                            sidebar_theme_toggle = true;
                        }
                    });
                });

            if toggle_collapse {
                self.sidebar_collapsed_override = Some(expanded);
            }
            if let Some(target) = nav_target {
                self.navigate_to_page(target);
            }
            if sidebar_theme_toggle {
                self.toggle_theme();
            }
            if open_mods_folder {
                if let Some(ref dir) = self.mods_dir {
                    if let Err(err) = self.platform.open_local_path(dir) {
                        self.push_toast(true, err, None);
                    }
                }
            }
            if change_folder {
                self.pick_and_open_game_folder();
            }
            if do_refresh {
                self.refresh_all();
            }
        }

        // 4. Master-Detail Right Inspector Panel (shown only on ActivePage::Mods)
        let wide_layout = ui.available_width() >= 760.0;
        let has_any_mods = self.report.as_ref().is_some_and(|r| !r.mods.is_empty());
        let show_inspector = self.active_page == ActivePage::Mods
            && has_ready_mods
            && has_any_mods
            && self.selected_mod_id.is_some()
            && (wide_layout || self.compact_inspector_open);

        if show_inspector {
            let inspector_frame = egui::Frame::new()
                .fill(p.bg_panel)
                .inner_margin(Margin::symmetric(14, 10))
                .stroke(Stroke::new(1.0, p.border_subtle));
            egui::Panel::right("mod_inspector")
                .resizable(true)
                .default_size(320.0)
                .min_size(280.0)
                .max_size(460.0)
                .frame(inspector_frame)
                .show(ui, |ui| {
                    self.render_inspector_panel(ui, &p);
                });
        }

        // 5. Central Workspace: Welcome Canvas OR Full-Page Active Workspace
        let mut bootstrap_clicked = false;
        let mut restore_proxy_clicked = false;
        let mut remount_from_banner = false;
        let mut open_discovered: Option<PathBuf> = None;
        let mut try_sample_clicked = false;
        let mut choose_folder_clicked = false;
        let mut rescan_clicked = false;
        let mut ack_game_update = false;
        let mut pick_id_table_for_update = false;
        let mut launch_vanilla_from_shield = false;

        let is_welcome_canvas = self.game_dir.is_none() && self.active_page == ActivePage::Mods;
        let central_frame = if is_welcome_canvas {
            egui::Frame::new().fill(p.bg_deep).inner_margin(Margin::ZERO)
        } else {
            egui::Frame::new()
                .fill(p.bg_deep)
                .inner_margin(Margin::symmetric(14, 10))
        };

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                // Welcome / Auto-Discovery screen (or Doctor / Updates opened from Welcome)
                if self.game_dir.is_none() {
                    match self.active_page {
                        ActivePage::Doctor => self.render_doctor_page(ui, &p),
                        ActivePage::Updates => self.render_updates_page(ui, &p),
                        _ => self.render_welcome_screen(
                            ui,
                            &p,
                            &mut choose_folder_clicked,
                            &mut try_sample_clicked,
                            &mut rescan_clicked,
                            &mut open_discovered,
                        ),
                    }
                    return;
                }

                // Dispatch full-page non-Mods workspaces cleanly!
                match self.active_page {
                    ActivePage::Home => {
                        self.render_home_dashboard(ui, &p);
                        return;
                    }
                    ActivePage::Loadouts => {
                        self.render_loadouts_page(ui, &p);
                        return;
                    }
                    ActivePage::DataConflicts => {
                        self.render_data_explorer_page(ui, &p);
                        return;
                    }
                    ActivePage::Logs => {
                        self.render_logs_page(ui, &p);
                        return;
                    }
                    ActivePage::Bisector => {
                        self.render_bisector_page(ui, &p);
                        return;
                    }
                    ActivePage::Tools => {
                        self.render_tools_page(ui, &p);
                        return;
                    }
                    ActivePage::Doctor => {
                        self.render_doctor_page(ui, &p);
                        return;
                    }
                    ActivePage::Updates => {
                        self.render_updates_page(ui, &p);
                        return;
                    }
                    ActivePage::Preferences => {
                        self.render_preferences_page(ui, &p);
                        return;
                    }
                    ActivePage::Mods => {}
                }

                // ActivePage::Mods persistent state alerts (game running, clean vanilla, update shield, bisector)
                if game_running {
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "The game is running. You can still switch mods on or off (changes apply on the next start), but Install and Remove are disabled until the game closes.",
                                )
                                .strong()
                                .color(p.gold),
                            );
                        });
                    ui.add_space(6.0);
                }

                // Clean Vanilla Restore ("Nuclear Unmount") active banner
                if self.vanilla_unmounted {
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.65)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    p.gold,
                                    RichText::new(
                                        "Clean Vanilla Restore is active — version.dll and load order are safely unmounted (all mods & configs preserved).",
                                    )
                                    .strong(),
                                );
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
                                    .clicked()
                                {
                                    remount_from_banner = true;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Game-Update Shield card (P2 #15)
                if let GameUpdateStatus::GameUpdated { ref exe_name, .. } = self.game_update_status
                {
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.6)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    p.gold,
                                    RichText::new(format!(
                                        "Fable updated ({exe_name} changed) — ID table may need refresh before launching Modded."
                                    ))
                                    .strong(),
                                );
                                if ui.button("Install ID table…").clicked() {
                                    pick_id_table_for_update = true;
                                }
                                if ui.button("Launch Vanilla safely").clicked() {
                                    launch_vanilla_from_shield = true;
                                }
                                if ui.button("Acknowledge new build").clicked() {
                                    ack_game_update = true;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Active Crash Bisector banner
                if self.bisect_session.is_some() {
                    egui::Frame::new()
                        .fill(p.accent_soft)
                        .stroke(Stroke::new(1.0, p.accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(
                                    p.accent_highlight,
                                    "Crash Bisector session is active — some mods are temporarily disabled for testing.",
                                );
                                if ui.button("Open Bisector").clicked() {
                                    self.active_page = ActivePage::Bisector;
                                }
                            });
                        });
                    ui.add_space(6.0);
                }

                // Vanilla onboarding card when Fable.exe exists without FableExtMods/
                if self.install_status == InstallStatus::Vanilla {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.accent.linear_multiply(0.7)))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(20))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(560.0));
                            ui.label(
                                RichText::new("Vanilla Fable installation detected")
                                    .size(18.0)
                                    .strong()
                                    .color(p.accent_highlight),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                "Fable.exe was found in this folder, but FableExtMods/ has not been initialized yet.",
                            );
                            ui.label(
                                RichText::new(
                                    "Click below to create the required FableExtMods/ layout safely without modifying Fable.exe or your saves.",
                                )
                                .color(p.text_secondary),
                            );
                            ui.add_space(12.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Set up FableExtMods")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    bootstrap_clicked = true;
                                }
                                if ui.button("Choose another folder…").clicked() {
                                    choose_folder_clicked = true;
                                }
                            });
                        });
                    return;
                }

                // Non-blocking repair / bypass notice on real Fable installs
                if !self.in_sample_mode && has_exe && !self.vanilla_unmounted {
                    if let Some(ref game_dir) = self.game_dir {
                        let bypassed = launcher::is_vanilla_bypassed(game_dir);
                        if bypassed {
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(
                                            p.gold,
                                            "Vanilla bypass is active (version.dll is parked as version.dll.fmm-disabled).",
                                        );
                                        if ui.button("Restore version.dll").clicked() {
                                            restore_proxy_clicked = true;
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        } else if let InstallStatus::Incomplete { ref missing } =
                            self.install_status
                        {
                            let missing_dirs =
                                missing.iter().any(|m| m.starts_with("FableExtMods"));
                            let missing_proxy = missing.iter().any(|m| m == "version.dll");
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.5)))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.colored_label(
                                            p.gold,
                                            format!(
                                                "Setup incomplete — missing: {}",
                                                missing.join(", ")
                                            ),
                                        );
                                        if missing_dirs
                                            && ui.button("Repair FableExtMods layout").clicked()
                                        {
                                            bootstrap_clicked = true;
                                        }
                                    });
                                    if missing_proxy {
                                        ui.label(
                                            RichText::new(
                                                "Place FableExt's version.dll next to Fable.exe before launching Modded.",
                                            )
                                            .size(12.0)
                                            .color(p.text_secondary),
                                        );
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    }
                }

                if !has_ready_mods {
                    ui.heading("Game folder not found");
                    ui.label(
                        "Choose a Fable installation folder containing Fable.exe or FableExtMods/, or pass --game-dir <path>.",
                    );
                    if ui.button("Choose game folder…").clicked() {
                        choose_folder_clicked = true;
                    }
                    return;
                }

                if let Some(ref rep) = self.report {
                    if let Some(ref warn) = rep.state_warning {
                        ui.colored_label(p.gold, format!("Warning: {warn}"));
                        ui.add_space(4.0);
                    }
                }

                self.render_mod_list_pane(ui, &p, wide_layout, game_running);
            });

        if bootstrap_clicked {
            self.run_bootstrap();
        }
        if remount_from_banner {
            self.execute_remount_modded();
        }
        if restore_proxy_clicked {
            if let Some(ref dir) = self.game_dir.clone() {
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
        if ack_game_update {
            if let (Some(ref game_dir), Some(ref mods_dir)) = (&self.game_dir, &self.mods_dir) {
                match update_shield::acknowledge_game_update(game_dir, mods_dir) {
                    Ok(_) => {
                        self.push_toast(
                            false,
                            "Updated Game-Update Shield baseline to the current executable."
                                .to_owned(),
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not save baseline hash: {err}"), None);
                    }
                }
            }
        }
        if pick_id_table_for_update {
            if let Some(path) = self.platform.pick_mod_archive() {
                self.queue_install_path(path);
            }
        }
        if launch_vanilla_from_shield {
            self.trigger_launch(LaunchMode::Vanilla);
        }
        if choose_folder_clicked {
            self.pick_and_open_game_folder();
        }
        if rescan_clicked {
            self.discovered_installs = self.platform.discover_installs();
        }
        if let Some(dir) = open_discovered {
            self.open_game_dir(dir, false);
        }
        if try_sample_clicked {
            let result = self.sample_library_opener.as_mut().map(|opener| opener());
            if let Some(res) = result {
                match res {
                    Ok(sample_dir) => self.open_game_dir(sample_dir, true),
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }

        // Live Drag-and-Drop Overlay whenever files hover over the window
        let hovered_count = ctx.input(|i| i.raw.hovered_files.len());
        if hovered_count > 0 && has_ready_mods && !game_running {
            theme::paint_drop_overlay(&ctx, &p, hovered_count);
        }

        // Floating Bottom-Right Toast Stack (zero layout shift + inline Undo!)
        if !self.any_modal_open() {
            match theme::paint_toast_stack(&ctx, &p, &self.toasts) {
                ToastAction::None => {}
                ToastAction::Dismiss(id) => self.toasts.retain(|t| t.id != id),
                ToastAction::Undo(id) => {
                    self.toasts.retain(|t| t.id != id);
                    self.execute_undo();
                }
            }
        }

        // Paint smooth scrim ONLY when a focused confirmation / overlay modal is active
        if self.any_modal_open() {
            theme::paint_modal_scrim(&ctx, &p);
        }

        self.render_install_confirm_modal(&ctx, &p);
        self.render_remove_confirm_modal(&ctx, &p);
        self.render_disable_guard_modal(&ctx, &p);
        self.render_launch_options_modal(&ctx, &p);
        self.render_vanilla_restore_confirm_modal(&ctx, &p);
        self.render_command_palette_modal(&ctx, &p);
        self.render_diff_viewer_modal(&ctx, &p);
        self.render_file_preview_modal(&ctx, &p);
        self.render_shortcuts_overlay_modal(&ctx, &p);
    }

    pub(crate) fn run_doctor_now(&mut self) {
        let doc = run_doctor(&DoctorOptions {
            game_dir: self.game_dir.clone(),
            mods_dir: self.mods_dir.clone(),
            exe: None,
            mod_manager: Some(ModManager::Auto),
            no_hash: false,
            reset_asset_strikes: false,
        });
        self.doctor_report_text = Some(format_report_text(&doc));
    }

    fn render_health_strip(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        enabled_count: usize,
        total_count: usize,
    ) -> bool {
        let conflict_count = self.conflict_report.all_conflicts.len();
        let dep_issue_mods = self.mod_disabled_deps.len();
        let (mount_text, mount_col) = if self.vanilla_unmounted {
            ("Unmounted", p.gold)
        } else if self
            .game_dir
            .as_deref()
            .is_some_and(launcher::is_vanilla_bypassed)
        {
            ("Vanilla bypass", p.gold)
        } else if matches!(self.game_update_status, GameUpdateStatus::GameUpdated { .. }) {
            ("Game updated", p.gold)
        } else if self.in_sample_mode {
            ("Sample mode", p.gold)
        } else {
            ("Modded ready", p.accent_highlight)
        };

        let mut fix_all_deps = false;
        let bar_resp = theme::card_frame(p, false, 12)
            .inner_margin(Margin::symmetric(14, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.columns(4, |cols| {
                    render_metric_cell(
                        &mut cols[0],
                        p,
                        "Active mods",
                        &format!("{enabled_count} / {total_count}"),
                        p.accent_highlight,
                        false,
                        false,
                    );

                    let conf_val = if conflict_count == 0 {
                        "None".to_owned()
                    } else {
                        format!("{conflict_count} active")
                    };
                    let conf_col = if conflict_count == 0 {
                        p.accent_highlight
                    } else {
                        p.gold
                    };
                    let conf_resp = render_metric_cell(
                        &mut cols[1],
                        p,
                        "File conflicts",
                        &conf_val,
                        conf_col,
                        self.conflicts_only,
                        conflict_count > 0,
                    );
                    if conflict_count > 0
                        && conf_resp
                            .on_hover_text("Click to filter only conflicting mods")
                            .clicked()
                    {
                        self.conflicts_only = !self.conflicts_only;
                    }

                    let dep_val = if dep_issue_mods == 0 {
                        "All satisfied".to_owned()
                    } else {
                        format!("{dep_issue_mods} need deps")
                    };
                    let dep_col = if dep_issue_mods == 0 {
                        p.accent_highlight
                    } else {
                        p.gold
                    };
                    let dep_resp = render_metric_cell(
                        &mut cols[2],
                        p,
                        "Dependencies",
                        &dep_val,
                        dep_col,
                        false,
                        dep_issue_mods > 0,
                    );
                    if dep_issue_mods > 0
                        && dep_resp
                            .on_hover_text("Click to enable all disabled required dependencies")
                            .clicked()
                    {
                        fix_all_deps = true;
                    }

                    render_metric_cell(
                        &mut cols[3],
                        p,
                        "Mount state",
                        mount_text,
                        mount_col,
                        false,
                        false,
                    );
                });
            })
            .response;

        // Subtle vertical hairlines separating the 4 metrics inside the unified bar
        let r = bar_resp.rect;
        let col_w = r.width() * 0.25;
        for i in 1..4 {
            let x = r.left() + col_w * (i as f32);
            ui.painter().line_segment(
                [pos2(x, r.top() + 10.0), pos2(x, r.bottom() - 10.0)],
                Stroke::new(1.0, p.border_subtle),
            );
        }

        ui.add_space(9.0);
        fix_all_deps
    }

    fn render_mod_list_pane(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        wide_layout: bool,
        game_running: bool,
    ) {
        let mods_snapshot = self.ordered_mod_entries();
        let total_count = mods_snapshot.len();
        let disabled_count = mods_snapshot.iter().filter(|m| m.player_off).count();
        let enabled_count = total_count.saturating_sub(disabled_count);
        let fav_count = mods_snapshot
            .iter()
            .filter(|m| self.mod_layout.favorites.contains(&m.mod_id))
            .count();

        let mut reset_order_clicked = false;
        let mut auto_sort_clicked = false;
        let mut bulk_action: Option<bool> = None;
        let mut fix_all_deps = false;
        let mut toggle_density_clicked = false;

        if total_count > 0 {
            if ui.available_width() >= 420.0 {
                fix_all_deps = self.render_health_strip(ui, p, enabled_count, total_count);
            }

            // Row 1: macOS Segmented Filter + Pill Search Bar + Clean Utility Controls
            ui.horizontal_wrapped(|ui| {
                egui::Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::same(3))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.spacing_mut().button_padding = vec2(7.0, 3.5);
                        ui.horizontal(|ui| {
                            for (filter, label) in [
                                (ModListFilter::All, format!("All ({total_count})")),
                                (ModListFilter::Enabled, format!("Enabled ({enabled_count})")),
                                (
                                    ModListFilter::Disabled,
                                    format!("Disabled ({disabled_count})"),
                                ),
                            ] {
                                let active = self.mod_filter == filter;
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
                                    self.mod_filter = filter;
                                }
                            }
                        });
                    });

                // Sleek Pill Search Box
                let search_w = if ui.available_width() < 260.0 {
                    68.0
                } else {
                    92.0
                };
                egui::Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(9, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (ic_r, _) =
                                ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            theme::draw_icon(ui.painter(), ic_r, Icon::Search, p.text_muted);
                            let search_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.search_query)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(search_w)
                                    .hint_text("Search…"),
                            );
                            if self.search_focus_pending {
                                search_resp.request_focus();
                                self.search_focus_pending = false;
                            }
                        });
                    });
                if !self.search_query.is_empty() && ui.small_button("Clear").clicked() {
                    self.search_query.clear();
                }

                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Categories")
                                .size(12.0)
                                .strong()
                                .color(if self.categories_bar_open {
                                    p.accent_highlight
                                } else {
                                    p.text_secondary
                                }),
                        )
                        .fill(if self.categories_bar_open {
                            p.accent_soft
                        } else {
                            p.bg_input
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    self.categories_bar_open = !self.categories_bar_open;
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Bulk")
                                .size(12.0)
                                .strong()
                                .color(if self.bulk_select_mode {
                                    p.accent_highlight
                                } else {
                                    p.text_secondary
                                }),
                        )
                        .fill(if self.bulk_select_mode {
                            p.accent_soft
                        } else {
                            p.bg_input
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .on_hover_text("Toggle bulk multi-select checkboxes")
                    .clicked()
                {
                    self.bulk_select_mode = !self.bulk_select_mode;
                    if !self.bulk_select_mode {
                        self.bulk_selected.clear();
                    }
                }

                let (dens_icon, dens_label, dens_tip) = match self.view_density {
                    ViewDensity::Comfortable => (
                        Icon::CompactView,
                        "Compact view",
                        "Switch to dense single-line MO2/Gale rows",
                    ),
                    ViewDensity::Compact => (
                        Icon::CardView,
                        "Comfortable view",
                        "Switch back to rich 2-row cards",
                    ),
                };
                if theme::icon_button(ui, p, dens_icon, 24.0, dens_label, dens_tip, false, false, true)
                    .clicked()
                {
                    toggle_density_clicked = true;
                }

                if !wide_layout
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Inspector")
                                    .size(12.0)
                                    .strong()
                                    .color(if self.compact_inspector_open {
                                        p.accent_highlight
                                    } else {
                                        p.text_secondary
                                    }),
                            )
                            .fill(if self.compact_inspector_open {
                                p.accent_soft
                            } else {
                                p.bg_input
                            })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                {
                    self.compact_inspector_open = !self.compact_inspector_open;
                }
            });

            // Row 2: Format chips, Favorites chip, Sort menu, Auto-sort & Reset order
            let mut format_counts: BTreeMap<ModFormatTag, usize> = BTreeMap::new();
            for m in &mods_snapshot {
                if let Some(tags) = self.mod_formats.get(&m.mod_id) {
                    for &t in tags {
                        *format_counts.entry(t).or_insert(0) += 1;
                    }
                }
            }
            let show_format_chips = format_counts.len() >= 2 || self.format_filter.is_some();
            let has_ooo = !self.out_of_order_mods.is_empty();
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if show_format_chips {
                    let all_active = self.format_filter.is_none();
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("All types")
                                    .size(11.5)
                                    .strong()
                                    .color(if all_active {
                                        p.accent_highlight
                                    } else {
                                        p.text_secondary
                                    }),
                            )
                            .fill(if all_active {
                                p.accent_soft
                            } else {
                                p.bg_input
                            })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(12)),
                        )
                        .clicked()
                    {
                        self.format_filter = None;
                    }
                    for (tag, count) in format_counts {
                        let active = self.format_filter == Some(tag);
                        let (fg, bg) = format_tag_colors(p, tag);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{} ({count})", tag.label()))
                                        .size(11.5)
                                        .strong()
                                        .color(if active { fg } else { p.text_secondary }),
                                )
                                .fill(if active { bg } else { p.bg_input })
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(12)),
                            )
                            .clicked()
                        {
                            self.format_filter = if active { None } else { Some(tag) };
                        }
                    }
                }

                if fav_count > 0 || self.favorites_only {
                    let fav_btn = egui::Button::new(
                        RichText::new(format!("Favorites ({fav_count})"))
                            .size(11.5)
                            .strong()
                            .color(if self.favorites_only {
                                p.gold
                            } else {
                                p.text_secondary
                            }),
                    )
                    .fill(if self.favorites_only {
                        p.gold_soft
                    } else {
                        p.bg_input
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(12));
                    if ui.add(fav_btn).clicked() {
                        self.favorites_only = !self.favorites_only;
                    }
                }

                if self.conflicts_only && ui.small_button("Clear conflicts filter").clicked() {
                    self.conflicts_only = false;
                }

                // Compact Sort menu (never takes extra label space)
                ui.menu_button(
                    RichText::new(format!("Sort: {} ▾", self.sort_mode.label()))
                        .size(11.5)
                        .color(p.text_secondary),
                    |ui| {
                        for mode in [
                            ModSortMode::LoadOrder,
                            ModSortMode::NameAsc,
                            ModSortMode::ConflictsDesc,
                            ModSortMode::SizeDesc,
                            ModSortMode::RecentDesc,
                        ] {
                            if ui
                                .selectable_label(self.sort_mode == mode, mode.label())
                                .clicked()
                            {
                                self.sort_mode = mode;
                                ui.close();
                            }
                        }
                    },
                );

                if !game_running && total_count > 1 && (has_ooo || self.explicit_load_order.is_some())
                {
                    let sort_btn = egui::Button::new(
                        RichText::new("Auto-sort")
                            .size(11.5)
                            .strong()
                            .color(if has_ooo { p.gold } else { p.text_secondary }),
                    )
                    .fill(if has_ooo {
                        p.gold_soft
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if has_ooo { p.gold } else { p.border_subtle },
                    ))
                    .corner_radius(CornerRadius::same(10));
                    if ui
                        .add(sort_btn)
                        .on_hover_text(
                            "Topologically sort load order so every dependency loads before its dependents",
                        )
                        .clicked()
                    {
                        auto_sort_clicked = true;
                    }
                }

                if self.explicit_load_order.is_some() && ui.small_button("Reset order").clicked() {
                    reset_order_clicked = true;
                }
            });

            if self.categories_bar_open {
                ui.add_space(5.0);
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("Add default categories").clicked() {
                                let existing: BTreeSet<String> = self
                                    .mod_layout
                                    .separators
                                    .iter()
                                    .map(|s| s.id.clone())
                                    .collect();
                                for sep in ModLayout::default_separators() {
                                    if !existing.contains(&sep.id) {
                                        self.mod_layout.separators.push(sep);
                                    }
                                }
                                if let Some(ref dir) = self.mods_dir {
                                    let _ = save_layout(dir, &self.mod_layout);
                                }
                            }
                            let lbl = ui.label("New category");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_category_input)
                                    .desired_width(120.0)
                                    .hint_text("Category title"),
                            )
                            .labelled_by(lbl.id);
                            for key in theme::CATEGORY_COLOR_KEYS {
                                let (fg, bg) = theme::category_colors(p, Some(key));
                                let active = self.new_category_color == key;
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("●").size(11.0).color(fg))
                                            .fill(if active { bg } else { Color32::TRANSPARENT })
                                            .stroke(Stroke::new(
                                                1.0,
                                                if active { fg } else { p.border_subtle },
                                            ))
                                            .corner_radius(CornerRadius::same(8)),
                                    )
                                    .on_hover_text(format!("Category color: {key}"))
                                    .clicked()
                                {
                                    self.new_category_color = key.to_owned();
                                }
                            }
                            if ui.small_button("Add category").clicked() {
                                let title = self.new_category_input.trim().to_owned();
                                if !title.is_empty() {
                                    let id = title
                                        .to_ascii_lowercase()
                                        .chars()
                                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                                        .collect::<String>();
                                    if !self.mod_layout.separators.iter().any(|s| s.id == id) {
                                        self.mod_layout.separators.push(CategorySeparator {
                                            id,
                                            title,
                                            collapsed: false,
                                            color: Some(self.new_category_color.clone()),
                                        });
                                        if let Some(ref dir) = self.mods_dir {
                                            let _ = save_layout(dir, &self.mod_layout);
                                        }
                                    }
                                    self.new_category_input.clear();
                                }
                            }
                        });
                    });
            }

            if self.bulk_select_mode {
                ui.add_space(5.0);
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("Selected: {}", self.bulk_selected.len()))
                                    .strong()
                                    .color(p.accent_highlight),
                            );
                            if ui.small_button("Select all").clicked() {
                                self.bulk_selected =
                                    mods_snapshot.iter().map(|m| m.mod_id.clone()).collect();
                            }
                            if ui.small_button("Clear selection").clicked() {
                                self.bulk_selected.clear();
                            }
                            if ui
                                .add_enabled(
                                    !self.bulk_selected.is_empty(),
                                    egui::Button::new("Enable selected"),
                                )
                                .clicked()
                            {
                                bulk_action = Some(true);
                            }
                            if ui
                                .add_enabled(
                                    !self.bulk_selected.is_empty(),
                                    egui::Button::new("Disable selected"),
                                )
                                .clicked()
                            {
                                bulk_action = Some(false);
                            }
                        });
                    });
            }
            ui.add_space(8.0);
        }

        if toggle_density_clicked {
            self.toggle_density();
        }
        if fix_all_deps {
            self.fix_all_disabled_deps();
        }
        if auto_sort_clicked {
            self.auto_sort_load_order();
        }
        if reset_order_clicked {
            if let Some(ref mods_dir) = self.mods_dir.clone() {
                let prev = self.explicit_load_order.clone();
                if let Err(err) = clear_load_order(mods_dir) {
                    self.push_toast(true, err.to_string(), None);
                } else {
                    self.push_toast(
                        false,
                        "Cleared fablex_load_order.json — using automatic dependency order."
                            .to_owned(),
                        Some(UndoEntry::LoadOrder {
                            previous_order: prev,
                            label: "resetting load order".to_owned(),
                        }),
                    );
                    self.refresh_all();
                }
            }
        }
        if let Some(enable_val) = bulk_action {
            let ids: Vec<String> = self.bulk_selected.iter().cloned().collect();
            self.apply_bulk_mod_switch(&ids, enable_val, "bulk mod switch");
        }

        if mods_snapshot.is_empty() {
            let proxy_ready = self.in_sample_mode
                || self
                    .game_dir
                    .as_deref()
                    .is_some_and(|g| g.join("version.dll").is_file());
            let mut pick_first_mod = false;
            let mut open_creator = false;
            ui.add_space(16.0);
            theme::card_frame(p, false, 14)
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(540.0));
                    ui.label(
                        RichText::new("Get Started with Fable Mod Manager")
                            .size(18.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Your FableExtMods workspace is ready — complete these quick steps to start playing modded.",
                        )
                        .size(12.5)
                        .color(p.text_secondary),
                    );
                    ui.add_space(12.0);
                    for (done, title, detail) in [
                        (
                            true,
                            "1. FableExtMods/ layout initialized",
                            "Config, loadouts, runtime, and staging directories are ready.",
                        ),
                        (
                            proxy_ready,
                            "2. FableExt proxy (version.dll)",
                            if proxy_ready {
                                "Detected next to Fable.exe — ready to load mods."
                            } else {
                                "Place FableExt's version.dll next to Fable.exe before launching Modded."
                            },
                        ),
                        (
                            false,
                            "3. Install your first mod",
                            "Drag and drop a .zip archive anywhere on this window, pick one below, or scaffold a starter mod.",
                        ),
                    ] {
                        ui.horizontal_wrapped(|ui| {
                            theme::badge_pill(
                                ui,
                                if done { "✓ Done" } else { "Next" },
                                if done { p.accent_highlight } else { p.gold },
                                if done { p.accent_soft } else { p.gold_soft },
                            );
                            ui.vertical(|ui| {
                                ui.label(RichText::new(title).strong().color(p.text_primary));
                                ui.label(RichText::new(detail).size(12.0).color(p.text_muted));
                            });
                        });
                        ui.add_space(6.0);
                    }
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !game_running,
                                egui::Button::new(
                                    RichText::new("Install first mod archive…")
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(p.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            pick_first_mod = true;
                        }
                        if ui.button("Open Mod Creator Wizard").clicked() {
                            open_creator = true;
                        }
                    });
                });
            if pick_first_mod {
                if let Some(path) = self.platform.pick_mod_archive() {
                    self.queue_install_path(path);
                }
            }
            if open_creator {
                self.tools.tab = ToolsTab::ModCreator;
                self.navigate_to_page(ActivePage::Tools);
            }
            self.last_visible_mod_ids.clear();
            return;
        }

        let needle = self.search_query.trim().to_ascii_lowercase();
        let mut visible_mods: Vec<(usize, ModListEntry)> = mods_snapshot
            .iter()
            .enumerate()
            .filter(|(_, entry)| match self.mod_filter {
                ModListFilter::All => true,
                ModListFilter::Enabled => !entry.player_off,
                ModListFilter::Disabled => entry.player_off,
            })
            .filter(|(_, entry)| {
                !self.favorites_only || self.mod_layout.favorites.contains(&entry.mod_id)
            })
            .filter(|(_, entry)| {
                !self.conflicts_only
                    || self
                        .conflict_report
                        .per_mod
                        .get(&entry.mod_id)
                        .is_some_and(|s| !s.conflicts.is_empty())
            })
            .filter(|(_, entry)| {
                self.format_filter.is_none_or(|want| {
                    self.mod_formats
                        .get(&entry.mod_id)
                        .is_some_and(|tags| tags.contains(&want))
                })
            })
            .filter(|(_, entry)| {
                needle.is_empty()
                    || entry.name.to_ascii_lowercase().contains(&needle)
                    || entry.mod_id.to_ascii_lowercase().contains(&needle)
            })
            .map(|(idx, e)| (idx, e.clone()))
            .collect();

        match self.sort_mode {
            ModSortMode::LoadOrder => {}
            ModSortMode::NameAsc => {
                visible_mods.sort_by(|a, b| {
                    a.1.name
                        .to_ascii_lowercase()
                        .cmp(&b.1.name.to_ascii_lowercase())
                });
            }
            ModSortMode::ConflictsDesc => {
                visible_mods.sort_by(|a, b| {
                    let ca = self
                        .conflict_report
                        .per_mod
                        .get(&a.1.mod_id)
                        .map_or(0, |s| s.conflicts.len());
                    let cb = self
                        .conflict_report
                        .per_mod
                        .get(&b.1.mod_id)
                        .map_or(0, |s| s.conflicts.len());
                    cb.cmp(&ca).then_with(|| a.0.cmp(&b.0))
                });
            }
            ModSortMode::SizeDesc => {
                visible_mods.sort_by(|a, b| {
                    let sa = self
                        .storage_summary
                        .per_mod_bytes
                        .get(&a.1.mod_id)
                        .copied()
                        .unwrap_or(0);
                    let sb = self
                        .storage_summary
                        .per_mod_bytes
                        .get(&b.1.mod_id)
                        .copied()
                        .unwrap_or(0);
                    sb.cmp(&sa).then_with(|| a.0.cmp(&b.0))
                });
            }
            ModSortMode::RecentDesc => {
                visible_mods.sort_by(|a, b| {
                    let ta = a
                        .1
                        .install_marker
                        .as_ref()
                        .map_or(0, |m| m.installed_unix_secs);
                    let tb = b
                        .1
                        .install_marker
                        .as_ref()
                        .map_or(0, |m| m.installed_unix_secs);
                    tb.cmp(&ta).then_with(|| a.0.cmp(&b.0))
                });
            }
        }
        self.last_visible_mod_ids = visible_mods.iter().map(|(_, e)| e.mod_id.clone()).collect();
        let can_reorder = !game_running && total_count > 1 && self.sort_mode == ModSortMode::LoadOrder;

        let mut toggle_action: Option<(String, bool)> = None;
        let mut favorite_toggle: Option<String> = None;
        let mut remove_request: Option<(String, String)> = None;
        let mut select_request: Option<(String, Option<InspectorTab>)> = None;
        let mut move_request: Option<(String, isize)> = None;
        let mut move_edge_request: Option<(String, bool)> = None;
        let mut drag_drop_reorder: Option<(usize, usize)> = None;
        let mut toggle_separator_idx: Option<usize> = None;
        let mut cycle_separator_color_idx: Option<usize> = None;
        let mut category_batch_action: Option<(Vec<String>, bool, String)> = None;
        let mut enable_deps_mod: Option<String> = None;
        let mut open_mod_folder_path: Option<PathBuf> = None;
        let mut copy_mod_id_req: Option<String> = None;

        if visible_mods.is_empty() {
            ui.add_space(12.0);
            ui.label(RichText::new("No mods match the current filter.").color(p.text_muted));
        } else {
            let separators = self.mod_layout.separators.clone();
            let has_categories = !separators.is_empty();
            ScrollArea::vertical()
                .id_salt("mod_list_scroll")
                .show(ui, |ui| {
                    if has_categories {
                        let mut rendered_ids = BTreeSet::new();
                        for (sep_idx, sep) in separators.iter().enumerate() {
                            let group: Vec<(usize, ModListEntry)> = visible_mods
                                .iter()
                                .filter(|(_, m)| {
                                    self.mod_layout
                                        .mod_categories
                                        .get(&m.mod_id)
                                        .is_some_and(|c| c == &sep.id)
                                })
                                .cloned()
                                .collect();
                            let (cat_fg, cat_bg) =
                                theme::category_colors(p, sep.color.as_deref());
                            let arrow = if sep.collapsed { "▶" } else { "▼" };
                            egui::Frame::new()
                                .fill(cat_bg)
                                .stroke(Stroke::new(1.0, cat_fg.linear_multiply(0.45)))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(format!(
                                                        "{arrow}  {} ({})",
                                                        sep.title,
                                                        group.len()
                                                    ))
                                                    .size(12.5)
                                                    .strong()
                                                    .color(cat_fg),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::NONE),
                                            )
                                            .clicked()
                                        {
                                            toggle_separator_idx = Some(sep_idx);
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button("●")
                                                    .on_hover_text("Cycle category color")
                                                    .clicked()
                                                {
                                                    cycle_separator_color_idx = Some(sep_idx);
                                                }
                                                if !group.is_empty() {
                                                    let cat_ids: Vec<String> = group
                                                        .iter()
                                                        .map(|(_, m)| m.mod_id.clone())
                                                        .collect();
                                                    if ui
                                                        .small_button("Disable all")
                                                        .on_hover_text(format!(
                                                            "Switch OFF all mods in '{}'",
                                                            sep.title
                                                        ))
                                                        .clicked()
                                                    {
                                                        category_batch_action = Some((
                                                            cat_ids.clone(),
                                                            false,
                                                            format!("disabling '{}'", sep.title),
                                                        ));
                                                    }
                                                    if ui
                                                        .small_button("Enable all")
                                                        .on_hover_text(format!(
                                                            "Switch ON all mods in '{}'",
                                                            sep.title
                                                        ))
                                                        .clicked()
                                                    {
                                                        category_batch_action = Some((
                                                            cat_ids,
                                                            true,
                                                            format!("enabling '{}'", sep.title),
                                                        ));
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(4.0);
                            for (_, m) in &group {
                                rendered_ids.insert(m.mod_id.clone());
                            }
                            if !sep.collapsed {
                                for (order_idx, entry) in &group {
                                    self.render_mod_row(
                                        ui,
                                        p,
                                        *order_idx,
                                        total_count,
                                        can_reorder,
                                        entry,
                                        game_running,
                                        &mut toggle_action,
                                        &mut favorite_toggle,
                                        &mut remove_request,
                                        &mut select_request,
                                        &mut move_request,
                                        &mut move_edge_request,
                                        &mut drag_drop_reorder,
                                        &mut enable_deps_mod,
                                        &mut open_mod_folder_path,
                                        &mut copy_mod_id_req,
                                    );
                                }
                            }
                        }

                        let uncategorized: Vec<(usize, ModListEntry)> = visible_mods
                            .iter()
                            .filter(|(_, m)| !rendered_ids.contains(&m.mod_id))
                            .cloned()
                            .collect();
                        if !uncategorized.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("Uncategorized ({})", uncategorized.len()))
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                            ui.add_space(3.0);
                            for (order_idx, entry) in &uncategorized {
                                self.render_mod_row(
                                    ui,
                                    p,
                                    *order_idx,
                                    total_count,
                                    can_reorder,
                                    entry,
                                    game_running,
                                    &mut toggle_action,
                                    &mut favorite_toggle,
                                    &mut remove_request,
                                    &mut select_request,
                                    &mut move_request,
                                    &mut move_edge_request,
                                    &mut drag_drop_reorder,
                                    &mut enable_deps_mod,
                                    &mut open_mod_folder_path,
                                    &mut copy_mod_id_req,
                                );
                            }
                        }
                    } else {
                        for (order_idx, entry) in &visible_mods {
                            self.render_mod_row(
                                ui,
                                p,
                                *order_idx,
                                total_count,
                                can_reorder,
                                entry,
                                game_running,
                                &mut toggle_action,
                                &mut favorite_toggle,
                                &mut remove_request,
                                &mut select_request,
                                &mut move_request,
                                &mut move_edge_request,
                                &mut drag_drop_reorder,
                                &mut enable_deps_mod,
                                &mut open_mod_folder_path,
                                &mut copy_mod_id_req,
                            );
                        }
                    }
                });
        }

        if let Some(fav_id) = favorite_toggle {
            self.toggle_favorite(&fav_id);
        }
        if let Some(sep_idx) = toggle_separator_idx {
            if let Some(sep) = self.mod_layout.separators.get_mut(sep_idx) {
                sep.collapsed = !sep.collapsed;
                if let Some(ref dir) = self.mods_dir {
                    let _ = save_layout(dir, &self.mod_layout);
                }
            }
        }
        if let Some(sep_idx) = cycle_separator_color_idx {
            if let Some(sep) = self.mod_layout.separators.get_mut(sep_idx) {
                let cur = sep.color.as_deref().unwrap_or("emerald");
                let pos = theme::CATEGORY_COLOR_KEYS
                    .iter()
                    .position(|k| k.eq_ignore_ascii_case(cur))
                    .unwrap_or(0);
                let next = theme::CATEGORY_COLOR_KEYS[(pos + 1) % theme::CATEGORY_COLOR_KEYS.len()];
                sep.color = Some(next.to_owned());
                if let Some(ref dir) = self.mods_dir {
                    let _ = save_layout(dir, &self.mod_layout);
                }
            }
        }
        if let Some((ids, en, lbl)) = category_batch_action {
            self.apply_bulk_mod_switch(&ids, en, &lbl);
        }
        if let Some((from_idx, to_idx)) = drag_drop_reorder {
            if from_idx != to_idx {
                let mut order: Vec<String> =
                    mods_snapshot.into_iter().map(|m| m.mod_id).collect();
                if from_idx < order.len() && to_idx < order.len() {
                    let item = order.remove(from_idx);
                    order.insert(to_idx, item);
                    self.apply_new_mod_order(order, "reordering mods");
                }
            }
        }
        if let Some((mod_id, delta)) = move_request {
            self.move_mod_by(&mod_id, delta);
        }
        if let Some((mod_id, to_top)) = move_edge_request {
            self.move_mod_to_edge(&mod_id, to_top);
        }
        if let Some((mod_id, tab)) = select_request {
            self.select_mod(mod_id, tab);
            if !wide_layout {
                self.compact_inspector_open = true;
            }
        }
        if let Some(mod_id) = enable_deps_mod {
            if let Some(ref mods_dir) = self.mods_dir.clone() {
                match enable_with_dependencies(mods_dir, &mod_id) {
                    Ok(enabled) => {
                        self.push_toast(
                            false,
                            format!("Enabled required dependencies: {}.", enabled.join(", ")),
                            None,
                        );
                        self.refresh_all();
                    }
                    Err(err) => self.push_toast(true, err.to_string(), None),
                }
            }
        }
        if let Some((mod_id, new_enabled)) = toggle_action {
            self.request_mod_toggle(mod_id, new_enabled);
        }
        if let Some(path) = open_mod_folder_path {
            if let Err(err) = self.platform.open_local_path(&path) {
                self.push_toast(true, err, None);
            }
        }
        if let Some(id) = copy_mod_id_req {
            ui.ctx().copy_text(id.clone());
            self.push_toast(false, format!("Copied mod ID '{id}' to clipboard."), None);
        }
        if let Some(req) = remove_request {
            self.pending_remove = Some(req);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_mod_row(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        order_idx: usize,
        total_count: usize,
        can_reorder: bool,
        entry: &ModListEntry,
        game_running: bool,
        toggle_action: &mut Option<(String, bool)>,
        favorite_toggle: &mut Option<String>,
        remove_request: &mut Option<(String, String)>,
        select_request: &mut Option<(String, Option<InspectorTab>)>,
        move_request: &mut Option<(String, isize)>,
        move_edge_request: &mut Option<(String, bool)>,
        drag_drop_reorder: &mut Option<(usize, usize)>,
        enable_deps_mod: &mut Option<String>,
        open_mod_folder_path: &mut Option<PathBuf>,
        copy_mod_id_req: &mut Option<String>,
    ) {
        let is_selected = self.selected_mod_id.as_deref() == Some(entry.mod_id.as_str());
        let is_fav = self.mod_layout.favorites.contains(&entry.mod_id);
        let compact = self.view_density == ViewDensity::Compact;
        let tags_owned = self
            .mod_formats
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();
        let primary_tag = primary_format_tag(&tags_owned);
        let is_configurable = tags_owned.contains(&ModFormatTag::Configurable);
        let has_ooo = self.out_of_order_mods.contains_key(&entry.mod_id);
        let disk_bytes = self
            .storage_summary
            .per_mod_bytes
            .get(&entry.mod_id)
            .copied();

        let hover_id = ui.scope_id().with(("card_hover", &entry.mod_id));
        let was_hovered = ui.data(|d| d.get_temp::<bool>(hover_id).unwrap_or(false));
        let emphasize_actions = is_selected || was_hovered;

        let card_radius = if compact { 9 } else { 12 };
        let frame = theme::card_frame(p, is_selected, card_radius).inner_margin(if compact {
            Margin {
                left: 12,
                right: 8,
                top: 5,
                bottom: 5,
            }
        } else {
            Margin {
                left: 14,
                right: 11,
                top: 10,
                bottom: 10,
            }
        });

        let (zone_resp, dropped_idx) = ui.dnd_drop_zone::<usize, ()>(frame, |ui| {
            ui.set_width(ui.available_width());

            // Row 1: Priority + Mod Emblem Avatar + Pill Toggle + Title + Quiet Version | Whisper-Quiet Actions
            ui.horizontal(|ui| {
                if can_reorder {
                    let drag_id = ui.scope_id().with(("drag_mod", &entry.mod_id));
                    ui.dnd_drag_source(drag_id, order_idx, |ui| {
                        ui.label(
                            RichText::new(format!("#{}", order_idx + 1))
                                .size(11.0)
                                .monospace()
                                .color(p.text_muted),
                        );
                    });
                } else {
                    ui.label(
                        RichText::new(format!("#{}", order_idx + 1))
                            .size(11.0)
                            .monospace()
                            .color(p.text_muted),
                    );
                }

                if self.bulk_select_mode {
                    let mut checked = self.bulk_selected.contains(&entry.mod_id);
                    if ui
                        .checkbox(&mut checked, format!("Select {}", entry.mod_id))
                        .changed()
                    {
                        if checked {
                            self.bulk_selected.insert(entry.mod_id.clone());
                        } else {
                            self.bulk_selected.remove(&entry.mod_id);
                        }
                    }
                }

                // Crisp Visual Mod Emblem Avatar
                let emblem_sz = if compact { 20.0 } else { 28.0 };
                let (emblem_rect, _) =
                    ui.allocate_exact_size(vec2(emblem_sz, emblem_sz), Sense::hover());
                theme::draw_mod_emblem(
                    ui.painter(),
                    emblem_rect,
                    p,
                    primary_tag,
                    !entry.player_off,
                );

                let mut enabled = !entry.player_off;
                let switch_label = format!("{} ({})", entry.name, entry.mod_id);
                if theme::pill_toggle(ui, p, &mut enabled, &switch_label).changed() {
                    *toggle_action = Some((entry.mod_id.clone(), enabled));
                }

                let title_col = if entry.player_off {
                    p.text_secondary
                } else {
                    p.text_primary
                };
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(&entry.name)
                                .size(if compact { 13.0 } else { 14.5 })
                                .strong()
                                .color(title_col),
                        )
                        .sense(Sense::click()),
                    )
                    .clicked()
                {
                    *select_request = Some((entry.mod_id.clone(), None));
                }

                if !entry.version.is_empty() {
                    ui.label(
                        RichText::new(format!("v{}", entry.version))
                            .size(11.5)
                            .color(p.text_muted),
                    );
                }

                if !compact {
                    // On cards, surface trust badges ONLY when elevated (Native / Game memory) to stay calm.
                    // Full trust level (including Sandboxed) is always displayed in the Inspector.
                    if entry.trust_level != ModTrustLevel::Sandboxed {
                        render_trust_badge(ui, p, entry.trust_level);
                    }
                } else {
                    // Compact single-line inline pills (Config + conflict indicator)
                    if is_configurable
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Config")
                                        .size(10.5)
                                        .strong()
                                        .color(p.accent_highlight),
                                )
                                .fill(p.accent_soft)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(10)),
                            )
                            .clicked()
                    {
                        *select_request =
                            Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                    }
                    if let Some(conf) = self.conflict_report.per_mod.get(&entry.mod_id) {
                        if !conf.overridden_by_mods.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Overridden by {}",
                                            conf.overridden_by_mods.len()
                                        ))
                                        .size(10.5)
                                        .color(p.gold),
                                    )
                                    .fill(p.gold_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(10)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                    }
                }

                // Whisper-quiet right-aligned icon cluster (fades in smoothly on hover or selection)
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let can_remove = !game_running && entry.managed_by_installer;
                    let remove_label = format!("Remove {}", entry.mod_id);
                    let remove_tip = if game_running {
                        "Close the game before removing mods."
                    } else if !entry.managed_by_installer {
                        "External / manual install (no .fablex-install.json). Switch it on/off here, or remove it where you installed it."
                    } else {
                        "Move this mod folder to the Recycle Bin (keeps settings)."
                    };
                    if theme::quiet_icon_button(
                        ui,
                        p,
                        Icon::Trash,
                        22.0,
                        &remove_label,
                        remove_tip,
                        false,
                        true,
                        can_remove,
                        emphasize_actions,
                    )
                    .clicked()
                    {
                        *remove_request = Some((entry.mod_id.clone(), entry.name.clone()));
                    }

                    if theme::quiet_icon_button(
                        ui,
                        p,
                        Icon::ChevronRight,
                        22.0,
                        &format!("Inspect {}", entry.mod_id),
                        "Inspect mod details, settings, conflicts, and logs",
                        is_selected,
                        false,
                        true,
                        emphasize_actions,
                    )
                    .clicked()
                    {
                        *select_request = Some((entry.mod_id.clone(), None));
                    }

                    if can_reorder {
                        if theme::quiet_icon_button(
                            ui,
                            p,
                            Icon::ArrowDown,
                            20.0,
                            &format!("Move down {}", entry.mod_id),
                            "Move down in load order (higher priority, wins overrides)",
                            false,
                            false,
                            order_idx + 1 < total_count,
                            emphasize_actions,
                        )
                        .clicked()
                        {
                            *move_request = Some((entry.mod_id.clone(), 1));
                        }
                        if theme::quiet_icon_button(
                            ui,
                            p,
                            Icon::ArrowUp,
                            20.0,
                            &format!("Move up {}", entry.mod_id),
                            "Move up in load order (earlier priority)",
                            false,
                            false,
                            order_idx > 0,
                            emphasize_actions,
                        )
                        .clicked()
                        {
                            *move_request = Some((entry.mod_id.clone(), -1));
                        }
                    }

                    if theme::quiet_icon_button(
                        ui,
                        p,
                        if is_fav { Icon::StarFilled } else { Icon::Star },
                        20.0,
                        &format!("Favorite {}", entry.mod_id),
                        if is_fav {
                            "Remove from favorites"
                        } else {
                            "Pin as favorite"
                        },
                        is_fav,
                        false,
                        true,
                        is_fav || emphasize_actions,
                    )
                    .clicked()
                    {
                        *favorite_toggle = Some(entry.mod_id.clone());
                    }
                });
            });

            // Row 2 (Comfortable density): editorial 1-line description + borderless tonal chips
            if !compact {
                if let Some(ref desc) = entry.description {
                    if !desc.trim().is_empty() {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.add_space(36.0);
                            ui.label(
                                RichText::new(crate::home_dashboard::truncate_one_line(desc, 72))
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        });
                    }
                }

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(36.0);
                    ui.spacing_mut().item_spacing.x = 5.0;

                    if entry.state != ModLoadState::On {
                        render_state_line(ui, p, entry);
                    } else if let Some(ref author) = entry.author {
                        if !author.trim().is_empty() {
                            ui.label(
                                RichText::new(format!("by {author}"))
                                    .size(11.5)
                                    .color(p.text_muted),
                            );
                        }
                    }

                    for &tag in &tags_owned {
                        let (fg, bg) = format_tag_colors(p, tag);
                        if tag == ModFormatTag::Configurable {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(tag.label()).size(11.0).strong().color(fg),
                                    )
                                    .fill(bg)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(11)),
                                )
                                .on_hover_text("Open visual TOML settings for this mod")
                                .clicked()
                            {
                                *select_request =
                                    Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                            }
                        } else {
                            theme::badge_pill(ui, tag.label(), fg, bg);
                        }
                    }

                    if has_ooo {
                        theme::badge_pill(ui, "Order warning", p.gold, p.gold_soft);
                    }
                    if let Some(pin) = self.mod_layout.pinned_positions.get(&entry.mod_id) {
                        let pin_lbl = match pin {
                            LoadOrderPin::Top => "Pinned Top",
                            LoadOrderPin::Bottom => "Pinned Bottom",
                        };
                        theme::badge_pill(ui, pin_lbl, p.purple, p.purple_soft);
                    }

                    if let Some(note) = self.mod_layout.notes.get(&entry.mod_id) {
                        let badge = ui.add(
                            egui::Button::new(
                                RichText::new("Note").size(11.0).color(p.text_secondary),
                            )
                            .fill(p.bg_input)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(11)),
                        );
                        if badge.on_hover_text(note).clicked() {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Overview)));
                        }
                    }

                    if let Some(conf) = self.conflict_report.per_mod.get(&entry.mod_id) {
                        if !conf.overrides_mods.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Overrides {}",
                                            conf.overrides_mods.len()
                                        ))
                                        .size(11.0)
                                        .strong()
                                        .color(p.accent_highlight),
                                    )
                                    .fill(p.accent_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(11)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                        if !conf.overridden_by_mods.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Overridden by {}",
                                            conf.overridden_by_mods.len()
                                        ))
                                        .size(11.0)
                                        .strong()
                                        .color(p.gold),
                                    )
                                    .fill(p.gold_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(11)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                    }

                    if !entry.player_off {
                        if let Some(disabled_deps) = self.mod_disabled_deps.get(&entry.mod_id) {
                            if !disabled_deps.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!(
                                                "Enable deps for {} ({})",
                                                entry.mod_id,
                                                disabled_deps.len()
                                            ))
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                        )
                                        .fill(p.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(11)),
                                    )
                                    .clicked()
                            {
                                *enable_deps_mod = Some(entry.mod_id.clone());
                            }
                        }
                    }

                    if !entry.managed_by_installer {
                        theme::badge_pill(ui, "External", p.gold, p.gold_soft);
                    }

                    if let Some(bytes) = disk_bytes {
                        if bytes > 0 {
                            ui.label(
                                RichText::new(format_bytes(bytes))
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        }
                    }
                });
            }
        });

        // Right-click Context Menu (MO2 / BG3MM / Modrinth staple!)
        let card_rect = zone_resp.response.rect;
        zone_resp.response.context_menu(|ui| {
            ui.label(RichText::new(&entry.name).strong().color(p.text_primary));
            ui.separator();
            let toggle_txt = if entry.player_off {
                "Enable mod"
            } else {
                "Disable mod"
            };
            if ui.button(toggle_txt).clicked() {
                *toggle_action = Some((entry.mod_id.clone(), entry.player_off));
                ui.close();
            }
            if can_reorder {
                ui.separator();
                if ui.add_enabled(order_idx > 0, egui::Button::new("Move to Top")).clicked() {
                    *move_edge_request = Some((entry.mod_id.clone(), true));
                    ui.close();
                }
                if ui.add_enabled(order_idx > 0, egui::Button::new("Move Up")).clicked() {
                    *move_request = Some((entry.mod_id.clone(), -1));
                    ui.close();
                }
                if ui
                    .add_enabled(order_idx + 1 < total_count, egui::Button::new("Move Down"))
                    .clicked()
                {
                    *move_request = Some((entry.mod_id.clone(), 1));
                    ui.close();
                }
                if ui
                    .add_enabled(order_idx + 1 < total_count, egui::Button::new("Move to Bottom"))
                    .clicked()
                {
                    *move_edge_request = Some((entry.mod_id.clone(), false));
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .button(if is_fav {
                    "Unpin favorite"
                } else {
                    "Pin favorite"
                })
                .clicked()
            {
                *favorite_toggle = Some(entry.mod_id.clone());
                ui.close();
            }
            if is_configurable && ui.button("Open mod settings").clicked() {
                *select_request = Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                ui.close();
            }
            if ui.button("Inspect conflicts").clicked() {
                *select_request = Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                ui.close();
            }
            if ui.button("Open mod folder").clicked() {
                *open_mod_folder_path = Some(entry.path.clone());
                ui.close();
            }
            if ui.button("Copy mod ID").clicked() {
                *copy_mod_id_req = Some(entry.mod_id.clone());
                ui.close();
            }
            if !game_running && entry.managed_by_installer {
                ui.separator();
                if ui
                    .button(RichText::new("Remove to Recycle Bin").color(p.coral))
                    .clicked()
                {
                    *remove_request = Some((entry.mod_id.clone(), entry.name.clone()));
                    ui.close();
                }
            }
        });

        // Paint subtle hover lift border + crisp 3px left status stripe on the card
        let hovered = ui.rect_contains_pointer(card_rect);
        ui.data_mut(|d| d.insert_temp(hover_id, hovered));
        if hovered && !is_selected {
            ui.painter().rect_stroke(
                card_rect,
                CornerRadius::same(card_radius),
                Stroke::new(1.0, p.border_strong),
                egui::StrokeKind::Inside,
            );
        }
        let stripe_col = match &entry.state {
            ModLoadState::On if is_selected => p.accent_highlight,
            ModLoadState::On => p.accent,
            ModLoadState::NotLoaded { .. } => p.coral,
            ModLoadState::OmittedFromLoadOrder => p.gold,
            ModLoadState::OffByPlayer | ModLoadState::OffInManager => {
                p.text_muted.linear_multiply(0.4)
            }
        };
        let stripe_pad = if compact { 6.0 } else { 10.0 };
        let stripe = Rect::from_min_max(
            pos2(card_rect.left() + 2.0, card_rect.top() + stripe_pad),
            pos2(card_rect.left() + 4.8, card_rect.bottom() - stripe_pad),
        );
        ui.painter()
            .rect_filled(stripe, CornerRadius::same(2), stripe_col);

        // Paint tactile insertion line during drag-and-drop reordering
        if zone_resp.response.dnd_hover_payload::<usize>().is_some() {
            theme::paint_drop_insertion_line(ui.painter(), card_rect, p);
        }

        if let Some(payload) = dropped_idx {
            *drag_drop_reorder = Some((*payload, order_idx));
        }

        ui.add_space(if compact { 4.0 } else { 7.5 });
    }

    fn render_welcome_screen(
        &self,
        ui: &mut Ui,
        p: &Palette,
        choose_folder_clicked: &mut bool,
        try_sample_clicked: &mut bool,
        rescan_clicked: &mut bool,
        open_discovered: &mut Option<PathBuf>,
    ) {
        let full_rect = ui.max_rect();
        theme::paint_albion_backdrop(ui.painter(), full_rect, self.theme_mode);

        let card_bg = if p.is_dark {
            Color32::from_rgba_unmultiplied(18, 22, 29, 240)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 244)
        };
        let shadow_alpha = if p.is_dark { 130 } else { 36 };

        ScrollArea::vertical().show(ui, |ui| {
            let avail_w = ui.available_width();
            let avail_h = ui.available_height();
            let card_w = (avail_w - 40.0).clamp(320.0, 560.0);
            let compact = avail_h < 420.0;
            let top_pad = if compact {
                12.0
            } else {
                ((avail_h - 340.0) * 0.32).clamp(20.0, 88.0)
            };

            ui.add_space(top_pad);
            ui.horizontal(|ui| {
                let side_pad = ((avail_w - card_w) * 0.5).max(16.0);
                ui.add_space(side_pad);

                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(14))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 12],
                        blur: 30,
                        spread: 2,
                        color: Color32::from_black_alpha(shadow_alpha),
                    })
                    .inner_margin(Margin::symmetric(26, if compact { 16 } else { 24 }))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(card_w - 52.0);
                            ui.vertical_centered(|ui| {
                                let logo_sz = if compact { 48.0 } else { 64.0 };
                                let (emblem_rect, _) =
                                    ui.allocate_exact_size(vec2(logo_sz, logo_sz), Sense::hover());
                                theme::draw_brand_logo(ui, emblem_rect);
                                ui.add_space(if compact { 8.0 } else { 12.0 });
                                ui.label(
                                    RichText::new("Welcome to Fable Mod Manager")
                                        .size(if compact { 19.0 } else { 23.0 })
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.add_space(5.0);
                                ui.label(
                                    RichText::new(
                                        "Point at your modded or vanilla Fable installation, or explore the built-in practice library before launch.",
                                    )
                                    .size(13.0)
                                    .color(p.text_secondary),
                                );
                                ui.add_space(if compact { 12.0 } else { 16.0 });
                            });

                            ui.columns(1, |cols| {
                                cols[0].with_layout(
                                    egui::Layout::top_down(Align::Center),
                                    |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            let row_pad =
                                                ((ui.available_width() - 454.0) * 0.5).max(0.0);
                                            if row_pad > 0.0 {
                                                ui.add_space(row_pad);
                                            }
                                            let choose_btn = egui::Button::new(
                                                RichText::new("Choose game folder…")
                                                    .size(13.5)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(p.accent)
                                            .stroke(Stroke::new(
                                                1.0,
                                                p.accent_highlight.linear_multiply(0.6),
                                            ))
                                            .corner_radius(CornerRadius::same(8))
                                            .min_size(vec2(0.0, 34.0));
                                            if ui.add(choose_btn).clicked() {
                                                *choose_folder_clicked = true;
                                            }

                                            if self.sample_library_opener.is_some() {
                                                let sample_btn = egui::Button::new(
                                                    RichText::new("Try sample library")
                                                        .size(13.5)
                                                        .strong()
                                                        .color(p.gold),
                                                )
                                                .fill(p.gold_soft)
                                                .stroke(Stroke::new(
                                                    1.0,
                                                    p.gold.linear_multiply(0.55),
                                                ))
                                                .corner_radius(CornerRadius::same(8))
                                                .min_size(vec2(0.0, 34.0));
                                                if ui.add(sample_btn).clicked() {
                                                    *try_sample_clicked = true;
                                                }
                                            }

                                            let scan_btn = egui::Button::new(
                                                RichText::new("Scan for installations")
                                                    .size(13.0)
                                                    .color(p.text_primary),
                                            )
                                            .corner_radius(CornerRadius::same(8))
                                            .min_size(vec2(0.0, 34.0));
                                            if ui.add(scan_btn).clicked() {
                                                *rescan_clicked = true;
                                            }
                                        });
                                    },
                                );
                            });

                            ui.add_space(if compact { 10.0 } else { 16.0 });
                            ui.separator();
                            ui.add_space(if compact { 8.0 } else { 10.0 });

                            if !self.discovered_installs.is_empty() {
                                ui.label(
                                    RichText::new("Detected Fable installations")
                                        .size(12.5)
                                        .strong()
                                        .color(p.accent_highlight),
                                );
                                ui.add_space(6.0);
                                for item in &self.discovered_installs {
                                    egui::Frame::new()
                                        .fill(p.bg_card)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal_wrapped(|ui| {
                                                theme::badge_pill(
                                                    ui,
                                                    &format!("[{}]", item.store.label()),
                                                    p.accent_highlight,
                                                    p.accent_soft,
                                                );
                                                theme::badge_pill(
                                                    ui,
                                                    &format!("[{}]", item.state.label()),
                                                    p.gold,
                                                    p.gold_soft,
                                                );
                                                ui.label(
                                                    RichText::new(item.path.display().to_string())
                                                        .size(12.0)
                                                        .color(p.text_secondary),
                                                );
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(format!(
                                                                "Open {}",
                                                                item.path.display()
                                                            ))
                                                            .color(Color32::WHITE),
                                                        )
                                                        .fill(p.accent),
                                                    )
                                                    .clicked()
                                                {
                                                    *open_discovered = Some(item.path.clone());
                                                }
                                            });
                                        });
                                    ui.add_space(4.0);
                                }
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    let pill_pad = ((ui.available_width() - 404.0) * 0.5).max(0.0);
                                    if pill_pad > 0.0 {
                                        ui.add_space(pill_pad);
                                    }
                                    theme::badge_pill(
                                        ui,
                                        "100% Offline",
                                        p.accent_highlight,
                                        p.accent_soft,
                                    );
                                    theme::badge_pill(
                                        ui,
                                        "Virtual Data Explorer",
                                        p.text_secondary,
                                        p.bg_card,
                                    );
                                    theme::badge_pill(
                                        ui,
                                        "Visual TOML Editor",
                                        p.text_secondary,
                                        p.bg_card,
                                    );
                                    theme::badge_pill(
                                        ui,
                                        "Crash Bisector",
                                        p.text_secondary,
                                        p.bg_card,
                                    );
                                });
                                if !compact {
                                    ui.add_space(8.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(
                                                "No Fable installation was auto-detected yet. Choose your folder above, try the sample library, or pass --game-dir <path>.",
                                            )
                                            .size(12.0)
                                            .color(p.text_muted),
                                        );
                                    });
                                }
                            }
                        });
                    });
            });
            ui.add_space(24.0);
        });
    }

    fn render_install_confirm_modal(&mut self, ctx: &egui::Context, p: &Palette) {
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
                            !blocked_unmanaged,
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
            if let Some(plan) = self.active_install_plan.take() {
                match commit_install(plan, CommitOptions::default()) {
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
                        self.push_toast(false, joined, None);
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
                self.refresh_all();
                self.advance_install_queue();
            }
        }
    }

    fn render_remove_confirm_modal(&mut self, ctx: &egui::Context, _p: &Palette) {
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
                    Ok(_) => {
                        history::record_event(
                            mods_dir,
                            HistoryKind::Remove,
                            format!("Removed '{mod_id}' to Recycle Bin"),
                        );
                        self.push_toast(
                            false,
                            format!(
                                "Moved '{mod_id}' to the Recycle Bin (settings in _config/{mod_id}.toml kept)."
                            ),
                            None,
                        );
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

fn render_metric_cell(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    value: &str,
    value_col: Color32,
    highlighted: bool,
    interactive: bool,
) -> egui::Response {
    let resp = egui::Frame::new()
        .fill(if highlighted {
            p.gold_soft
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(label)
                    .size(10.5)
                    .color(p.text_muted),
            );
            ui.add_space(1.0);
            ui.label(RichText::new(value).size(14.0).strong().color(value_col));
        })
        .response;
    if interactive && ui.rect_contains_pointer(resp.rect) {
        ui.painter().rect_filled(
            resp.rect,
            CornerRadius::same(8),
            p.bg_card_hover.linear_multiply(0.55),
        );
    }
    resp.interact(Sense::click())
}

pub(crate) fn primary_format_tag(tags: &[ModFormatTag]) -> Option<ModFormatTag> {
    [
        ModFormatTag::NativeDll,
        ModFormatTag::Assets,
        ModFormatTag::Patch,
        ModFormatTag::Lua,
        ModFormatTag::Configurable,
    ]
    .into_iter()
    .find(|want| tags.contains(want))
}

fn format_tag_colors(p: &Palette, tag: ModFormatTag) -> (Color32, Color32) {
    match tag {
        ModFormatTag::Lua => (p.blue, p.blue_soft),
        ModFormatTag::Patch => (p.purple, p.purple_soft),
        ModFormatTag::Assets => (p.gold, p.gold_soft),
        ModFormatTag::NativeDll => (p.coral, p.coral_soft),
        ModFormatTag::Configurable => (p.accent_highlight, p.accent_soft),
    }
}

fn derive_mods_dir(game_dir: Option<&Path>) -> Option<PathBuf> {
    game_dir.map(|g| {
        if g.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("FableExtMods"))
        {
            g.to_path_buf()
        } else {
            g.join("FableExtMods")
        }
    })
}

fn inspect_game_root(game_dir: Option<&Path>) -> InstallStatus {
    let Some(dir) = game_dir else {
        return InstallStatus::NotFable;
    };
    if dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("FableExtMods"))
    {
        if let Some(parent) = dir.parent() {
            if bootstrap::has_game_executable(parent) {
                return bootstrap::inspect(parent);
            }
        }
        return if dir.is_dir() {
            InstallStatus::ModdedReady
        } else {
            InstallStatus::NotFable
        };
    }
    bootstrap::inspect(dir)
}

fn compact_path_label(path: &Path) -> String {
    let raw = path.display().to_string();
    if raw.chars().count() <= 44 {
        return raw;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&raw);
    let parent = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    match parent {
        Some(parent_name) => format!("…\\{parent_name}\\{name}"),
        None => name.to_owned(),
    }
}

pub(crate) fn render_trust_badge(ui: &mut Ui, p: &Palette, trust: ModTrustLevel) {
    let (text, fg, bg) = match trust {
        ModTrustLevel::Native => ("Native", p.coral, p.coral_soft),
        ModTrustLevel::GameMemoryAccess => ("Game memory", p.gold, p.gold_soft),
        ModTrustLevel::Sandboxed => ("Sandboxed", p.accent_highlight, p.accent_soft),
    };
    theme::badge_pill(ui, text, fg, bg);
}

pub(crate) fn render_state_line(ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
    match &entry.state {
        ModLoadState::On => {
            ui.colored_label(p.accent_highlight, RichText::new("● On").size(12.0));
        }
        ModLoadState::OffByPlayer => {
            ui.label(
                RichText::new("○ Off (switched off by you — FX-I011)")
                    .size(12.0)
                    .color(p.text_muted),
            );
        }
        ModLoadState::OffInManager => {
            ui.label(
                RichText::new("○ Off (disabled in mod manager)")
                    .size(12.0)
                    .color(p.text_muted),
            );
        }
        ModLoadState::OmittedFromLoadOrder => {
            ui.colored_label(
                p.gold,
                RichText::new("● Not loaded: omitted by fablex_load_order.json").size(12.0),
            );
        }
        ModLoadState::NotLoaded { code, summary, .. } => {
            let plain = codes::lookup(code).map_or("", |h| h.title);
            let msg = if plain.is_empty() {
                format!("● Not loaded ({code}): {summary}")
            } else {
                format!("● Not loaded ({code}): {plain} — {summary}")
            };
            ui.colored_label(p.coral, RichText::new(msg).size(12.0));
        }
    }
}

impl eframe::App for ModsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.render(ui);
    }
}
