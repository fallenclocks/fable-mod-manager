//! Keeping the window in step with the mod library, logs and game status on disk.
//!
//! The two-second timer reads everything on a worker thread (see [`crate::scan`]). A player edit
//! calls [`ModsApp::refresh_all`], which reads what the edit can have changed at once and leaves
//! the slow rest to the worker. Anything a worker read before the edit is dropped.

use fablex_install::DependencyResolution;

use super::*;
use crate::hash_cache::HashMode;
use crate::scan::{
    self, LibraryDetails, LibraryScan, LibraryState, ScanInputs, ScanOutcome, ScanResult,
};

/// Pause between the end of one automatic scan and the start of the next.
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

/// Longest wait for a cancelled scan to let go of its files before a mod folder is moved.
const SCAN_RELEASE_TIMEOUT: Duration = Duration::from_secs(3);

impl ModsApp {
    /// Brings the window up to date after an edit or a change of folder.
    ///
    /// The mod list, switches, load order, layout, loadouts, dependencies, conflicts, sizes,
    /// history and FableExt status are current when this returns. Other file hashes, the ID-table check, save snapshots and
    /// logs follow from a background scan. With automatic refresh switched off (see
    /// [`ModsApp::set_auto_refresh`]) there are no background scans and all of it is current when
    /// this returns.
    pub fn refresh_all(&mut self) {
        self.refresh(HashMode::Cached);
    }

    /// The player's own **Refresh**: like [`ModsApp::refresh_all`], but no remembered file hash is
    /// trusted.
    pub(crate) fn refresh_and_rehash(&mut self) {
        self.refresh(HashMode::Rehash);
    }

    fn refresh(&mut self, mode: HashMode) {
        self.library_edited();
        if !self.auto_refresh_enabled {
            let result = self.scanner.scan_now(&self.scan_inputs(mode));
            self.apply_scan(result);
            return;
        }
        self.install_status = inspect_game_root(self.game_dir.as_deref());
        let fableext = self.scanner.read_fableext_status(&self.scan_inputs(HashMode::Cached));
        self.apply_fableext_status(fableext);
        match self.mods_dir.as_deref().filter(|dir| dir.is_dir()) {
            None => self.clear_library(),
            Some(dir) => match scan::read_library_state(dir) {
                Ok(state) => self.apply_library_state(state),
                Err(err) => self.report_scan_problem(format!("Could not read mods: {err}")),
            },
        }
        self.scanner.request(mode);
    }

    /// Call after writing anything a scan reads (or changing folder) without calling
    /// [`ModsApp::refresh_all`], so a scan that started earlier cannot bring the old state back.
    pub(crate) fn library_edited(&mut self) {
        self.scanner.invalidate();
    }

    /// Call before moving or deleting mod folders or FableExt's files: Windows refuses that while a scan has a file
    /// inside them open.
    pub(crate) fn release_library_files(&mut self) {
        self.scanner.invalidate();
        self.scanner.wait_until_idle(SCAN_RELEASE_TIMEOUT);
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

    fn scan_inputs(&self, hash_mode: HashMode) -> ScanInputs {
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
        if self.fableext_is_writing() || self.tools.save_backups.is_restoring() {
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
        self.install_status = inspect_game_root(self.game_dir.as_deref());
        self.apply_fableext_status(result.fableext);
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

        // Do not list a removed mod's DLLs until the next audit arrives.
        if let Some(ref rep) = self.report {
            self.tools
                .security_audits
                .retain(|audit| rep.mods.iter().any(|m| m.mod_id == audit.mod_id));
        }

        // The selection, and unsaved settings with it, only changes when the selected mod is gone.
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
        self.log_entries = details.log_entries;
        self.id_table_status = details.id_table_status;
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
