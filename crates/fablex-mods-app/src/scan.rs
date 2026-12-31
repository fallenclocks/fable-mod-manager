//! Reading the mod library from disk, away from the window.
//!
//! [`scan_library`] turns [`ScanInputs`] into a [`ScanResult`] without touching the app or writing
//! any file, so it can run on any thread. [`Scanner`] runs it on a worker thread, one scan at a
//! time, and hands back only results that are still current.
//!
//! What is read comes in two parts:
//!
//! * [`LibraryState`] is what a player edit can change (switches, order, conflicts, sizes, ...).
//!   After installing, removing or opening something it is read again on the UI thread.
//! * [`LibraryDetails`] is slow (hashing the game and every DLL, the doctor, the log file, save
//!   snapshots) and is only read by the worker, unless automatic refresh is switched off.
//!
//! Switches and order are the edits players repeat quickly, so those do not even read the library
//! again: see `ModsApp::refresh_switches`.
//!
//! To add a scanned value: put the field in one of the two structs, fill it in
//! [`read_library_state`] or [`read_library_details`], and move it into the app in
//! `ModsApp::apply_library_state` or `ModsApp::apply_library_details`.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use fablex_cli::commands::doctor::{inspect_install, DoctorOptions, Status};
use fablex_cli::ModManager;
use fablex_install::{
    compute_dependency_graph, list_loadouts, list_mods, load_layout, read_load_order_ids,
    DependencyGraph, DependencyResolution, Loadout, ModLayout, ModListEntry, ModListReport,
};
use fablex_scene::{BisectSessionState, ModTrustLevel};

use crate::app::inspect_game_root;
use crate::bisector;
use crate::bootstrap::{self, InstallStatus};
use crate::conflicts::{self, ConflictReport, ConflictScanMod};
use crate::global_config::{self, GlobalConfigHit};
use crate::fableext_setup::{self, CancelFlag, FableExtStatus};
use crate::game_support::installed_support;
use crate::hash_cache::{HashCache, HashMode, HashSession};
use crate::history::{self, HistoryEntry};
use crate::last_session::{self, LastSession};
use crate::launcher;
use crate::log_viewer::{self, LogEntry};
use crate::mod_formats::{self, ModFormatTag};
use crate::mod_insights::{self, StorageSummary};
use crate::power_tools::{self, ModSecurityAudit, SaveSnapshotInfo};
use crate::shared_changes::SharedChanges;
use crate::update_shield::{self, GameHashCheck};
use crate::vanilla_restore;

/// Everything a scan needs to know; it never looks at the app itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScanInputs {
    pub(crate) game_dir: Option<PathBuf>,
    pub(crate) mods_dir: Option<PathBuf>,
    pub(crate) in_sample_mode: bool,
    pub(crate) hash_mode: HashMode,
}

/// The part of the library that player edits change. See the module docs.
#[derive(Debug)]
pub(crate) struct LibraryState {
    pub(crate) report: ModListReport,
    pub(crate) explicit_load_order: Option<Vec<String>>,
    pub(crate) mod_layout: ModLayout,
    pub(crate) loadouts: Vec<Loadout>,
    pub(crate) bisect_session: Option<BisectSessionState>,
    pub(crate) vanilla_unmounted: bool,
    pub(crate) dependency_graph: DependencyGraph,
    pub(crate) out_of_order_mods: BTreeMap<String, Vec<String>>,
    pub(crate) disabled_deps: BTreeMap<String, Vec<String>>,
    pub(crate) history_entries: Vec<HistoryEntry>,
    pub(crate) log_entries: Vec<LogEntry>,
    pub(crate) last_session: Option<LastSession>,
    pub(crate) global_config_index: Vec<GlobalConfigHit>,
    pub(crate) storage_summary: StorageSummary,
    pub(crate) conflict_report: ConflictReport,
    pub(crate) mod_formats: BTreeMap<String, Vec<ModFormatTag>>,
}

