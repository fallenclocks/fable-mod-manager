//! Keeping the window in step with the mod library, logs and game status on disk.
//!
//! The two-second timer reads everything on a worker thread (see [`crate::scan`]). A player edit
//! calls [`ModsApp::refresh_all`], which reads what the edit can have changed at once and leaves
//! the slow rest to the worker. Anything a worker read before the edit is dropped.

use fablex_install::{load_layout, read_load_order_ids, DependencyResolution};

use super::*;
use crate::bisector;
use crate::conflicts;
use crate::global_config;
use crate::hash_cache::HashMode;
use crate::shared_changes::SharedChanges;
use crate::scan::{
    self, FolderRead, GameRead, LibraryDetails, LibraryScan, LibraryState, ScanInputs,
    ScanOutcome, ScanResult,
};

/// Pause between the end of one automatic scan and the start of the next.
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

/// Longest wait for a cancelled scan to let go of its files before a mod folder is moved.
const SCAN_RELEASE_TIMEOUT: Duration = Duration::from_secs(3);

impl ModsApp {
    /// Brings the window up to date after an edit or a change of folder.
    ///
    /// The mod list, switches, load order, layout, loadouts, dependencies, conflicts, sizes,
    /// history, logs and FableExt status are current when this returns. Other file hashes, the
    /// ID-table check and save snapshots follow from a background scan. With automatic refresh
    /// switched off (see [`ModsApp::set_auto_refresh`]) there are no background scans and all of it
    /// is current when this returns.
    pub fn refresh_all(&mut self) {
        if !self.auto_refresh_enabled {
            self.scan_here(HashMode::Cached);
            return;
        }
        self.library_edited();
        let read = scan::read_folder(
            &self.scan_inputs(HashMode::Cached),
            &self.scanner.hashes(),
        );
        self.apply_folder(read);
        self.scanner.request(HashMode::Cached);
    }

    /// Like [`ModsApp::refresh_all`], but only for edits to switches, load order, layout or
    /// settings: the installed mods themselves must be unchanged. What was read about them stays,
    /// so this takes a few small files instead of the whole library. The background scan that
    /// follows checks everything again.
    pub(crate) fn refresh_switches(&mut self) {
        let library = self
            .mods_dir
            .clone()
            .filter(|dir| self.auto_refresh_enabled && self.report.is_some() && dir.is_dir());
        let (Some(mods_dir), Some(mut report)) = (library, self.report.clone()) else {
            self.refresh_all();
            return;
        };
        self.library_edited();
        self.refresh_game_status();

        report.game_running = fablex_install::is_game_running(&mods_dir);
        let off = load_mods_state(&mods_dir).0.off;
        for entry in &mut report.mods {
            let now_off = off.contains(&entry.mod_id);
            if entry.player_off != now_off {
                entry.player_off = now_off;
                entry.state = if now_off {
                    ModLoadState::OffByPlayer
                } else {
                    ModLoadState::On
                };
            }
        }
        self.explicit_load_order = read_load_order_ids(&mods_dir);
        self.mod_disabled_deps = scan::disabled_dependencies(&report, &self.dependency_graph);
        self.report = Some(report);
        let ordered = self.ordered_mod_entries();
        self.out_of_order_mods = scan::out_of_order_mods(&ordered, &self.dependency_graph);
        self.rebuild_conflicts(&ordered);
        self.global_config_index
            .sort_by_cached_key(|hit| ordered.iter().position(|m| m.mod_id == hit.mod_id));

        self.mod_layout = load_layout(&mods_dir);
        self.bisect_session = bisector::load_session(&mods_dir);
        self.vanilla_unmounted = vanilla_restore::is_unmounted(&mods_dir);
        self.history_entries = history::load_history(&mods_dir);
        self.refresh_last_session();
        self.scanner.request(HashMode::Cached);
    }

    /// Call after a file of `mod_id` was hidden or restored.
    pub(crate) fn refresh_mod_files(&mut self, mod_id: &str) {
        let entry = self
            .report
            .as_ref()
            .and_then(|rep| rep.mods.iter().find(|m| m.mod_id == mod_id));
        if let (Some(entry), Some(summary)) = (entry, self.conflict_report.per_mod.get_mut(mod_id))
        {
            summary.files = conflicts::collect_mod_files(&entry.path);
        }
        self.refresh_switches();
    }

