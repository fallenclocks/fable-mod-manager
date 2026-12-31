//! Core `egui` / `eframe` application state and UI for `Fable Mod Manager` / `FableExt Mods` (`#287`).
//!
//! Five sidebar destinations (`app/navigation.rs`) lead to full-page workspaces. The top bar holds
//! play and **Add mod**. One line below it (`app/attention.rs`) appears only when something needs
//! attention, and the setup checklist (`app/setup.rs`) stays on Home until every step is done.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use egui::{
    pos2, vec2, Align, Color32, CornerRadius, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
};
use fablex_cli::commands::doctor::{format_report_text, run_doctor, DoctorOptions};
use fablex_cli::ModManager;
use fablex_install::{
    clear_load_order, commit_install, enable_with_dependencies,
    find_matching_loadout, list_loadouts,
    load_mods_state, prepare_install_or_ask, prepare_modpack_with, preview_loadout, InstallError, remove_mod,
    save_layout, save_load_order, set_mod_enabled, ArchiveLimits, CategorySeparator, CommitOptions,
    DependencyGraph, InstallOutcome, InstallPlan, LoadOrderPin, Loadout, LoadoutPreview,
    LoadoutUndoSnapshot, ModLayout, ModListEntry, ModListReport, ModLoadState, PlannedPayload,
    ProgramFiles, SourceUrl,
};
use fablex_scene::{BisectSessionState, ModTrustLevel, Severity};

use crate::bootstrap::{self, InstallStatus};
use crate::config_editor::ModConfigDocument;
use crate::conflicts::ConflictReport;
use crate::cosave_guard;
use crate::data_explorer::DataExplorerState;
use crate::diff_view::{self, FileDiffResult, TextPreview};
use crate::discovery::{self, DiscoveredInstall};
use crate::game_menu_ui::GameMenuDialog;
use crate::global_config::GlobalConfigHit;
use crate::history::{self, HistoryEntry, HistoryKind};
use crate::inspector::InspectorTab;
use crate::install_diff::{self, ModUpdateDiff};
use crate::ipc::IpcServer;
use crate::kept_copies_ui::KeptCopiesState;
use crate::launcher::{self, LaunchMode};
use crate::log_viewer::{self, LogEntry, LogFilter, LogLevel};
use crate::mod_formats::ModFormatTag;
use crate::mod_insights::{
    evaluate_launch_readiness, format_bytes, CheckState, ReadinessInput, StorageSummary,
    UndoEntry,
};
use crate::hash_cache::HashMode;
use crate::last_session::LastSession;
use crate::old_copies_ui::OldCopiesState;
use crate::power_tools;
use crate::scan::{self, GameFiles, Scanner};
use crate::setting_drafts::SettingDrafts;
use crate::source_links_ui::SourceLinksState;
use crate::shared_changes::SharedChanges;
use crate::theme::{
    self, AccentColor, Icon, Palette, ThemeMode, ToastItem, UiScale, ViewDensity,
};
use crate::ui_panels::{ToolsModalState, ToolsTab, UpdaterModalState};
use crate::update_shield::{self, GameUpdateStatus};
use crate::updater::{
    self, InstalledUpdate, RemoteRelease, UpdateBackend, UpdateCheckOutcome, Version,
};
use crate::vanilla_restore;
use crate::win_shell;
use crate::wording::{self, ModNames};

pub use downloads::OnlineSetup;

#[cfg(test)]
mod action_benchmark;
mod attention;
mod background;
mod fableext_dialog;
mod downloads;
mod file_check;
#[cfg(test)]
mod game_menu_tests;
mod game_search;
mod game_fit_dialog;
mod game_support_dialog;
#[cfg(test)]
mod game_search_tests;
mod header;
mod install_modals;
mod install_options_dialog;
pub(crate) mod library_jobs;
mod mod_updates;
mod modpack_dialog;
mod mods_page;
mod navigation;
mod open_folder;
mod refresh;
#[cfg(test)]
mod notice_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
pub(crate) mod scan_tests;
mod setup;
mod setup_check;
#[cfg(test)]
pub(crate) mod slow_job_tests;
#[cfg(test)]
mod library_job_tests;
mod shell;
mod sidebar;
mod status_bar;
mod welcome;
mod workspace;

pub(crate) use self::attention::{AttentionAction, AttentionItem};
pub use self::game_search::{GameFinder, KnownFolder};
use self::game_search::{GameSearch, SearchGoal};
pub(crate) use self::header::ROOM_FOR_ALL_BUTTONS;
pub(crate) use self::library_jobs::LibraryRead;
pub(crate) use self::navigation::Section;
pub(crate) use self::shell::FrameFacts;