/// The slow part of a scan. See the module docs.
#[derive(Debug)]
pub(crate) struct LibraryDetails {
    pub(crate) save_snapshots: Vec<SaveSnapshotInfo>,
    pub(crate) security_audits: Vec<ModSecurityAudit>,
    pub(crate) game_hash: GameHashCheck,
    pub(crate) id_table_status: String,
    /// Values and keys that more than one mod changes, for all mods in the library.
    pub(crate) shared_changes: SharedChanges,
}

/// What is on disk in the game folder. Read with every scan, so that drawing a frame or showing a
/// scan's result waits for no drive.
#[derive(Debug, Default)]
pub(crate) struct GameFiles {
    /// The mods folder exists.
    pub(crate) mods_dir_ready: bool,
    /// `Fable.exe` is in the game folder.
    pub(crate) has_exe: bool,
    /// The loader is parked because the game was last started without mods.
    pub(crate) bypassed: bool,
    /// There is a game here that FableExt can be installed for.
    pub(crate) can_install: bool,
}

/// Which game and FableExt files are in place.
#[derive(Debug)]
pub(crate) struct GameRead {
    pub(crate) install_status: InstallStatus,
    pub(crate) files: GameFiles,
    pub(crate) fableext: FableExtStatus,
}

/// Everything about a folder except the slow [`LibraryDetails`].
#[derive(Debug)]
pub(crate) struct FolderRead {
    pub(crate) game: GameRead,
    /// `None` when there is no mods folder.
    pub(crate) library: Option<Result<Box<LibraryState>, String>>,
}

/// What a complete scan found.
#[derive(Debug)]
pub(crate) struct ScanResult {
    pub(crate) game: GameRead,
    pub(crate) library: LibraryScan,
}

/// What a scan found in the library folder.
#[derive(Debug)]
pub(crate) enum LibraryScan {
    /// No library folder is selected, or it does not exist.
    Missing,
    /// The mod list could not be read.
    Unreadable(String),
    /// The library was read.
    Read(Box<(LibraryState, LibraryDetails)>),
}

/// Reads the whole library. Returns `None` when `cancel` was raised before it was done.
pub(crate) fn scan_library(
    inputs: &ScanInputs,
    hashes: &HashCache,
    cancel: &CancelFlag,
) -> Option<ScanResult> {
    let mut session = hashes.session(inputs.hash_mode, cancel);
    let game = read_game_with(inputs, &mut session);
    let library = match inputs.mods_dir.as_deref().filter(|dir| dir.is_dir()) {
        None => LibraryScan::Missing,
        Some(mods_dir) => match read_library_state(mods_dir) {
            Err(err) => LibraryScan::Unreadable(err),
            Ok(_) if cancel.is_cancelled() => return None,
            Ok(state) => {
                let ordered = order_entries(&state.report, state.explicit_load_order.as_deref());
                let details = read_library_details(inputs, mods_dir, &ordered, &mut session);
                LibraryScan::Read(Box::new((state, details)))
            }
        },
    };
    if cancel.is_cancelled() {
        return None;
    }
    if !matches!(library, LibraryScan::Unreadable(_)) {
        session.finish();
    }
    Some(ScanResult { game, library })
}

/// Reads a folder on the calling thread. At most FableExt's core DLL is hashed, and only when it
/// changed.
pub(crate) fn read_folder(inputs: &ScanInputs, hashes: &HashCache) -> FolderRead {
    let library = inputs.mods_dir.as_deref().filter(|dir| dir.is_dir());
    FolderRead {
        game: read_game(inputs, hashes),
        library: library.map(|dir| read_library_state(dir).map(Box::new)),
    }
}

/// The part of [`read_folder`] that does not depend on the mods.
pub(crate) fn read_game(inputs: &ScanInputs, hashes: &HashCache) -> GameRead {
    let cancel = CancelFlag::default();
    read_game_with(inputs, &mut hashes.session(inputs.hash_mode, &cancel))
}