    /// Call after saving the settings of `mod_id`.
    pub(crate) fn refresh_mod_settings(&mut self, mod_id: &str) {
        self.refresh_switches();
        let entry = self
            .report
            .as_ref()
            .and_then(|rep| rep.mods.iter().find(|m| m.mod_id == mod_id));
        if let (Some(mods_dir), Some(entry)) = (&self.mods_dir, entry) {
            let hits =
                global_config::build_global_config_index(mods_dir, std::slice::from_ref(entry));
            let index = &mut self.global_config_index;
            let at = index
                .iter()
                .position(|hit| hit.mod_id == mod_id)
                .unwrap_or(index.len());
            index.retain(|hit| hit.mod_id != mod_id);
            index.splice(at..at, hits);
        }
    }

    /// Call after applying or undoing a whole loadout, which can write the settings of every mod.
    pub(crate) fn refresh_all_settings(&mut self) {
        self.refresh_switches();
        if let Some(mods_dir) = &self.mods_dir {
            self.global_config_index =
                global_config::build_global_config_index(mods_dir, &self.ordered_mod_entries());
        }
    }

    /// Values and keys that more than one of the mods that load changes.
    pub(crate) fn shared_changes(&self) -> SharedChanges {
        let loading: Vec<String> = self
            .ordered_mod_entries()
            .into_iter()
            .filter(|m| m.state == ModLoadState::On)
            .map(|m| m.mod_id)
            .collect();
        self.all_shared_changes.between(&loading)
    }

    /// Works out winners again for the current switches and order from the files already listed.
    fn rebuild_conflicts(&mut self, ordered: &[ModListEntry]) {
        let mut known = std::mem::take(&mut self.conflict_report.per_mod);
        self.conflict_report = conflicts::analyze_file_lists(ordered.iter().map(|m| {
            let files = known.remove(&m.mod_id).map(|s| s.files).unwrap_or_default();
            (m.mod_id.clone(), !m.player_off, files)
        }));
    }

    /// Re-checks which game and FableExt files are in place.
    fn refresh_game_status(&mut self) {
        let game = scan::read_game(
            &self.scan_inputs(HashMode::Cached),
            &self.scanner.hashes(),
        );
        self.apply_game(game);
    }

    fn apply_game(&mut self, game: GameRead) {
        self.install_status = game.install_status;
        self.game_files = game.files;
        self.apply_fableext_status(game.fableext);
    }

    /// Shows a folder that was just read.
    pub(super) fn apply_folder(&mut self, read: FolderRead) {
        self.apply_game(read.game);
        match read.library {
            None => self.clear_library(),
            Some(Ok(state)) => self.apply_library_state(*state),
            Some(Err(err)) => self.report_scan_problem(format!("Could not read mods: {err}")),
        }
    }

    /// Call after saving the link of `mod_id`.
    pub(crate) fn refresh_mod_link(&mut self, mod_id: &str, url: Option<SourceUrl>) {
        let entry = self
            .report
            .as_mut()
            .and_then(|rep| rep.mods.iter_mut().find(|m| m.mod_id == mod_id));
        if let Some(marker) = entry.and_then(|entry| entry.install_marker.as_mut()) {
            marker.source_url = url;
        }
        self.refresh_switches();
    }

    /// The player's own **Refresh**: reads everything again on a worker thread and trusts no
    /// remembered file hash. Ignored while one is on its way, see [`ModsApp::is_rehashing`].
    pub(crate) fn refresh_and_rehash(&mut self) {
        if !self.auto_refresh_enabled {
            self.scan_here(HashMode::Rehash);
        } else if !self.is_rehashing() {
            self.library_edited();
            self.scanner.request_refresh();
        }
    }

    /// A complete scan on the calling thread.
    fn scan_here(&mut self, mode: HashMode) {
        self.library_edited();
        let result = self.scanner.scan_now(&self.scan_inputs(mode));
        self.apply_scan(result);
    }
    /// Call after writing anything a scan reads (or changing folder) without calling
    /// [`ModsApp::refresh_all`], so a scan that started earlier cannot bring the old state back.
    pub(crate) fn library_edited(&mut self) {
        self.scanner.invalidate();
    }