/// History entry written when the game is started with mods.
const LAUNCHED_WITH_MODS: &str = "Started the game with mods.";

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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum ActivePage {
    Home,
    #[default]
    Mods,
    Loadouts,
    /// Lists what needs attention and every tool that helps to find a cause.
    FixProblem,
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
    /// Opens a checked web address in the player's browser. Called only after the player confirmed
    /// the full address, or clicked to sign in on it; never pass one to [`Self::open_local_path`].
    fn open_web_address(&mut self, _url: &SourceUrl) -> Result<(), String> {
        Err("Opening web addresses is not available here. Copy the address instead.".to_owned())
    }
    /// Starts another program with `args`. Used only for the one that opened `nxm://` links before.
    fn start_program(&mut self, _program: &Path, _args: &[String]) -> Result<(), String> {
        Err("Starting other programs is not available here.".to_owned())
    }
    /// Opens a folder picker for a *Fable* installation or `FableExtMods` folder.
    fn pick_game_folder(&mut self) -> Option<PathBuf> {
        None
    }
    /// Opens a file picker for update packages, `.sha256` manifests, `.fxcs` saves, or profiles.
    fn pick_any_file(&mut self, _title: &str) -> Option<PathBuf> {
        None
    }
    /// Opens a folder picker for the folder holding the game's own saves.
    fn pick_save_folder(&mut self, _title: &str) -> Option<PathBuf> {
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
    /// How to find *Fable* installations across supported storefronts. The app calls the result
    /// on a worker thread, because it can take long.
    fn game_finder(&self) -> GameFinder {
        Arc::new(Vec::new)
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

    fn open_web_address(&mut self, url: &SourceUrl) -> Result<(), String> {
        win_shell::open_web_address(url)
    }

    fn start_program(&mut self, program: &Path, args: &[String]) -> Result<(), String> {
        std::process::Command::new(program).args(args).spawn().map(drop).map_err(|e| e.to_string())
    }

    fn pick_game_folder(&mut self) -> Option<PathBuf> {
        win_shell::pick_game_folder()
    }

    fn pick_any_file(&mut self, title: &str) -> Option<PathBuf> {
        win_shell::pick_any_file(title)
    }

    fn pick_save_folder(&mut self, title: &str) -> Option<PathBuf> {
        win_shell::pick_save_folder(title)
    }

    fn launch_game(
        &mut self,
        game_dir: &Path,
        mode: LaunchMode,
        use_steam: bool,
        extra_args: &[String],
    ) -> Result<(), String> {
        launcher::launch(game_dir, mode, use_steam, extra_args)
            .map_err(|err| format!("Could not start the game: {err}"))
    }

    fn game_finder(&self) -> GameFinder {
        Arc::new(discovery::discover_all)
    }
}

/// How long clicks on Play are ignored after the game was started.
const START_PAUSE: std::time::Duration = std::time::Duration::from_secs(5);

/// Complete state of the `Fable Mod Manager` / `FableExt Mods` window.
pub struct ModsApp {
    pub(crate) game_dir: Option<PathBuf>,
    pub(crate) mods_dir: Option<PathBuf>,
    pub(crate) install_status: InstallStatus,
    pub(crate) in_sample_mode: bool,
    discovered_installs: Vec<DiscoveredInstall>,
    /// The last search ended without finding the game.
    game_not_found: bool,
    game_search: GameSearch,
    folder_opening: open_folder::FolderOpening,
    setup_check: setup_check::SetupCheck,
    file_check: file_check::FileCheck,
    jobs: library_jobs::LibraryJobs,
    pub(crate) report: Option<ModListReport>,
    pub(crate) id_table_status: String,
    pending_sources: VecDeque<PathBuf>,
    active_install_plan: Option<InstallPlan>,
    /// A modpack that was read and waits for the player's decision.
    modpack: Option<modpack_dialog::ModpackPrompt>,
    active_install_diffs: Vec<Option<ModUpdateDiff>>,
    /// The options of the mod that is being installed. Stays open behind the last question.
    install_options: Option<install_options_dialog::OptionsPrompt>,
    pending_remove: Option<(String, String)>,
    pub(crate) pending_disable_guard: Option<(String, String, Vec<String>)>,
    pub(crate) setup_report: Option<fablex_cli::commands::doctor::DoctorReport>,
    last_refresh: Instant,
    scanner: Scanner,
    /// Refresh problem already shown to the player.
    scan_problem: Option<String>,
    pub(crate) game_files: GameFiles,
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
    /// Settings that were changed but not saved before another mod was chosen.
    pub(crate) unsaved_configs: BTreeMap<String, ModConfigDocument>,
    /// The same changes on disk, for the next time the app opens.
    pub(crate) setting_drafts: SettingDrafts,
    pub(crate) shortcuts_overlay_open: bool,
    pub(crate) active_diff_view: Option<FileDiffResult>,
    pub(crate) active_file_preview: Option<TextPreview>,
    pub(crate) history_entries: Vec<HistoryEntry>,
    pub(crate) global_config_index: Vec<GlobalConfigHit>,
    pub(crate) loadout_compare_left: usize,
    pub(crate) loadout_compare_right: usize,
    search_focus_pending: bool,
    last_visible_mod_ids: Vec<String>,
    /// How wide the details of a mod have to be.
    details_width: f32,
    pub(crate) tabs_width: f32,
    list_keys: shell::ListKeys,
    focus_in_view: shell::FocusInView,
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
    // Turn all mods off
    pub(crate) vanilla_unmounted: bool,
    pub(crate) confirm_vanilla_restore_open: bool,
    // Data & Conflicts Explorer
    pub(crate) data_explorer: DataExplorerState,
    // P1: Master-Detail Inspector + Visual Config + Conflicts + Load Order + Categories + Bulk
    pub(crate) selected_mod_id: Option<String>,
    /// When the game was last started from here, so that a second click does not start it again.
    last_start: Option<std::time::Instant>,
    /// The list scrolls to this mod the next time it is drawn.
    scroll_to_mod: Option<String>,
    pub(crate) inspector_tab: InspectorTab,
    pub(crate) compact_inspector_open: bool,
    pub(crate) selected_mod_config: Option<ModConfigDocument>,
    pub(crate) conflict_report: ConflictReport,
    /// For every mod in the library. [`ModsApp::shared_changes`] is what counts now.
    all_shared_changes: SharedChanges,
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
    /// Whether the preview has to come into view.
    pub(crate) scroll_to_preview: bool,
    pub(crate) last_loadout_undo: Option<(String, LoadoutUndoSnapshot)>,
    pub(crate) last_share_code: String,
    pub(crate) import_share_code_input: String,
    pub(crate) source_links: SourceLinksState,
    pub(crate) kept_copies: KeptCopiesState,
    /// Dialog for the keys, buttons and size of the in-game menu.
    pub(crate) game_menu: GameMenuDialog,
    /// Dialog for clearing old mod versions and backups.
    pub(crate) old_copies: OldCopiesState,
    /// What FableExt recorded about the last start of the game.
    pub(crate) last_session: Option<LastSession>,
    pub(crate) last_session_open: bool,
    // P1: Crash Bisector
    pub(crate) bisect_session: Option<BisectSessionState>,
    // P2: Game-Update Shield & Offline Tools Hub
    pub(crate) game_update_status: GameUpdateStatus,
    pub(crate) tools: ToolsModalState,
    // P0: Verified Updater & Auto-Update state
    pub(crate) updater: UpdaterModalState,
    pub(crate) update_backend: Option<Arc<dyn UpdateBackend>>,
    /// `None` until the player has answered the update question.
    pub(crate) auto_check_updates: Option<bool>,
    fableext: fableext_dialog::FableExtUi,
    game_support: game_support_dialog::GameSupportUi,
    game_fit: game_fit_dialog::GameFitUi,
    online: downloads::OnlineState,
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
    pub(crate) whats_new: crate::whats_new::WhatsNew,
    on_auto_update_changed: Option<AutoUpdateChangedCallback>,
    /// A message from the status bar, shown in full.
    full_message: Option<String>,
    /// What **Fix a problem** listed when it was opened.
    pub(crate) fix_items: Option<Vec<AttentionItem>>,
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
    ///
    /// `game_dir` is read before this returns. Without one, copies of the game are looked for in
    /// the background and offered. [`ModsApp::start`] opens the game without waiting for a drive.
    #[must_use]
    pub fn new(
        game_dir: Option<PathBuf>,
        initial_install_paths: Vec<PathBuf>,
        platform: Box<dyn AppPlatform>,
    ) -> Self {
        let game_search = GameSearch::offer_unless(game_dir.is_some());
        let mods_dir = derive_mods_dir(game_dir.as_deref());
        let install_status = inspect_game_root(game_dir.as_deref());

        let mut app = Self {
            game_dir,
            mods_dir,
            install_status,
            in_sample_mode: false,
            discovered_installs: Vec::new(),
            game_not_found: false,
            game_search,
            folder_opening: open_folder::FolderOpening::default(),
            setup_check: setup_check::SetupCheck::default(),
            file_check: file_check::FileCheck::default(),
            jobs: library_jobs::LibraryJobs::default(),
            report: None,
            id_table_status: "Checking...".to_owned(),
            pending_sources: VecDeque::from(initial_install_paths),
            active_install_plan: None,
            modpack: None,
            active_install_diffs: Vec::new(),
            install_options: None,
            pending_remove: None,
            pending_disable_guard: None,
            setup_report: None,
            last_refresh: Instant::now(),
            scanner: Scanner::default(),
            scan_problem: None,
            game_files: GameFiles::default(),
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
            view_density: ViewDensity::default(),
            sidebar_collapsed_override: None,
            command_palette_open: false,
            command_palette_query: String::new(),
            command_palette_focus_pending: false,
            command_palette_selected: 0,
            config_search_query: String::new(),
            config_dirty: false,
            unsaved_configs: BTreeMap::new(),
            setting_drafts: SettingDrafts::default(),
            shortcuts_overlay_open: false,
            active_diff_view: None,
            active_file_preview: None,
            history_entries: Vec::new(),
            global_config_index: Vec::new(),
            loadout_compare_left: 0,
            loadout_compare_right: 1,
            search_focus_pending: false,
            last_visible_mod_ids: Vec::new(),
            details_width: 0.0,
            tabs_width: 0.0,
            list_keys: shell::ListKeys::default(),
            focus_in_view: shell::FocusInView::default(),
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
            last_start: None,
            scroll_to_mod: None,
            inspector_tab: InspectorTab::Overview,
            compact_inspector_open: false,
            selected_mod_config: None,
            conflict_report: ConflictReport::default(),
            all_shared_changes: SharedChanges::default(),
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
            scroll_to_preview: false,
            last_loadout_undo: None,
            last_share_code: String::new(),
            import_share_code_input: String::new(),
            source_links: SourceLinksState::default(),
            kept_copies: KeptCopiesState::default(),
            game_menu: GameMenuDialog::default(),
            old_copies: OldCopiesState::default(),
            last_session: None,
            last_session_open: false,
            bisect_session: None,
            game_update_status: GameUpdateStatus::NoExecutable,
            tools: ToolsModalState::default(),
            updater: UpdaterModalState::default(),
            update_backend: None,
            auto_check_updates: None,
            fableext: fableext_dialog::FableExtUi::default(),
            game_support: game_support_dialog::GameSupportUi::default(),
            game_fit: game_fit_dialog::GameFitUi::default(),
            online: downloads::OnlineState::default(),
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
            whats_new: Default::default(),
            full_message: None,
            fix_items: None,
            on_auto_update_changed: None,
            platform,
        };
        app.refresh_all();
        app.active_page = app.start_page();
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

    /// Sets the active [`UiScale`] zoom preset (`90%` to `150%`).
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

    /// Switches periodic background scans on or off. Headless `egui_kittest` tests switch them
    /// off so `Harness::run()` settles immediately and every refresh is complete, on the calling
    /// thread, by the time it returns. A scan still under way is finished here the same way.
    pub fn set_auto_refresh(&mut self, enabled: bool) {
        self.auto_refresh_enabled = enabled;
        if enabled {
            return;
        }
        self.finish_folder_opening();
        self.finish_game_search();
        self.finish_setup_check();
        self.finish_library_jobs();
        if self.scanner.is_busy() {
            self.scanner.stop();
            self.refresh_all();
        }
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

    /// Applies the player's saved answer about update checks on startup. Without a call the
    /// player has not been asked: the app shows the question and makes no request.
    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.auto_check_updates = Some(enabled);
    }

    /// The player's answer about update checks on startup, or `None` when not asked yet.
    #[must_use]
    pub const fn auto_check_updates(&self) -> Option<bool> {
        self.auto_check_updates
    }

    /// Registers a callback notified whenever the user toggles automatic update checks.
    pub fn set_on_auto_update_changed<F>(&mut self, callback: F)
    where
        F: FnMut(bool) + 'static,
    {
        self.on_auto_update_changed = Some(Box::new(callback));
    }

    /// Stores the player's answer about update checks on startup.
    pub(crate) fn choose_auto_update_check(&mut self, enabled: bool) {
        self.auto_check_updates = Some(enabled);
        if let Some(cb) = self.on_auto_update_changed.as_mut() {
            cb(enabled);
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
                    "This version can't look for updates by itself."
                        .to_owned(),
                );
            }
            return;
        };
        let current = Version::running();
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
                "Close the game before updating this app.".to_owned(),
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
                        release.version.clone(),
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
        if self.auto_check_updates == Some(true)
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
                        Ok(UpdateCheckOutcome::UpdateAvailable { release, test_build }) => {
                            self.updater.available_release = Some(*release);
                            self.updater.available_test_build = test_build.map(|t| *t);
                            self.updater.up_to_date_checked = false;
                            self.updater.remote_error = None;
                        }
                        Ok(UpdateCheckOutcome::UpToDate { current }) => {
                            self.updater.available_release = None;
                            self.updater.available_test_build = None;
                            self.updater.up_to_date_checked = true;
                            self.updater.remote_error = None;
                            if !silent {
                                self.push_toast(
                                    false,
                                    format!("You have the latest version (v{current})."),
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
                            let ver = installed.version.clone();
                            self.updater.installed_update = Some(installed);
                            self.updater.available_release = None;
                            self.updater.available_test_build = None;
                            self.updater.remote_error = None;
                            self.push_toast(
                                false,
                                format!(
                                    "Version {ver} is installed. Restart the app to use it."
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
        // Only the latest message is kept.
        self.toasts.clear();
        self.toasts.push(ToastItem {
            id,
            is_error,
            message,
            can_undo,
            shown_at: Instant::now(),
        });
    }

    pub(crate) fn execute_undo(&mut self) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let Some(entry) = self.undo_stack.pop() else {
            return;
        };
        let changes_settings = matches!(entry, UndoEntry::Setup { .. });
        match entry.apply(&mods_dir, self.game_dir.as_deref()) {
            Ok(msg) => {
                self.push_toast(false, msg, None);
                self.loadouts = list_loadouts(&mods_dir);
                if changes_settings {
                    self.last_loadout_undo = None;
                    self.loadout_preview = None;
                    self.show_changed_setup();
                } else {
                    self.refresh_switches();
                }
            }
            Err(err) => {
                self.push_toast(true, format!("Could not undo: {err}"), None);
            }
        }
    }

    /// Reads switches, order and settings again after all of them were replaced.
    pub(crate) fn show_changed_setup(&mut self) {
        self.refresh_all_settings();
        self.discard_unsaved_configs();
        self.reload_selected_mod_config();
    }

    pub(crate) fn toggle_favorite(&mut self, mod_id: &str) {
        if self.mod_layout.favorites.contains(mod_id) {
            self.mod_layout.favorites.remove(mod_id);
        } else {
            self.mod_layout.favorites.insert(mod_id.to_owned());
        }
        self.save_mod_layout();
    }

    pub(crate) fn navigate_to_page(&mut self, page: ActivePage) {
        self.active_page = page;
        self.fix_items = None;
        if page != ActivePage::Doctor {
            self.drop_setup_check();
        }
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
                                self.request_read(LibraryRead::LoadTimes { announce: false });
                            }
                        }
                        ToolsTab::Downloads => self.refresh_downloads_shelf(),
                        ToolsTab::History => {
                            self.history_entries = history::load_history(dir);
                        }
                        ToolsTab::Security => {
                            self.refresh_security_audits(HashMode::Cached);
                        }
                        _ => {}
                    }
                }
            }
            ActivePage::Doctor => {
                self.request_setup_check();
            }
            ActivePage::Home
            | ActivePage::FixProblem
            | ActivePage::Mods
            | ActivePage::DataConflicts
            | ActivePage::Bisector
            | ActivePage::Updates
            | ActivePage::Preferences => {}
        }
    }

    /// The name of a mod, or its ID when it is not installed.
    /// The names of all mods, for lists that would otherwise search for each of them.
    pub(crate) fn mod_names(&self) -> ModNames {
        let mods = self.report.iter().flat_map(|r| &r.mods);
        ModNames(mods.map(|m| (m.mod_id.clone(), m.name.clone())).collect())
    }

    pub(crate) fn mod_name(&self, id: &str) -> String {
        let mods = self.report.as_ref().map_or(&[][..], |r| &r.mods[..]);
        mods.iter().find(|m| m.mod_id == id).map_or_else(|| id.to_owned(), |m| m.name.clone())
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
                let verb = if new_enabled { "on" } else { "off" };
                let name = self.mod_name(&mod_id);
                history::record_event(
                    mods_dir,
                    HistoryKind::ModToggle,
                    format!("Switched {name} {verb}"),
                );
                let undo = UndoEntry::ModSwitch {
                    mod_id: mod_id.clone(),
                    previous_enabled: !new_enabled,
                    label: format!("switching {name} {verb}"),
                };
                self.push_toast(
                    false,
                    format!("Switched {name} {verb}. Applies when you next play."),
                    Some(undo),
                );
                self.refresh_switches();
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
        let count = match fablex_install::set_mods_enabled(mods_dir, ids, enable_val) {
            Ok(count) => count,
            Err(err) => {
                self.push_toast(true, err.to_string(), None);
                return;
            }
        };
        let verb = if enable_val { "on" } else { "off" };
        let mods = wording::count(count, "mod", "mods");
        history::record_event(
            mods_dir,
            HistoryKind::BulkToggle,
            format!("Switched {mods} {verb} ({label})"),
        );
        self.push_toast(
            false,
            format!("Switched {mods} {verb}. Applies when you next play."),
            Some(UndoEntry::BulkSwitches {
                previous_off,
                label: label.to_owned(),
            }),
        );
        self.refresh_switches();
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
                "The load order is already right.".to_owned(),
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
        let read = self.library_reader();
        self.write_library("Turning all mods off…".to_owned(), move || {
            let result = vanilla_restore::clean_vanilla_restore(&game_dir, &mods_dir).map(|outcome| {
                let mut notes = Vec::new();
                if outcome.parked_proxy {
                    notes.push("FableExt switched off".to_owned());
                }
                if outcome.cleared_load_order {
                    notes.push("load order remembered".to_owned());
                }
                if outcome.cleared_bisect_state {
                    notes.push("crash finder stopped".to_owned());
                }
                if outcome.cleaned_staging_entries > 0 {
                    notes.push(format!(
                        "{} cleared",
                        wording::count(
                            outcome.cleaned_staging_entries,
                            "unfinished install",
                            "unfinished installs"
                        )
                    ));
                }
                for copy in &outcome.rescued_mod_copies {
                    notes.push(format!("kept an old mod copy at {}", copy.display()));
                }
                let detail = if notes.is_empty() {
                    "your setup is remembered".to_owned()
                } else {
                    notes.join(", ")
                };
                history::record_event(
                    &mods_dir,
                    HistoryKind::VanillaMount,
                    format!("Turned all mods off ({detail})"),
                );
                (format!("All mods are off ({detail})."), read())
            });
            Box::new(move |app| app.finish_library_change(result))
        });
    }

    /// Ends a change of the whole library with a message.
    fn finish_library_change(&mut self, result: Result<(String, scan::FolderRead), String>) {
        match result {
            Ok((message, read)) => {
                self.push_toast(false, message, None);
                self.show_changed_library(read);
            }
            Err(err) => self.push_toast(true, err, None),
        }
    }

    pub(crate) fn execute_remount_modded(&mut self) {
        let (Some(game_dir), Some(mods_dir)) = (self.game_dir.clone(), self.mods_dir.clone())
        else {
            return;
        };
        let read = self.library_reader();
        self.write_library("Turning mods back on…".to_owned(), move || {
            let result = vanilla_restore::remount_modded_setup(&game_dir, &mods_dir).map(|()| {
                let kind = HistoryKind::VanillaMount;
                history::record_event(&mods_dir, kind, "Turned mods back on");
                let message = "Mods are back on, with the same switches and load order.";
                (message.to_owned(), read())
            });
            Box::new(move |app| app.finish_library_change(result))
        });
    }

    /// Opens a game folder (real installation or sample practice library) and reads it on the
    /// calling thread. A folder the player chooses is read by a worker instead, see
    /// [`ModsApp::is_opening_folder`].
    pub fn open_game_dir(&mut self, dir: PathBuf, is_sample: bool) {
        self.switch_folder(&dir, is_sample);
        self.refresh_all();
        self.active_page = self.start_page();
        self.advance_install_queue();
    }

    /// Makes `dir` the open folder and forgets everything about the one before.
    fn switch_folder(&mut self, dir: &Path, is_sample: bool) {
        self.leave_unsaved_settings();
        self.drop_folder_opening();
        self.drop_game_search();
        self.drop_setup_check();
        self.jobs.forget_queued_reads();
        self.mods_dir = derive_mods_dir(Some(dir));
        self.game_dir = Some(dir.to_path_buf());
        self.in_sample_mode = is_sample;
        self.active_install_plan = None;
        self.modpack = None;
        self.install_options = None;
        self.active_install_diffs.clear();
        self.pending_remove = None;
        self.pending_disable_guard = None;
        self.toasts.clear();
        self.undo_stack.clear();
        self.loadout_preview = None;
        self.last_loadout_undo = None;
        self.source_links = SourceLinksState::default();
        self.kept_copies.rescan();
        self.tools.save_backups.check_again();
        self.game_menu = GameMenuDialog::default();
        self.old_copies = OldCopiesState::default();
        self.selected_mod_id = None;
        self.discard_unsaved_configs();
        self.bulk_select_mode = false;
        self.bulk_selected.clear();
        self.mod_filter = ModListFilter::All;
        self.sort_mode = ModSortMode::LoadOrder;
        self.format_filter = None;
        self.favorites_only = false;
        self.conflicts_only = false;
        self.search_query.clear();
        self.tools.benchmark_report = None;
        self.clear_library_details();
        if !is_sample {
            if let Some(cb) = self.on_game_dir_changed.as_mut() {
                cb(dir);
            }
        }
    }

    /// The library when there is one, otherwise Home with the setup steps.
    fn start_page(&self) -> ActivePage {
        if self.report.as_ref().is_some_and(|r| !r.mods.is_empty()) {
            ActivePage::Mods
        } else {
            ActivePage::Home
        }
    }

    /// Leaves the current game or sample library and returns to the welcome screen.
    fn close_game_dir(&mut self) {
        self.leave_unsaved_settings();
        self.drop_folder_opening();
        self.drop_setup_check();
        self.game_dir = None;
        self.mods_dir = None;
        self.in_sample_mode = false;
        self.active_page = ActivePage::Home;
        self.loadout_preview = None;
        self.last_loadout_undo = None;
        self.toasts.clear();
        self.undo_stack.clear();
        self.history_entries.clear();
        self.selected_mod_id = None;
        self.discard_unsaved_configs();
        self.refresh_all();
        self.request_game_search(SearchGoal::Offer);
    }

    /// Polls the attached [`IpcServer`] (if any) and queues forwarded files, folders and links.
    pub fn poll_ipc(&mut self) -> usize {
        let incoming = match self.ipc_server.as_ref() {
            Some(server) => server.poll(),
            None => return 0,
        };
        let count = incoming.paths.len() + incoming.links.len();
        for link in incoming.links {
            self.open_outside_link(Ok(link));
        }
        let incoming = incoming.paths;
        if self.is_starting() {
            // The library opens in a moment and takes these then.
            self.pending_sources.extend(incoming);
            return count;
        }
        if incoming.is_empty() || !self.may_add_mods() {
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

    pub(crate) fn ordered_mod_entries(&self) -> Vec<ModListEntry> {
        let Some(ref rep) = self.report else {
            return Vec::new();
        };
        scan::order_entries(rep, self.explicit_load_order.as_deref())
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
                    "Load order saved. It applies the next time you start the game."
                        .to_owned(),
                    Some(UndoEntry::LoadOrder {
                        previous_order: prev,
                        label: undo_label.to_owned(),
                    }),
                );
                self.refresh_switches();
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

    /// Queues a local archive or folder path for staged preview and user confirmation.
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
        if !mods_dir.is_dir()
            || self.is_opening_folder()
            || self.is_changing_library()
            || self.active_install_plan.is_some()
            || self.install_options.is_some()
            || self.modpack.is_some()
        {
            return;
        }
        let Some(next) = self.pending_sources.pop_front() else {
            return;
        };
        let name = next.file_name().unwrap_or(next.as_os_str()).to_string_lossy();
        if fablex_install::is_modpack(&next) {
            self.unpack_in_library(format!("Reading {name}…"), move |progress| {
                let limits = ArchiveLimits::default();
                let plan = prepare_modpack_with(&mods_dir, &next, &limits, progress);
                Box::new(move |app| {
                    match plan {
                        Ok(plan) if app.mods_dir.as_ref() == Some(&mods_dir) => {
                            app.modpack = Some(modpack_dialog::ModpackPrompt::new(plan));
                        }
                        Ok(_) => {}
                        Err(InstallError::Cancelled) => {}
                        Err(err) => app.push_toast(true, err.to_string(), None),
                    }
                    app.advance_install_queue();
                })
            });
            return;
        }
        let arrived = self.arrived_file(&next);
        self.unpack_in_library(format!("Reading {name}…"), move |progress| {
            let limits = ArchiveLimits::default();
            // Another file may have taken its place since it was downloaded.
            let origin = arrived
                .filter(|a| updater::sha256_file_hex(&next).is_ok_and(|hash| hash == a.sha256))
                .map(|a| a.origin);
            let ready = prepare_install_or_ask(&mods_dir, &next, &limits, progress)
                .map(|prepared| install_options_dialog::Ready::new(prepared, origin, progress));
            Box::new(move |app| {
                match ready {
                    Ok(ready) if app.mods_dir.as_ref() == Some(&mods_dir) => app.show_ready(ready),
                    Ok(_) => {}
                    Err(InstallError::Cancelled) => {}
                    Err(err) => app.push_toast(true, err.to_string(), None),
                }
                app.advance_install_queue();
            })
        });
    }

    pub(crate) fn is_game_running(&self) -> bool {
        self.report.as_ref().is_some_and(|r| r.game_running)
    }

    pub(crate) fn has_ready_mods_dir(&self) -> bool {
        self.game_files.mods_dir_ready
    }

    fn any_modal_open(&self) -> bool {
        self.is_waiting_for_jobs()
            || self.active_install_plan.is_some()
            || self.install_options.is_some()
            || self.modpack.is_some()
            || self.pending_remove.is_some()
            || self.pending_disable_guard.is_some()
            || self.launch_options_open
            || self.confirm_vanilla_restore_open
            || self.tools.confirm_clear_history
            || self.command_palette_open
            || self.active_diff_view.is_some()
            || self.active_file_preview.is_some()
            || self.shortcuts_overlay_open
            || self.whats_new.open
            || self.tools.save_backups.dialog_open()
            || self.game_menu.is_open()
            || self.old_copies.dialog_open()
            || self.last_session_open
            || self.fableext.open
            || self.game_support.open
            || self.game_fit.open
            || self.online.confirm_take.is_some()
            || self.source_links.dialog_open()
            || self.kept_copies.open
            || self.tools.save_backups.recovered_open
            || self.full_message.is_some()
    }

    pub(crate) fn trigger_launch(&mut self, mode: LaunchMode) {
        if self.tools.save_backups.is_restoring() {
            self.push_toast(
                true,
                "Your saves are being restored. Wait until that is finished, then play.".to_owned(),
                None,
            );
            return;
        }
        if self.fableext_is_busy() {
            self.push_toast(
                true,
                "FableExt is being set up. Wait until that is finished, then play.".to_owned(),
                None,
            );
            return;
        }
        let Some(game_dir) = self.game_dir.clone() else {
            self.push_toast(
                true,
                "Choose your game folder first.".to_owned(),
                None,
            );
            return;
        };
        // Fable takes a few seconds to appear, and until then nothing says that it is running.
        if self.last_start.is_some_and(|at| at.elapsed() < START_PAUSE) {
            self.push_toast(false, "The game is starting. This can take a moment.".to_owned(), None);
            return;
        }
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
                self.last_start = Some(std::time::Instant::now());
                let note = match mode {
                    LaunchMode::Modded => LAUNCHED_WITH_MODS.to_owned(),
                    LaunchMode::Vanilla => {
                        "Started the game without mods. They come back the next time you play with mods."
                            .to_owned()
                    }
                };
                if let Some(ref mods_dir) = self.mods_dir {
                    history::record_event(mods_dir, HistoryKind::Launch, note.clone());
                }
                self.push_toast(false, note, None);
                self.refresh_switches();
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
                    "The mod folders are ready.".to_owned()
                } else {
                    format!(
                        "The mod folders are ready ({} created).",
                        outcome.created_dirs.len()
                    )
                };
                if self.fableext_missing() {
                    msg.push_str(
                        " Install FableExt next, so the game can load mods.",
                    );
                }
                self.push_toast(false, msg, None);
                self.refresh_all();
                self.advance_install_queue();
            }
            Err(err) => {
                self.push_toast(true, format!("Could not create the mod folders: {err}"), None);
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
                format!(
                    "Switched on: {}.",
                    wording::names(&total_enabled.iter().map(|id| self.mod_name(id)).collect::<Vec<_>>())
                ),
                None,
            );
            self.refresh_switches();
        }
    }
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