fn read_game_with(inputs: &ScanInputs, hashes: &mut HashSession<'_>) -> GameRead {
    let game_dir = inputs.game_dir.as_deref();
    let root = game_dir
        .filter(|_| !inputs.in_sample_mode)
        .and_then(fableext_setup::game_root);
    GameRead {
        install_status: inspect_game_root(game_dir),
        files: GameFiles {
            mods_dir_ready: inputs.mods_dir.as_deref().is_some_and(Path::is_dir),
            has_exe: game_dir.is_some_and(bootstrap::has_game_executable),
            bypassed: game_dir.is_some_and(launcher::is_vanilla_bypassed),
            can_install: root.is_some(),
        },
        fableext: root.map_or_else(FableExtStatus::default, |root| {
            fableext_setup::read_status_with(&root, &mut |path| hashes.sha256_hex(path))
        }),
    }
}

/// Reads everything an edit can change. No file is hashed.
///
/// Nearly all of the time goes into opening many small files, so independent parts run side by
/// side.
pub(crate) fn read_library_state(mods_dir: &Path) -> Result<LibraryState, String> {
    let (report, dependency_graph) = std::thread::scope(|scope| {
        let graph = scope.spawn(|| compute_dependency_graph(mods_dir));
        (list_mods(mods_dir), join(graph))
    });
    let report = report.map_err(|err| err.to_string())?;
    let explicit_load_order = read_load_order_ids(mods_dir);
    let ordered = order_entries(&report, explicit_load_order.as_deref());

    let folders: Vec<(String, PathBuf)> = ordered
        .iter()
        .map(|m| (m.mod_id.clone(), m.path.clone()))
        .collect();
    let conflict_mods: Vec<ConflictScanMod> = ordered
        .iter()
        .map(|m| ConflictScanMod {
            mod_id: m.mod_id.clone(),
            path: m.path.clone(),
            enabled: !m.player_off,
        })
        .collect();
    let (global_config_index, storage_summary, conflict_report, mod_formats) =
        std::thread::scope(|scope| {
            let config =
                scope.spawn(|| global_config::build_global_config_index(mods_dir, &ordered));
            let storage =
                scope.spawn(|| mod_insights::compute_storage_summary(mods_dir, &folders));
            let conflicts = scope.spawn(|| conflicts::analyze_conflicts(&conflict_mods));
            let formats = detect_formats(&ordered);
            (join(config), join(storage), join(conflicts), formats)
        });

    let history_entries = history::load_history(mods_dir);
    Ok(LibraryState {
        last_session: last_session::read(mods_dir, &report.mods, &history_entries),
        out_of_order_mods: out_of_order_mods(&ordered, &dependency_graph),
        disabled_deps: disabled_dependencies(&report, &dependency_graph),
        global_config_index,
        storage_summary,
        conflict_report,
        mod_formats,
        mod_layout: load_layout(mods_dir),
        loadouts: list_loadouts(mods_dir),
        bisect_session: bisector::load_session(mods_dir),
        vanilla_unmounted: vanilla_restore::is_unmounted(mods_dir),
        history_entries,
        log_entries: log_viewer::read_recent_entries(mods_dir, 500),
        dependency_graph,
        explicit_load_order,
        report,
    })
}

/// Result of a scoped helper thread; its panic continues here.
fn join<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn detect_formats(ordered: &[ModListEntry]) -> BTreeMap<String, Vec<ModFormatTag>> {
    ordered
        .iter()
        .map(|m| {
            let native = m.trust_level == ModTrustLevel::Native;
            let tags = mod_formats::detect_mod_formats(&m.path, native);
            (m.mod_id.clone(), tags)
        })
        .collect()
}

/// Mods that load before something they need. One that is switched off does not load at all.
pub(crate) fn out_of_order_mods(
    ordered: &[ModListEntry],
    graph: &DependencyGraph,
) -> BTreeMap<String, Vec<String>> {
    let ids: Vec<String> =
        ordered.iter().filter(|m| !m.player_off).map(|m| m.mod_id.clone()).collect();
    graph.out_of_order_mods(&ids)
}