    /// Call before moving or deleting mod folders or FableExt's files: Windows refuses that while a
    /// scan has a file inside them open.
    pub(crate) fn release_library_files(&mut self) {
        self.scanner.invalidate();
        self.scanner.wait_until_idle(SCAN_RELEASE_TIMEOUT);
        self.wait_for_setup_check(SCAN_RELEASE_TIMEOUT);
        self.wait_for_library_reads(SCAN_RELEASE_TIMEOUT);
    }

    /// Writes categories, notes, pins and favorites to disk.
    pub(crate) fn save_mod_layout(&mut self) {
        if let Some(ref mods_dir) = self.mods_dir {
            let _ = save_layout(mods_dir, &self.mod_layout);
        }
        self.library_edited();
    }

    /// Whether a background scan is running or about to start.
    #[must_use]
    pub fn is_scanning(&self) -> bool {
        self.scanner.is_busy()
    }

    /// Whether the DLL hashes the player asked for are still being read.
    pub(crate) fn is_rehashing(&self) -> bool {
        self.scanner.is_rehashing()
    }

    /// Switched-off and missing dependencies of `mod_id`, from what is already in memory.
    pub(crate) fn dependency_status(&self, mod_id: &str) -> DependencyResolution {
        self.report
            .as_ref()
            .map(|rep| scan::resolve_dependencies(rep, &self.dependency_graph, mod_id))
            .unwrap_or_default()
    }

    /// Updates the Security tab. [`HashMode::Rehash`] reads every DLL again.
    pub(crate) fn refresh_security_audits(&mut self, mode: HashMode) {
        if self.auto_refresh_enabled {
            self.scanner.request(mode);
        } else {
            let ordered = self.ordered_mod_entries();
            self.tools.security_audits = power_tools::audit_installed_mods(&ordered);
        }
    }

    pub(super) fn scan_inputs(&self, hash_mode: HashMode) -> ScanInputs {
        ScanInputs {
            game_dir: self.game_dir.clone(),
            mods_dir: self.mods_dir.clone(),
            in_sample_mode: self.in_sample_mode,
            hash_mode,
        }
    }

    /// Start of a frame: shows the result of a background scan that has ended.
    pub(super) fn collect_background_scan(&mut self) {
        let Some(outcome) = self.scanner.poll(&self.scan_inputs(HashMode::Cached)) else {
            return;
        };
        self.last_refresh = Instant::now();
        match outcome {
            ScanOutcome::Current(result) => self.apply_scan(result),
            ScanOutcome::Stale => {}
            ScanOutcome::Failed(err) => {
                self.report_scan_problem(format!("Could not refresh the library: {err}"));
            }
        }
    }