pub(crate) fn inspect_game_root(game_dir: Option<&Path>) -> InstallStatus {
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
        ModTrustLevel::Native => ("Full access", p.coral, p.coral_soft),
        ModTrustLevel::GameMemoryAccess => ("Game memory", p.gold, p.gold_soft),
        ModTrustLevel::Sandboxed => ("Limited access", p.accent_highlight, p.accent_soft),
    };
    theme::badge_pill(ui, text, fg, bg);
}

/// Names the program files of a mod and says whether FableExt loads them.
pub(crate) fn render_program_files(ui: &mut Ui, p: &Palette, files: &ProgramFiles) {
    let names = |files: &[String]| {
        const SHOWN: usize = 4;
        let more = files.len().saturating_sub(SHOWN);
        let shown = files[..files.len() - more].join(", ");
        if more > 0 {
            format!("{shown} and {more} more")
        } else {
            shown
        }
    };
    if !files.loaded.is_empty() {
        let text = format!("Runs its own program code: {}", names(&files.loaded));
        ui.colored_label(p.gold, text);
    }
    if !files.others.is_empty() {
        let others = names(&files.others);
        let text = if files.loaded.is_empty() {
            format!("Has program files that FableExt does not normally load: {others}")
        } else {
            format!("Also has: {others}. FableExt does not load these itself, but the mod's own code can.")
        };
        ui.colored_label(p.gold, text);
    }
}

pub(crate) fn render_state_line(ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
    match &entry.state {
        ModLoadState::On => {
            ui.colored_label(p.accent_highlight, RichText::new("● On").size(12.0));
        }
        ModLoadState::OffByPlayer => {
            ui.label(
                RichText::new("○ Off, switched off by you")
                    .size(12.0)
                    .color(p.text_muted),
            );
        }
        ModLoadState::OffInManager => {
            ui.label(
                RichText::new("○ Off in another mod manager")
                    .size(12.0)
                    .color(p.text_muted),
            );
        }
        ModLoadState::OmittedFromLoadOrder => {
            ui.colored_label(
                p.gold,
                RichText::new("● Not loaded: missing from the load order").size(12.0),
            );
        }
        ModLoadState::NotLoaded { code, summary, detail } => {
            let said = wording::problem(code, summary, detail, &|id| {
                if id == entry.mod_id { entry.name.clone() } else { id.to_owned() }
            });
            let msg = format!("● Not loaded: {}", said.text);
            ui.colored_label(p.coral, RichText::new(msg).size(12.0))
                .on_hover_text(format!("{summary} ({code})"));
        }
    }
}

impl eframe::App for ModsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.render(ui);
    }
}