fn read_library_details(
    inputs: &ScanInputs,
    mods_dir: &Path,
    ordered: &[ModListEntry],
    hashes: &mut HashSession<'_>,
) -> LibraryDetails {
    let game_hash = match inputs.game_dir.as_deref().filter(|_| !inputs.in_sample_mode) {
        Some(game_dir) => update_shield::inspect_game_exe(game_dir, mods_dir, &mut |path| {
            hashes.sha256_hex(path)
        })
        .unwrap_or_default()
        .accept_if_supported(game_dir, |sha| {
            installed_support(mods_dir, Some(sha)).is_some_and(|i| i.knows_game)
        }),
        None => GameHashCheck::default(),
    };
    LibraryDetails {
        save_snapshots: power_tools::list_save_snapshots(mods_dir),
        security_audits: power_tools::audit_installed_mods_with(ordered, &mut |path| {
            hashes.sha256_hex(path)
        }),
        game_hash,
        id_table_status: id_table_status(inputs),
        shared_changes: SharedChanges::read(mods_dir),
    }
}

/// Mods in the player's saved order, followed by the ones that order does not name. Without a saved
/// order, the order FableExt picks itself.
pub(crate) fn order_entries(report: &ModListReport, order: Option<&[String]>) -> Vec<ModListEntry> {
    let Some(order) = order else {
        return report.mods.clone();
    };
    let mut by_id: BTreeMap<&str, &ModListEntry> =
        report.mods.iter().map(|m| (m.mod_id.as_str(), m)).collect();
    let mut ordered = Vec::with_capacity(report.mods.len());
    for id in order {
        if let Some(entry) = by_id.remove(id.as_str()) {
            ordered.push(entry.clone());
        }
    }
    ordered.extend(by_id.into_values().cloned());
    ordered
}

/// Which dependencies of `mod_id`, direct or not, are switched off or not installed.
///
/// Gives the same answer as [`fablex_install::inspect_mod_dependencies`], which reads every
/// manifest in the library again on each call.
pub(crate) fn resolve_dependencies(
    report: &ModListReport,
    graph: &DependencyGraph,
    mod_id: &str,
) -> DependencyResolution {
    let off: BTreeSet<&str> = report
        .mods
        .iter()
        .filter(|m| m.player_off)
        .map(|m| m.mod_id.as_str())
        .collect();
    walk_dependencies(&off, graph, mod_id)
}

fn walk_dependencies(
    off: &BTreeSet<&str>,
    graph: &DependencyGraph,
    mod_id: &str,
) -> DependencyResolution {
    let mut visited = BTreeSet::new();
    let mut disabled = BTreeSet::new();
    let mut missing = BTreeSet::new();
    let mut stack = vec![mod_id];
    while let Some(current) = stack.pop() {
        if !visited.insert(current) {
            continue;
        }
        for dep in graph.requires.get(current).into_iter().flatten() {
            if dep == mod_id {
                continue;
            }
            // Only installed mods have an entry of their own in the graph.
            if !graph.requires.contains_key(dep) {
                missing.insert(dep.clone());
                continue;
            }
            if off.contains(dep.as_str()) {
                disabled.insert(dep.clone());
            }
            stack.push(dep);
        }
    }
    DependencyResolution {
        disabled_deps: disabled.into_iter().collect(),
        missing_deps: missing.into_iter().collect(),
    }
}

/// Switched-off dependencies of every enabled mod that has any.
pub(crate) fn disabled_dependencies(
    report: &ModListReport,
    graph: &DependencyGraph,
) -> BTreeMap<String, Vec<String>> {
    let (off, on): (Vec<_>, Vec<_>) = report.mods.iter().partition(|m| m.player_off);
    let off: BTreeSet<&str> = off.iter().map(|m| m.mod_id.as_str()).collect();
    on.iter()
        .map(|m| (m.mod_id.clone(), walk_dependencies(&off, graph, &m.mod_id).disabled_deps))
        .filter(|(_, disabled)| !disabled.is_empty())
        .collect()
}