    /// End of a frame: starts a scan that is due or was asked for, and schedules the next frame.
    pub(super) fn start_background_scan(&mut self, ctx: &egui::Context) {
        if !self.auto_refresh_enabled {
            return;
        }
        if self.files_are_in_use() {
            // Those jobs replace files on their own thread and refresh when they are done.
            return;
        }
        if !self.scanner.is_busy() && self.last_refresh.elapsed() >= REFRESH_INTERVAL {
            self.scanner.request(HashMode::Cached);
        }
        let wake = ctx.clone();
        let inputs = self.scan_inputs(HashMode::Cached);
        let started = self
            .scanner
            .start_queued(inputs, move || wake.request_repaint());
        if let Err(err) = started {
            self.last_refresh = Instant::now();
            self.report_scan_problem(format!("Could not refresh the library: {err}"));
        }
        if !self.scanner.is_busy() {
            ctx.request_repaint_after(
                REFRESH_INTERVAL.saturating_sub(self.last_refresh.elapsed()),
            );
        }
        if self.ipc_server.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// Shows `message` once, not again every two seconds while the problem lasts.
    fn report_scan_problem(&mut self, message: String) {
        if self.scan_problem.as_ref() != Some(&message) {
            self.push_toast(true, message.clone(), None);
            self.scan_problem = Some(message);
        }
    }

    fn apply_scan(&mut self, result: ScanResult) {
        self.apply_game(result.game);
        match result.library {
            LibraryScan::Missing => self.clear_library(),
            LibraryScan::Unreadable(err) => {
                self.report_scan_problem(format!("Could not read mods: {err}"));
            }
            LibraryScan::Read(library) => {
                let (state, details) = *library;
                self.apply_library_state(state);
                self.apply_library_details(details);
            }
        }
    }

    fn apply_library_state(&mut self, state: LibraryState) {
        self.scan_problem = None;
        self.report = Some(state.report);
        self.explicit_load_order = state.explicit_load_order;
        self.mod_layout = state.mod_layout;
        self.loadouts = state.loadouts;
        self.bisect_session = state.bisect_session;
        self.vanilla_unmounted = state.vanilla_unmounted;
        self.dependency_graph = state.dependency_graph;
        self.out_of_order_mods = state.out_of_order_mods;
        self.mod_disabled_deps = state.disabled_deps;
        self.history_entries = state.history_entries;
        self.global_config_index = state.global_config_index;
        self.storage_summary = state.storage_summary;
        self.conflict_report = state.conflict_report;
        self.mod_formats = state.mod_formats;
        self.log_entries = state.log_entries;
        self.last_session = state.last_session;

        // Do not list a removed mod's DLLs until the next audit arrives.
        if let Some(ref rep) = self.report {
            self.tools
                .security_audits
                .retain(|audit| rep.mods.iter().any(|m| m.mod_id == audit.mod_id));
        }

        // The selection, and unsaved settings with it, only changes when the selected mod is gone.
        self.sync_unsaved_settings();
        let ordered = self.ordered_mod_entries();
        let still_there = self
            .selected_mod_id
            .as_ref()
            .is_some_and(|cur| ordered.iter().any(|m| &m.mod_id == cur));
        if !still_there && (self.selected_mod_id.is_some() || !ordered.is_empty()) {
            self.selected_mod_id = ordered.first().map(|m| m.mod_id.clone());
            self.reload_selected_mod_config();
        }

        // The doctor used to create this file as a side effect; scans write nothing.
        if let Some(ref mods_dir) = self.mods_dir {
            if !self.in_sample_mode && self.game_dir.is_some() {
                let _ = fablex_scene::ensure_default_fablex_toml(mods_dir);
            }
        }
    }

    fn apply_library_details(&mut self, details: LibraryDetails) {
        self.tools.save_snapshots = details.save_snapshots;
        self.tools.security_audits = details.security_audits;
        self.id_table_status = details.id_table_status;
        self.all_shared_changes = details.shared_changes;
        self.game_update_status = details.game_hash.status;
        if let (Some(baseline), Some(mods_dir)) = (details.game_hash.new_baseline, &self.mods_dir) {
            if update_shield::save_baseline(mods_dir, &baseline).is_err() {
                self.game_update_status = GameUpdateStatus::NoExecutable;
            }
        }
    }

    /// Forgets what only a background scan can fill in, so a newly opened folder does not show the
    /// previous one's values until its first scan ends.
    pub(super) fn clear_library_details(&mut self) {
        self.tools.save_snapshots.clear();
        self.tools.security_audits.clear();
        self.all_shared_changes = SharedChanges::default();
        self.log_entries.clear();
        self.game_update_status = GameUpdateStatus::NoExecutable;
        self.id_table_status = "Checking...".to_owned();
    }

    /// Shows that no library folder is selected, or that it does not exist.
    fn clear_library(&mut self) {
        self.scan_problem = None;
        self.clear_library_details();
        self.report = None;
        self.loadouts.clear();
        self.conflict_report = ConflictReport::default();
        self.mod_disabled_deps.clear();
        self.mod_formats.clear();
        self.dependency_graph = DependencyGraph::default();
        self.out_of_order_mods.clear();
        self.storage_summary = StorageSummary::default();
        self.explicit_load_order = None;
        self.bisect_session = None;
        self.last_session = None;
        self.vanilla_unmounted = false;
        if self.mods_dir.is_none() {
            self.mod_layout = ModLayout::default();
        }
        self.id_table_status = match self.install_status {
            _ if self.mods_dir.is_none() => "Not selected",
            InstallStatus::Vanilla => "Vanilla (not set up)",
            _ => "FableExtMods missing",
        }
        .to_owned();
    }

    pub(crate) fn refresh_logs(&mut self) {
        if let Some(ref mods_dir) = self.mods_dir {
            self.log_entries = log_viewer::read_recent_entries(mods_dir, 500);
        } else {
            self.log_entries.clear();
        }
    }
}