fn id_table_status(inputs: &ScanInputs) -> String {
    if inputs.in_sample_mode {
        return "Sample mode".to_owned();
    }
    let Some(game_dir) = inputs.game_dir.clone() else {
        return "Not selected".to_owned();
    };
    let doc = inspect_install(&DoctorOptions {
        game_dir: Some(game_dir),
        mods_dir: inputs.mods_dir.clone(),
        exe: None,
        mod_manager: Some(ModManager::Auto),
        no_hash: true,
        reset_asset_strikes: false,
    });
    let Some(check) = doc.checks.iter().find(|c| c.id == "id_table") else {
        return "Unknown".to_owned();
    };
    let tag = match check.status {
        Status::Ok => "OK",
        Status::Warn => "Warning",
        Status::Fail => "Mismatch",
        Status::Info => "Info",
    };
    format!("{tag}: {}", check.title)
}

/// The function a worker thread runs. Tests replace it to hold, count or fail scans.
pub(crate) type ScanFn =
    Arc<dyn Fn(&ScanInputs, &HashCache, &CancelFlag) -> Option<ScanResult> + Send + Sync>;

/// What became of the scan that just ended.
#[derive(Debug)]
pub(crate) enum ScanOutcome {
    /// Nothing changed since the scan started, so its result can be shown.
    Current(ScanResult),
    /// The player edited something or changed folder meanwhile; the result was dropped.
    Stale,
    /// The worker panicked.
    Failed(String),
}

struct ActiveScan {
    generation: u64,
    inputs: ScanInputs,
    cancel: CancelFlag,
    done: mpsc::Receiver<Result<Option<ScanResult>, String>>,
}

/// Runs [`scan_library`] on a worker thread, never more than one at a time.
pub(crate) struct Scanner {
    /// Bumped whenever the app holds something newer than a scan already under way could.
    generation: u64,
    active: Option<ActiveScan>,
    /// A scan asked for but not started. Several requests become this one scan.
    queued: Option<HashMode>,
    /// Hash every file again once the scan that comes first has been shown.
    then_rehash: bool,
    hashes: Arc<HashCache>,
    scan: ScanFn,
}

impl std::fmt::Debug for Scanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scanner")
            .field("generation", &self.generation)
            .field("active", &self.active.is_some())
            .field("queued", &self.queued)
            .finish_non_exhaustive()
    }
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            generation: 0,
            active: None,
            queued: None,
            then_rehash: false,
            hashes: Arc::default(),
            scan: Arc::new(scan_library),
        }
    }
}

impl Scanner {
    /// Call after every player edit and folder change: whatever a running scan has read may be
    /// older than what the window shows now. The scan is told to stop and its result is dropped.
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(active) = &self.active {
            active.cancel.cancel();
        }
    }

    /// Asks for a scan. While one is running or already asked for, this adds at most one more.
    pub(crate) fn request(&mut self, mode: HashMode) {
        if self.queued != Some(HashMode::Rehash) {
            self.queued = Some(mode);
        }
    }

    /// Asks for a scan that shows what is there soon, and for one that reads every file after it.
    pub(crate) fn request_refresh(&mut self) {
        self.request(HashMode::Cached);
        self.then_rehash = true;
    }

    /// Changes with every edit: equal numbers mean that nothing was edited in between.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether a worker may have files of the library open.
    pub(crate) fn is_running(&self) -> bool {
        self.active.is_some()
    }

    /// Whether a scan is running or waiting to start.
    pub(crate) fn is_busy(&self) -> bool {
        self.active.is_some() || self.queued.is_some()
    }

    /// Whether the player asked for fresh hashes that have not arrived yet.
    pub(crate) fn is_rehashing(&self) -> bool {
        self.then_rehash
            || self.queued == Some(HashMode::Rehash)
            || self
                .active
                .as_ref()
                .is_some_and(|a| a.inputs.hash_mode == HashMode::Rehash)
    }

    /// Forgets requested and running scans (automatic refresh was switched off).
    pub(crate) fn stop(&mut self) {
        self.invalidate();
        self.active = None;
        self.queued = None;
        self.then_rehash = false;
    }

    /// Scans on the calling thread, sharing the remembered hashes.
    pub(crate) fn scan_now(&self, inputs: &ScanInputs) -> ScanResult {
        scan_library(inputs, &self.hashes, &CancelFlag::default()).unwrap_or_else(|| ScanResult {
            game: read_game(inputs, &self.hashes),
            library: LibraryScan::Missing,
        })
    }

    /// The remembered file hashes, for reading a folder outside a scan.
    pub(crate) fn hashes(&self) -> Arc<HashCache> {
        Arc::clone(&self.hashes)
    }

    /// Starts the requested scan if none is running. `wake` is called when it ends, however it
    /// ends. The thread is never joined: a scan writes nothing, so closing the app may cut it off.
    pub(crate) fn start_queued(
        &mut self,
        inputs: ScanInputs,
        wake: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        if self.active.is_some() {
            return Ok(());
        }
        let Some(hash_mode) = self.queued.take() else {
            return Ok(());
        };
        let inputs = ScanInputs { hash_mode, ..inputs };
        let cancel = CancelFlag::default();
        let (tx, done) = mpsc::channel();
        let job = {
            let (scan, hashes) = (Arc::clone(&self.scan), Arc::clone(&self.hashes));
            let (inputs, cancel) = (inputs.clone(), cancel.clone());
            move || {
                let result = catch_unwind(AssertUnwindSafe(|| scan(&inputs, &hashes, &cancel)))
                    .map_err(|panic| panic_text(panic.as_ref()));
                let _ = tx.send(result);
                wake();
            }
        };
        std::thread::Builder::new()
            .name("library-scan".to_owned())
            .spawn(job)
            .map_err(|err| err.to_string())?;
        self.active = Some(ActiveScan {
            generation: self.generation,
            inputs,
            cancel,
            done,
        });
        Ok(())
    }

    /// Waits until no worker thread has library files open, at most `timeout`. Call
    /// [`Scanner::invalidate`] first so the running scan gives up; its result is thrown away.
    pub(crate) fn wait_until_idle(&mut self, timeout: Duration) {
        if let Some(active) = self.active.take() {
            if matches!(
                active.done.recv_timeout(timeout),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                // Still running: keep it, so that no second scan starts beside it.
                self.active = Some(active);
            } else {
                self.request(active.inputs.hash_mode);
            }
        }
    }

    /// Collects the running scan if it has ended. `now` describes the library currently shown.
    pub(crate) fn poll(&mut self, now: &ScanInputs) -> Option<ScanOutcome> {
        let active = self.active.as_ref()?;
        let result = match active.done.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("the scan thread stopped".to_owned()),
            Ok(result) => result,
        };
        let active = self.active.take()?;
        let same_library = active.inputs.game_dir == now.game_dir
            && active.inputs.mods_dir == now.mods_dir
            && active.inputs.in_sample_mode == now.in_sample_mode;
        let current = active.generation == self.generation && same_library;
        if !current && active.inputs.hash_mode == HashMode::Rehash {
            // The player asked for fresh hashes and has not got them yet.
            self.request(HashMode::Rehash);
        }
        if current && std::mem::take(&mut self.then_rehash) {
            self.request(HashMode::Rehash);
        }
        Some(match result {
            Err(message) => ScanOutcome::Failed(message),
            Ok(Some(result)) if current => ScanOutcome::Current(result),
            Ok(_) => ScanOutcome::Stale,
        })
    }

    /// Replaces the function worker threads run.
    #[cfg(test)]
    pub(crate) fn set_scan_fn(&mut self, scan: ScanFn) {
        self.scan = scan;
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        self.invalidate();
    }
}

pub(crate) fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unexpected error".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_install::{inspect_mod_dependencies, set_mod_enabled};
    use std::fs;
    use std::time::SystemTime;
    use tempfile::TempDir;

    fn add_mod(mods_dir: &Path, id: &str, deps: &[&str]) -> PathBuf {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        let deps: Vec<String> = deps.iter().map(|d| format!("\"{d}\": \"*\"")).collect();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0", "dependencies": {{{}}}}}"#,
                deps.join(", ")
            ),
        )
        .unwrap();
        dir
    }

    #[test]
    fn dependency_shortcut_agrees_with_reading_the_manifests() {
        let tmp = TempDir::new().unwrap();
        let mods_dir = tmp.path();
        add_mod(mods_dir, "base", &[]);
        add_mod(mods_dir, "middle", &["base", "not_installed"]);
        add_mod(mods_dir, "top", &["middle"]);
        add_mod(mods_dir, "loop_a", &["loop_b"]);
        add_mod(mods_dir, "loop_b", &["loop_a", "base"]);
        set_mod_enabled(mods_dir, "base", false).unwrap();
        set_mod_enabled(mods_dir, "loop_a", false).unwrap();

        let state = read_library_state(mods_dir).unwrap();
        assert_eq!(state.report.mods.len(), 5);
        for entry in &state.report.mods {
            let slow = inspect_mod_dependencies(mods_dir, &entry.mod_id);
            assert_eq!(
                resolve_dependencies(&state.report, &state.dependency_graph, &entry.mod_id),
                slow,
                "{}",
                entry.mod_id
            );
            let listed = state.disabled_deps.get(&entry.mod_id);
            if entry.player_off || slow.disabled_deps.is_empty() {
                assert_eq!(listed, None);
            } else {
                assert_eq!(listed, Some(&slow.disabled_deps));
            }
        }
    }

    fn write_dated(path: &Path, body: &[u8], modified: SystemTime) {
        fs::write(path, body).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(modified).unwrap();
    }

    #[test]
    fn scans_share_hashes_until_asked_to_read_again() {
        let tmp = TempDir::new().unwrap();
        let game_dir = tmp.path().join("Fable");
        let mods_dir = game_dir.join("FableExtMods");
        let plugins = add_mod(&mods_dir, "native", &[]).join("plugins");
        fs::create_dir_all(&plugins).unwrap();
        let date = SystemTime::now() - Duration::from_secs(3600);
        let dll = plugins.join("native.dll");
        write_dated(&dll, b"good", date);
        write_dated(&game_dir.join("Fable.exe"), b"game", date);

        let hashes = HashCache::default();
        let scan = |hash_mode| {
            let inputs = ScanInputs {
                game_dir: Some(game_dir.clone()),
                mods_dir: Some(mods_dir.clone()),
                in_sample_mode: false,
                hash_mode,
            };
            match scan_library(&inputs, &hashes, &CancelFlag::default()) {
                Some(ScanResult {
                    library: LibraryScan::Read(library),
                    ..
                }) => library.1,
                other => panic!("unexpected {other:?}"),
            }
        };
        let dll_hash =
            |d: &LibraryDetails| d.security_audits[0].native_binaries[0].sha256.clone();

        let first = scan(HashMode::Cached);
        assert_eq!(hashes.len(), 2);
        assert!(first.game_hash.new_baseline.is_some());
        assert!(
            !update_shield::hash_record_path(&mods_dir).exists(),
            "a scan must not write"
        );

        write_dated(&dll, b"evil", date);
        assert_eq!(dll_hash(&scan(HashMode::Cached)), dll_hash(&first));
        assert_ne!(dll_hash(&scan(HashMode::Rehash)), dll_hash(&first));

        fs::remove_file(&dll).unwrap();
        scan(HashMode::Cached);
        assert_eq!(hashes.len(), 1, "the deleted DLL must be forgotten");
    }

    #[test]
    fn cancelled_scan_returns_nothing() {
        let tmp = TempDir::new().unwrap();
        add_mod(tmp.path(), "a", &[]);
        let inputs = ScanInputs {
            game_dir: None,
            mods_dir: Some(tmp.path().to_path_buf()),
            in_sample_mode: false,
            hash_mode: HashMode::Cached,
        };
        let cancel = CancelFlag::default();
        cancel.cancel();
        assert!(scan_library(&inputs, &HashCache::default(), &cancel).is_none());
    }
}
