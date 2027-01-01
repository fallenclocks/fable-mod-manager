//! Built-in FableExt mod installer, archive safety checks, player on/off switch list,
//! and running-game lock (`#286`).
//!
//! Both `fablex-cli` (`fablex install`, `fablex mods`, `fablex doctor`) and the Windows
//! desktop app (`FableExt Mods.exe`, `#287`) call into this crate so install logic,
//! archive safety, and switch-state persistence live in one place.

#![deny(missing_docs)]

pub mod archive;
mod boot_check;
pub mod error;
mod install_options;
mod kept_copies;
pub mod load_order;
pub mod loadouts;
pub mod marker;
pub mod modpack;
pub mod old_copies;
mod other_archives;
mod program_files;
pub mod recycle;
pub mod save_backups;
pub mod save_recovery;
pub mod source_link;
pub mod state;
mod origin;
mod transaction;
mod unpack_progress;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use fablex_addrlib::{signature_path_for, IdTable, ID_TABLE_FILE};
use fablex_scene::plugin_crashes::PluginCrashes;
use fablex_scene::{
    discover_mods_dir_with_options, CheckReport, Diagnostic, LoadOrderFile,
    LoadOrderSolver, ManifestParseOptions, ModCandidate, ModManifest, ModTrustLevel,
    Severity, SolveOptions,
};
use fablex_sdk::validate_mod_id;
use serde::{Deserialize, Serialize};

pub use unpack_progress::UnpackProgress;
pub use archive::{
    extract_zip_prefix, list_zip_files, peek_manifest_json, unpack_zip, write_zip_entries,
    ArchiveLimits, DEFAULT_MAX_COMPRESSION_RATIO, DEFAULT_MAX_ENTRIES, DEFAULT_MAX_UNPACKED_BYTES,
    DEFAULT_RATIO_MIN_BYTES,
};
pub use boot_check::{check_next_start, LeftOut, NextStart};
pub use error::{InstallError, UnrestoredMod};
pub use install_options::{
    prepare_install_or_ask, ChosenGroup, ChosenOptions, GroupKind, InstallOption, OptionGroup,
    OptionKind, OptionStep, OptionsPlan, Prepared,
};
pub use kept_copies::{forget_copy, interrupted_copies, put_back_kept_copy, InterruptedCopy};
pub use load_order::{
    clear_load_order, compute_dependency_graph, enable_with_dependencies, inspect_mod_dependencies,
    load_layout, load_order_path, parse_utc, read_load_order_ids, save_layout, save_load_order,
    utc_rfc3339_now, CategorySeparator, DependencyGraph, DependencyResolution, LoadOrderPin,
    LoadOrderRule, ModLayout, LAYOUT_FILE, LAYOUT_SCHEMA_VERSION,
};
pub use loadouts::{
    apply_full_loadout, apply_loadout, decode_loadout_code, decode_share_code, delete_loadout, diff_loadouts,
    encode_loadout_code, export_config_backup_zip, export_portable_modpack_zip,
    export_setup_backup, SetupBackup,
    find_matching_loadout, import_loadout_code, list_loadouts, loadouts_dir, preview_loadout,
    restore_full_snapshot, restore_mods_state, save_loadout, write_loadout_file, DecodedShareCode,
    ImportedLoadout, Loadout,
    LoadoutDiff, LoadoutPreview, LoadoutUndoSnapshot, LOADOUTS_REL_DIR, LOADOUT_SCHEMA_VERSION,
    SHARE_CODE_PREFIX,
};
pub use origin::{is_github_name, is_nexus_game, ModOrigin};
pub use program_files::{find_program_files, is_program_file, ProgramFiles};
pub use marker::{
    read_install_marker, write_install_marker, InstallMarker, INSTALL_MARKER_FILE,
    INSTALL_MARKER_SCHEMA_VERSION,
};
pub use modpack::{
    commit_modpack, is_modpack, prepare_modpack, prepare_modpack_with, AddedModpack, ModpackPlan, PackMod, PackModState,
    MODPACK_ENDING, MODPACK_FILE, SETUP_BACKUP_ENDING,
};
pub use recycle::move_to_recycle_bin;
pub use source_link::{
    links_to_share, set_source_url, DroppedLink, SourceUrl, SourceUrlError, MAX_SOURCE_URL_BYTES,
};
pub use transaction::{clean_incoming, IncomingCleanup, KEPT_MODS_DIR};
pub use state::{
    core_dll_path, is_game_running, load_mods_state, mods_state_path, save_mods_state, ModsState,
    CORE_DLL_REL, MODS_STATE_FILE, MODS_STATE_SCHEMA_VERSION,
};

use transaction::{FileOps, NotRecycled, RealOps};

/// Canonical workspace crate name for `fablex-install`.
pub const CRATE_NAME: &str = "fablex-install";

/// Subdirectory under `FableExtMods/` where archives are staged before atomic rename.
///
/// Starts with `_` so `fablex-scene` mod discovery ignores it automatically.
pub const INCOMING_DIR: &str = "_incoming";

/// RAII handle for a `FableExtMods/_incoming/<random>/` staging directory.
///
/// Automatically deletes the staging folder on drop so cancellations, errors, or panics
/// never leave partial files behind.
#[derive(Debug)]
struct StagingDirGuard {
    path: PathBuf,
}

impl StagingDirGuard {
    fn create(mods_dir: &Path) -> Result<Self, InstallError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let incoming_root = mods_dir.join(INCOMING_DIR);
        fs::create_dir_all(&incoming_root).map_err(|e| InstallError::io(&incoming_root, e))?;

        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = incoming_root.join(format!("stage-{pid}-{nanos:x}-{seq}"));
        fs::create_dir_all(&path).map_err(|e| InstallError::io(&path, e))?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Preview metadata for one mod staged for installation.
#[derive(Debug, Clone)]
pub struct PlannedModInstall {
    /// Parsed and validated mod manifest.
    pub manifest: ModManifest,
    /// Staged mod root directory inside `FableExtMods/_incoming/<random>/`.
    pub staged_dir: PathBuf,
    /// Final target directory (`FableExtMods/<mod_id>`).
    pub target_dir: PathBuf,
    /// Original archive or source folder name.
    pub archive_name: String,
    /// Lowercase SHA-256 of the source archive, or `"folder"`.
    pub sha256: String,
    /// Trust classification from `#281`.
    pub trust_level: ModTrustLevel,
    /// `true` if FableExt loads a DLL of this mod (`tiers.plugins`).
    pub has_native_files: bool,
    /// Every `.dll`, `.exe` and `.asi` in the mod, loaded or not.
    pub program_files: ProgramFiles,
    /// If `target_dir` already exists on disk, its existing version (when readable).
    pub existing_version: Option<String>,
    /// `true` if `target_dir` already exists on disk.
    pub already_installed: bool,
    /// `true` if `target_dir` exists AND carries `.fablex-install.json`.
    pub existing_has_marker: bool,
    /// Link to write into the install record. Starts as the replaced version's link, so an update
    /// keeps it unless the caller changes this field before [`commit_install`].
    pub source_url: Option<SourceUrl>,
    /// The published file this comes from, for the install record. Set by the caller, never read
    /// from the archive or from the replaced version.
    pub origin: Option<ModOrigin>,
}

/// Preview metadata for a standalone ID table staged for installation.
#[derive(Debug, Clone)]
pub struct PlannedIdTableInstall {
    /// Staged path to the validated `fablex-ids.json`.
    pub staged_file: PathBuf,
    /// Staged signature that came with it, if any.
    pub staged_signature: Option<PathBuf>,
    /// Target path (`FableExtMods/_bin/fablex-ids.json`).
    pub target_file: PathBuf,
    /// Original archive or file name.
    pub archive_name: String,
    /// Lowercase SHA-256 of the source archive/file.
    pub sha256: String,
    /// Game name from the ID table.
    pub game: String,
    /// Table version number.
    pub table_version: u32,
    /// Number of IDs defined in the table.
    pub id_count: usize,
    /// Number of known builds in the table.
    pub build_count: usize,
}

/// What a staged [`InstallPlan`] will install on [`commit_install`].
#[derive(Debug)]
pub enum PlannedPayload {
    /// One or more mods staged into `FableExtMods/_incoming/<random>/`.
    Mods {
        /// Mods to be installed/updated.
        mods: Vec<PlannedModInstall>,
        /// Scene check of the staged mod(s) alongside the installed ones. Has only the problems
        /// that this install brings, or that concern one of its mods.
        check_report: CheckReport,
        /// Problems the library has with or without this install.
        existing_problems: Vec<Diagnostic>,
    },
    /// A validated standalone address-library ID table (`FableExtMods/_bin/fablex-ids.json`).
    IdTable(PlannedIdTableInstall),
}

/// A validated, staged installation awaiting user confirmation and [`commit_install`].
///
/// Dropping an [`InstallPlan`] without calling [`commit_install`] deletes the temporary
/// `_incoming/<random>/` staging directory and leaves `FableExtMods/` completely untouched.
#[derive(Debug)]
pub struct InstallPlan {
    mods_dir: PathBuf,
    source_path: PathBuf,
    _staging: StagingDirGuard,
    /// Staged payload and preview check results.
    pub payload: PlannedPayload,
    /// What the player picked in the installer of the archive, for the install record.
    options: Option<ChosenOptions>,
}

impl InstallPlan {
    /// A plan for mods that are staged already, without problems of its own.
    fn of_mods(
        mods_dir: &Path,
        source: &Path,
        staging: StagingDirGuard,
        mods: Vec<PlannedModInstall>,
    ) -> Self {
        Self {
            mods_dir: mods_dir.to_path_buf(),
            source_path: source.to_path_buf(),
            _staging: staging,
            payload: PlannedPayload::Mods {
                mods,
                check_report: CheckReport::from_parts(Vec::new(), Vec::new(), false),
                existing_problems: Vec::new(),
            },
            options: None,
        }
    }

    /// Path to `FableExtMods/`.
    #[must_use]
    pub fn mods_dir(&self) -> &Path {
        &self.mods_dir
    }

    /// Original archive or folder path passed to [`prepare_install`].
    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }
}

/// Options controlling [`commit_install`].
#[derive(Debug, Clone, Copy, Default)]
pub struct CommitOptions {
    /// When `true`, allow replacing an existing mod folder that lacks `.fablex-install.json`.
    pub force: bool,
    /// Test-only seam: inject a failure after staging/checks and before renaming into place.
    pub fail_before_rename_for_test: bool,
}

/// Summary of one mod installed or updated by [`commit_install`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledModRecord {
    /// Installed `mod_id`.
    pub mod_id: String,
    /// Display name.
    pub name: String,
    /// Newly installed version.
    pub version: String,
    /// Previous version if this was an update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_version: Option<String>,
    /// Final directory path (`FableExtMods/<mod_id>`).
    pub target_dir: PathBuf,
    /// Trust label (`#281`).
    pub trust_level: ModTrustLevel,
    /// Where the replaced version was kept because it could not go to the Recycle Bin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_copy: Option<PathBuf>,
    /// Message for the player when the replaced version did not go to the Recycle Bin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Summary returned after [`commit_install`] succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallOutcome {
    /// One or more mods were installed or updated.
    Mods(Vec<InstalledModRecord>),
    /// Standalone ID table installed at `FableExtMods/_bin/fablex-ids.json`.
    IdTable {
        /// Installed table file path.
        target_file: PathBuf,
        /// Table version number.
        table_version: u32,
        /// Number of IDs.
        id_count: usize,
        /// Number of known builds.
        build_count: usize,
    },
}

impl InstallOutcome {
    /// Problems the player should know about even though the install succeeded.
    #[must_use]
    pub fn warnings(&self) -> Vec<&str> {
        match self {
            Self::Mods(records) => records
                .iter()
                .filter_map(|r| r.warning.as_deref())
                .collect(),
            Self::IdTable { .. } => Vec::new(),
        }
    }
}

fn split_not_recycled(old_copy: Option<NotRecycled>) -> (Option<PathBuf>, Option<String>) {
    old_copy.map_or((None, None), |c| (c.kept_copy, Some(c.warning)))
}

/// [`prepare_install_with`] for callers that neither show progress nor cancel.
pub fn prepare_install(
    mods_dir: &Path,
    source: &Path,
    limits: &ArchiveLimits,
) -> Result<InstallPlan, InstallError> {
    prepare_install_with(mods_dir, source, limits, &UnpackProgress::default())
}

/// Unpacks/copies `source` (`.zip`, `.7z`, `.rar`, directory, or `fablex-ids.json`) into
/// `FableExtMods/_incoming/<random>/`, runs safety validation, parses manifests, and simulates
/// the scene check alongside existing mods without modifying `FableExtMods/`.
///
/// Refuses an archive that asks the player to pick options. [`prepare_install_or_ask`] does not.
pub fn prepare_install_with(
    mods_dir: &Path,
    source: &Path,
    limits: &ArchiveLimits,
    progress: &UnpackProgress,
) -> Result<InstallPlan, InstallError> {
    match prepare_install_or_ask(mods_dir, source, limits, progress)? {
        Prepared::Plan(plan) => Ok(*plan),
        Prepared::Options(_) => Err(InstallError::FomodWithChoices(source.to_path_buf())),
    }
}

/// Makes the plan for what was found in the unpacked files.
fn plan_payload(
    mods_dir: &Path,
    source: &Path,
    staging: StagingDirGuard,
    staged_source: archive::StagedSource,
    found: archive::DiscoveredPayload,
) -> Result<InstallPlan, InstallError> {
    match found {
        archive::DiscoveredPayload::IdTable(id_file) => {
            let raw = fs::read_to_string(&id_file).map_err(|e| InstallError::io(&id_file, e))?;
            // Read like FableExt does, so a table with parts for a later one still installs.
            let (table, _) = IdTable::from_json_tolerant(&raw).map_err(|e| InstallError::InvalidIdTable {
                path: id_file.clone(),
                reason: e.to_string(),
            })?;
            let target_file = mods_dir.join("_bin").join(ID_TABLE_FILE);
            Ok(InstallPlan {
                mods_dir: mods_dir.to_path_buf(),
                source_path: source.to_path_buf(),
                _staging: staging,
                payload: PlannedPayload::IdTable(PlannedIdTableInstall {
                    staged_signature: Some(signature_path_for(&id_file)).filter(|s| s.is_file()),
                    staged_file: id_file,
                    target_file,
                    archive_name: staged_source.archive_name,
                    sha256: staged_source.sha256,
                    game: table.game,
                    table_version: table.table_version,
                    id_count: table.ids.len(),
                    build_count: table.builds.len(),
                }),
                options: None,
            })
        }
        archive::DiscoveredPayload::Mods(mod_dirs) => {
            let ready_root = staging.path().join("ready");
            fs::create_dir_all(&ready_root).map_err(|e| InstallError::io(&ready_root, e))?;

            let mut planned = Vec::with_capacity(mod_dirs.len());
            let mut seen_ids = BTreeSet::new();

            for src_mod_dir in mod_dirs {
                let item = stage_mod(mods_dir, &src_mod_dir, &ready_root, &staged_source)?;
                if !seen_ids.insert(item.manifest.mod_id.clone()) {
                    return Err(InstallError::DuplicateModId(item.manifest.mod_id));
                }
                planned.push(item);
            }

            let (check_report, existing_problems) = preview_scene_check(mods_dir, &planned);

            Ok(InstallPlan {
                mods_dir: mods_dir.to_path_buf(),
                source_path: source.to_path_buf(),
                _staging: staging,
                payload: PlannedPayload::Mods {
                    mods: planned,
                    check_report,
                    existing_problems,
                },
                options: None,
            })
        }
    }
}

/// Reads the mod in `src_mod_dir` and moves it to `ready_root`, next to what it would replace.
fn stage_mod(
    mods_dir: &Path,
    src_mod_dir: &Path,
    ready_root: &Path,
    staged: &archive::StagedSource,
) -> Result<PlannedModInstall, InstallError> {
    let mf_path = src_mod_dir.join("manifest.json");
    let manifest = ModManifest::from_file_with_options(
        &mf_path,
        None,
        &ManifestParseOptions::runtime(),
    )
    .map_err(|diag| InstallError::InvalidManifest {
        path: mf_path.clone(),
        reason: format!("{}: {} ({})", diag.code, diag.what, diag.why),
    })?;

    // If the mod lived directly at `extract/`, strip ignored metadata dirs (`fomod/`,
    // `__MACOSX/`) before staging so they never land inside `FableExtMods/<mod_id>/`.
    if src_mod_dir == staged.extract_dir {
        archive::strip_ignored_metadata_dirs(src_mod_dir);
    }

    let ready_dir = ready_root.join(&manifest.mod_id);
    if ready_dir.exists() {
        return Err(InstallError::DuplicateModId(manifest.mod_id));
    }
    fs::rename(src_mod_dir, &ready_dir)
        .map_err(|e| InstallError::io(&ready_dir, e))?;

    let has_native_files = manifest.has_native_plugins();
    let trust_level = manifest.trust_level();
    let program_files = find_program_files(&ready_dir, Some(&manifest));

    let target_dir = mods_dir.join(&manifest.mod_id);
    let already_installed = target_dir.exists();
    let existing_marker = read_install_marker(&target_dir);
    let existing_has_marker = existing_marker.is_some();
    let existing_version = if already_installed {
        ModManifest::from_file_with_options(
            &target_dir.join("manifest.json"),
            Some(&manifest.mod_id),
            &ManifestParseOptions::runtime(),
        )
        .ok()
        .map(|m| m.version)
    } else {
        None
    };

    Ok(PlannedModInstall {
        manifest,
        staged_dir: ready_dir,
        target_dir,
        archive_name: staged.archive_name.clone(),
        sha256: staged.sha256.clone(),
        trust_level,
        has_native_files,
        program_files,
        existing_version,
        already_installed,
        existing_has_marker,
        source_url: existing_marker.and_then(|m| m.source_url),
        origin: None,
    })
}

/// Runs `fablex-scene`'s full check over currently installed mods combined with the staged
/// mod(s) so conflicts, missing dependencies, and version mismatches are shown before commit.
/// Problems that are there without the staged mod(s) too are returned apart.
fn preview_scene_check(
    mods_dir: &Path,
    planned: &[PlannedModInstall],
) -> (CheckReport, Vec<Diagnostic>) {
    let off = load_mods_state(mods_dir).0.off;
    let (_, before) = solve_with(mods_dir, &[], &off);
    let (load_order, after) = solve_with(mods_dir, planned, &off);
    let (existing, new) = after.into_iter().partition(|d| {
        let concerns_staged = planned.iter().any(|m| d.mods.contains(&m.manifest.mod_id));
        !concerns_staged
            && before.iter().any(|b| {
                (&b.code, b.severity, &b.what, &b.mods) == (&d.code, d.severity, &d.what, &d.mods)
            })
    });
    (CheckReport::from_parts(load_order, new, false), existing)
}

/// Load order and diagnostics of the library once `planned` is in it and `off` is switched off.
fn solve_with(
    mods_dir: &Path,
    planned: &[PlannedModInstall],
    off: &BTreeSet<String>,
) -> (Vec<String>, Vec<Diagnostic>) {
    let parse_opts = ManifestParseOptions::runtime();
    let mut discovered = discover_mods_dir_with_options(mods_dir, &parse_opts).unwrap_or_default();

    let replacing_ids: BTreeSet<&str> =
        planned.iter().map(|m| m.manifest.mod_id.as_str()).collect();
    discovered
        .candidates
        .retain(|c| !replacing_ids.contains(c.manifest.mod_id.as_str()));

    for item in planned {
        discovered.candidates.push(ModCandidate {
            manifest: item.manifest.clone(),
            manifest_path: Some(item.staged_dir.join("manifest.json")),
            mod_dir: Some(item.staged_dir.clone()),
        });
    }
    discovered
        .candidates
        .sort_by(|a, b| a.manifest.mod_id.cmp(&b.manifest.mod_id));

    discovered.default_load_order_path = None;
    // Preview without an existing manager load-order file so the newly staged mod is always
    // checked even if a stale `fablex_load_order.json` does not list it yet.
    let solved = LoadOrderSolver::solve(
        &discovered.candidates,
        discovered.diagnostics,
        &SolveOptions {
            load_order: None,
            excluded_mods: off.clone(),
            ..SolveOptions::default()
        },
    );
    (solved.load_order_ids, solved.diagnostics)
}

/// Commits a previously staged [`InstallPlan`] into `FableExtMods/`.
///
/// Refuses if the game is running or if any existing target mod
/// lacks `.fablex-install.json` and `options.force` is `false`. `_config/<mod_id>.toml` is kept.
///
/// All mods are installed or none: when one cannot be placed, the ones already placed are undone.
/// If that also fails, [`InstallError::RollbackIncomplete`] names where each old copy is.
///
/// Replaced mod folders then go to the Recycle Bin. When that fails the install still succeeds,
/// the old copy stays under [`KEPT_MODS_DIR`], and [`InstallOutcome::warnings`] says where.
pub fn commit_install(
    plan: InstallPlan,
    options: CommitOptions,
) -> Result<InstallOutcome, InstallError> {
    commit_install_with(plan, options, &RealOps)
}

/// [`commit_install`] on top of replaceable filesystem actions.
fn commit_install_with(
    plan: InstallPlan,
    options: CommitOptions,
    ops: &dyn FileOps,
) -> Result<InstallOutcome, InstallError> {
    if is_game_running(&plan.mods_dir) {
        return Err(InstallError::GameRunning);
    }

    match &plan.payload {
        PlannedPayload::IdTable(id_plan) => {
            if options.fail_before_rename_for_test {
                return Err(InstallError::InjectedBeforeRename);
            }
            let bytes = fs::read(&id_plan.staged_file)
                .map_err(|e| InstallError::io(&id_plan.staged_file, e))?;
            let signature = id_plan
                .staged_signature
                .as_ref()
                .map(|path| fs::read(path).map_err(|e| InstallError::io(path, e)))
                .transpose()?;
            // FableExt warns about a signature that belongs to another table, so the old one goes
            // first. A table without one is fine.
            let target_signature = signature_path_for(&id_plan.target_file);
            match fs::remove_file(&target_signature) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(InstallError::io(&target_signature, e));
                }
                _ => {}
            }
            state::atomic_write(&id_plan.target_file, &bytes)?;
            if let Some(signature) = signature {
                state::atomic_write(&target_signature, &signature)?;
            }
            Ok(InstallOutcome::IdTable {
                target_file: id_plan.target_file.clone(),
                table_version: id_plan.table_version,
                id_count: id_plan.id_count,
                build_count: id_plan.build_count,
            })
        }
        PlannedPayload::Mods { mods, .. } => {
            // Check marker provenance on EVERY target before modifying any folder.
            for item in mods {
                if transaction::occupied(&item.target_dir)
                    && read_install_marker(&item.target_dir).is_none()
                    && !options.force
                {
                    return Err(InstallError::UnmanagedMod {
                        mod_id: item.manifest.mod_id.clone(),
                        path: item.target_dir.clone(),
                    });
                }
            }

            if options.fail_before_rename_for_test {
                return Err(InstallError::InjectedBeforeRename);
            }

            // Everything that can fail inside staging happens before any installed mod is touched.
            for item in mods {
                let mut marker =
                    InstallMarker::new(&item.manifest.mod_id, &item.archive_name, &item.sha256);
                marker.source_url.clone_from(&item.source_url);
                marker.origin.clone_from(&item.origin);
                marker.options.clone_from(&plan.options);
                write_install_marker(&item.staged_dir, &marker)?;
            }

            let old_copies = transaction::swap_all(&plan.mods_dir, mods, ops)?;
            let outcomes = mods
                .iter()
                .zip(old_copies)
                .map(|(item, old_copy)| {
                    let (kept_copy, warning) = split_not_recycled(old_copy);
                    InstalledModRecord {
                        mod_id: item.manifest.mod_id.clone(),
                        name: item.manifest.name.clone(),
                        version: item.manifest.version.clone(),
                        replaced_version: item.existing_version.clone(),
                        target_dir: item.target_dir.clone(),
                        trust_level: item.trust_level,
                        kept_copy,
                        warning,
                    }
                })
                .collect();

            Ok(InstallOutcome::Mods(outcomes))
        }
    }
}

/// Effective load status of an installed mod as reported by [`list_mods`], `fablex mods`,
/// `fablex doctor`, and `FableExt Mods.exe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModLoadState {
    /// Mod is enabled and passes scene validation.
    On,
    /// Mod is switched off by the player in `FableExtMods/_config/disabled_mods.toml`.
    OffByPlayer,
    /// Mod is disabled (`"enabled": false`) in `fablex_load_order.json`.
    OffInManager,
    /// An existing `fablex_load_order.json` does not list this installed mod (so it will not load).
    OmittedFromLoadOrder,
    /// Mod failed scene validation and will not load.
    NotLoaded {
        /// Diagnostic FX code (e.g. `FX-E102`).
        code: String,
        /// Short summary from the solver/checker.
        summary: String,
        /// Detailed explanation.
        detail: String,
    },
}

impl ModLoadState {
    /// Human-readable short status label for CLI tables and UI rows.
    #[must_use]
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::On => "on",
            Self::OffByPlayer => "off (player)",
            Self::OffInManager => "off (manager)",
            Self::OmittedFromLoadOrder => "off (omitted)",
            Self::NotLoaded { .. } => "not loaded",
        }
    }
}

/// Condensed diagnostic attached to a [`ModListEntry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModDiagnosticSummary {
    /// Diagnostic FX code (e.g. `FX-E102`).
    pub code: String,
    /// Severity (`error`, `warning`, `info`).
    pub severity: String,
    /// Short summary.
    pub summary: String,
    /// Detailed explanation.
    pub detail: String,
    /// Actionable fix hint.
    pub how_to_fix: String,
}

/// One installed mod entry returned by [`list_mods`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModListEntry {
    /// Unique mod identifier (`mod_id`, or directory name if manifest failed to parse).
    pub mod_id: String,
    /// Human-readable display name.
    pub name: String,
    /// SemVer version (or `""` if manifest failed to parse).
    pub version: String,
    /// Optional mod author.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Optional short description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Mod folder on disk (`FableExtMods/<mod_id>`).
    pub path: PathBuf,
    /// Trust badge (`sandboxed`, `game_memory_access`, `native`) (`#281`).
    pub trust_level: ModTrustLevel,
    /// `true` if FableExt loads a DLL of this mod (`tiers.plugins`).
    pub has_native_files: bool,
    /// Every `.dll`, `.exe` and `.asi` in the mod, loaded or not.
    #[serde(default)]
    pub program_files: ProgramFiles,
    /// `true` if `.fablex-install.json` is present inside the mod folder.
    pub managed_by_installer: bool,
    /// Parsed install marker when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_marker: Option<InstallMarker>,
    /// `true` if `mod_id` is in `_config/disabled_mods.toml` `off`.
    pub player_off: bool,
    /// Effective load state and reason.
    pub state: ModLoadState,
    /// All scene-check diagnostics referencing this mod.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<ModDiagnosticSummary>,
}

/// Full mod inventory returned by [`list_mods`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModListReport {
    /// Path to `FableExtMods/`.
    pub mods_dir: PathBuf,
    /// `true` while the game is running, see [`is_game_running`].
    pub game_running: bool,
    /// `true` when `FableExtMods/fablex_load_order.json` exists.
    pub load_order_present: bool,
    /// Warning emitted if `_config/disabled_mods.toml` was corrupt or unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_warning: Option<String>,
    /// All discovered mods in the order they load without an order file. Broken ones come last.
    pub mods: Vec<ModListEntry>,
}

/// Lists every installed mod under `mods_dir` together with its trust level, install marker,
/// player switch state, manager load-order state, and any blocking FX diagnostics.
pub fn list_mods(mods_dir: &Path) -> Result<ModListReport, InstallError> {
    let game_running = is_game_running(mods_dir);
    let (mods_state, state_warning) = load_mods_state(mods_dir);

    let lo_path = mods_dir.join("fablex_load_order.json");
    let load_order_present = lo_path.is_file();
    let load_order = if load_order_present {
        LoadOrderFile::from_file(&lo_path).ok()
    } else {
        None
    };

    if !mods_dir.is_dir() {
        return Ok(ModListReport {
            mods_dir: mods_dir.to_path_buf(),
            game_running,
            load_order_present,
            state_warning,
            mods: Vec::new(),
        });
    }

    let parse_opts = ManifestParseOptions::runtime();
    let discovered = discover_mods_dir_with_options(mods_dir, &parse_opts).unwrap_or_default();

    let next = check_next_start(mods_dir, &mods_state.off);
    let loaded_ids: BTreeSet<&str> = next.loaded.iter().map(|m| m.mod_id.as_str()).collect();

    let mut diags_by_mod: BTreeMap<String, Vec<ModDiagnosticSummary>> = BTreeMap::new();
    for d in &next.diagnostics {
        let summary = ModDiagnosticSummary {
            code: d.code.as_str().to_owned(),
            severity: match d.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "info",
            }
            .to_owned(),
            summary: d.what.clone(),
            detail: d.why.clone(),
            how_to_fix: d.how_to_fix.clone(),
        };
        for m in &d.mods {
            let mut summary = summary.clone();
            let own = diags_by_mod.entry(m.clone()).or_default();
            match next.left_out.get(m) {
                // The reason a mod is left out comes first.
                Some(why) if why.diagnostic.code == d.code && why.diagnostic.what == d.what => {
                    own.insert(0, summary);
                }
                // The mod that stays on of two that cannot be used together.
                None if summary.code == "FX-E209" && loaded_ids.contains(m.as_str()) => {
                    summary.severity = "warning".to_owned();
                    own.push(summary);
                }
                _ => own.push(summary),
            }
        }
    }

    let mut entries_by_id: BTreeMap<String, ModListEntry> = BTreeMap::new();

    for cand in &discovered.candidates {
        let mod_id = cand.manifest.mod_id.clone();
        let mod_dir = cand
            .mod_dir
            .clone()
            .unwrap_or_else(|| mods_dir.join(&mod_id));
        let install_marker = read_install_marker(&mod_dir);
        let managed_by_installer = install_marker.is_some();
        let has_native_files = cand.manifest.has_native_plugins();
        let trust_level = cand.manifest.trust_level();
        let program_files = find_program_files(&mod_dir, Some(&cand.manifest));
        let player_off = mods_state.off.contains(&mod_id);
        let mod_diags = diags_by_mod.remove(&mod_id).unwrap_or_default();

        let state = classify_mod_state(
            &mod_id,
            player_off,
            loaded_ids.contains(mod_id.as_str()),
            load_order.as_ref(),
            &mod_diags,
        );

        entries_by_id.insert(
            mod_id.clone(),
            ModListEntry {
                mod_id,
                name: cand.manifest.name.clone(),
                version: cand.manifest.version.clone(),
                author: cand.manifest.author.clone(),
                description: cand.manifest.description.clone(),
                path: mod_dir,
                trust_level,
                has_native_files,
                program_files,
                managed_by_installer,
                install_marker,
                player_off,
                state,
                diagnostics: mod_diags,
            },
        );
    }

    // Also include broken mod folders (failed manifest parse / missing manifest) that showed up
    // in discovery diagnostics so `fablex mods`, `doctor`, and the desktop app surface why they
    // are not loading.
    for (mod_id, mod_diags) in diags_by_mod {
        if entries_by_id.contains_key(&mod_id) {
            continue;
        }
        let mod_dir = mods_dir.join(&mod_id);
        if !mod_dir.is_dir() {
            continue;
        }
        let install_marker = read_install_marker(&mod_dir);
        let managed_by_installer = install_marker.is_some();
        let program_files = find_program_files(&mod_dir, None);
        let player_off = mods_state.off.contains(&mod_id);
        let state = classify_mod_state(&mod_id, player_off, false, load_order.as_ref(), &mod_diags);
        entries_by_id.insert(
            mod_id.clone(),
            ModListEntry {
                mod_id: mod_id.clone(),
                name: mod_id,
                version: String::new(),
                author: None,
                description: None,
                path: mod_dir,
                trust_level: ModTrustLevel::Sandboxed,
                has_native_files: false,
                program_files,
                managed_by_installer,
                install_marker,
                player_off,
                state,
                diagnostics: mod_diags,
            },
        );
    }

    let mut mods: Vec<ModListEntry> = loadouts::automatic_order(&discovered.candidates, &mods_state.off)
        .iter()
        .filter_map(|id| entries_by_id.remove(id))
        .collect();
    mods.extend(entries_by_id.into_values());

    Ok(ModListReport {
        mods_dir: mods_dir.to_path_buf(),
        game_running,
        load_order_present,
        state_warning,
        mods,
    })
}

fn classify_mod_state(
    mod_id: &str,
    player_off: bool,
    loaded: bool,
    load_order: Option<&LoadOrderFile>,
    mod_diags: &[ModDiagnosticSummary],
) -> ModLoadState {
    if player_off {
        return ModLoadState::OffByPlayer;
    }
    if loaded {
        return ModLoadState::On;
    }
    if let Some(lo) = load_order {
        match lo.mods.iter().find(|e| e.mod_id == mod_id) {
            Some(entry) if !entry.enabled => return ModLoadState::OffInManager,
            None => return ModLoadState::OmittedFromLoadOrder,
            Some(_) => {}
        }
    }
    if let Some(err) = mod_diags
        .iter()
        .find(|d| d.severity == "error")
        .or_else(|| mod_diags.first())
    {
        return ModLoadState::NotLoaded {
            code: err.code.clone(),
            summary: err.summary.clone(),
            detail: err.detail.clone(),
        };
    }
    ModLoadState::NotLoaded {
        code: "FX-E101".to_owned(),
        summary: "Mod could not be loaded".to_owned(),
        detail: "See `fablex doctor` for details.".to_owned(),
    }
}

/// Switches a mod on (`enabled = true`) or off (`enabled = false`) in
/// `FableExtMods/_config/disabled_mods.toml`.
///
/// Works even while the game is running (the switch applies on the next game start).
/// Switching a mod on also gives it another try when FableExt leaves it out because its plugin
/// crashed the game, as FableExt's own switches do.
/// Returns `Ok(true)` if the state changed, or `Ok(false)` if the mod was already in that state.
pub fn set_mod_enabled(mods_dir: &Path, mod_id: &str, enabled: bool) -> Result<bool, InstallError> {
    if validate_mod_id(mod_id).is_err() {
        return Err(InstallError::ModNotInstalled(mod_id.to_owned()));
    }
    let (mut state, _) = load_mods_state(mods_dir);
    let mod_dir = mods_dir.join(mod_id);
    if !mod_dir.is_dir() && !(enabled && state.off.contains(mod_id)) {
        return Err(InstallError::ModNotInstalled(mod_id.to_owned()));
    }

    let changed = if enabled {
        state.off.remove(mod_id)
    } else {
        state.off.insert(mod_id.to_owned())
    };
    // First, so that a failure here leaves the switch as it was.
    let retried = enabled && retry_after_crash(mods_dir, mod_id)?;
    if changed {
        save_mods_state(mods_dir, &state)?;
    }
    Ok(changed || retried)
}

/// Takes a mod off FableExt's list of mods whose plugin crashed the game. `false` when it is not
/// on it.
fn retry_after_crash(mods_dir: &Path, mod_id: &str) -> Result<bool, InstallError> {
    PluginCrashes::forgive(mods_dir, mod_id)
        .map_err(|e| InstallError::io(PluginCrashes::path(mods_dir), e))
}

/// Switches several mods on or off with one write, and returns how many of them are installed.
///
/// Mods that [`set_mod_enabled`] would refuse are skipped. Only mods that were off get another try
/// after a crash, because "switch all on" says nothing about the ones that were on already.
pub fn set_mods_enabled(
    mods_dir: &Path,
    mod_ids: &[String],
    enabled: bool,
) -> Result<usize, InstallError> {
    let (mut state, _) = load_mods_state(mods_dir);
    let mut count = 0;
    let mut changed = false;
    for mod_id in mod_ids {
        if validate_mod_id(mod_id).is_err()
            || !(mods_dir.join(mod_id).is_dir() || (enabled && state.off.contains(mod_id)))
        {
            continue;
        }
        count += 1;
        changed |= if enabled {
            let was_off = state.off.remove(mod_id);
            if was_off {
                retry_after_crash(mods_dir, mod_id)?;
            }
            was_off
        } else {
            state.off.insert(mod_id.clone())
        };
    }
    if changed {
        save_mods_state(mods_dir, &state)?;
    }
    Ok(count)
}

/// Outcome returned by [`remove_mod`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveOutcome {
    /// Removed `mod_id`.
    pub mod_id: String,
    /// Directory path the mod was removed from.
    pub removed_dir: PathBuf,
    /// Where the mod was kept because it could not go to the Recycle Bin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_copy: Option<PathBuf>,
    /// Message for the player when the mod did not go to the Recycle Bin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Removes an installed mod folder by moving it to the Recycle Bin, preserving
/// `_config/<mod_id>.toml`. When it cannot be recycled it is moved to [`KEPT_MODS_DIR`] and
/// [`RemoveOutcome::warning`] says so. On error the mod is still installed.
///
/// Refuses while the game is running and refuses folders without
/// `.fablex-install.json` unless `force` is `true`.
pub fn remove_mod(
    mods_dir: &Path,
    mod_id: &str,
    force: bool,
) -> Result<RemoveOutcome, InstallError> {
    remove_mod_with(mods_dir, mod_id, force, &RealOps)
}

/// [`remove_mod`] on top of replaceable filesystem actions.
fn remove_mod_with(
    mods_dir: &Path,
    mod_id: &str,
    force: bool,
    ops: &dyn FileOps,
) -> Result<RemoveOutcome, InstallError> {
    if is_game_running(mods_dir) {
        return Err(InstallError::GameRunning);
    }
    if validate_mod_id(mod_id).is_err() {
        return Err(InstallError::ModNotInstalled(mod_id.to_owned()));
    }

    let target_dir = mods_dir.join(mod_id);
    if !target_dir.is_dir() {
        return Err(InstallError::ModNotInstalled(mod_id.to_owned()));
    }

    if read_install_marker(&target_dir).is_none() && !force {
        return Err(InstallError::UnmanagedMod {
            mod_id: mod_id.to_owned(),
            path: target_dir,
        });
    }

    let (kept_copy, warning) =
        split_not_recycled(transaction::take_out(mods_dir, mod_id, &target_dir, ops)?);
    kept_copies::forget_mod(mods_dir, mod_id);

    // If the mod was switched off in `disabled_mods.toml`, clean up its entry so reinstalling it
    // later starts switched on.
    if mods_state_path(mods_dir).is_file() {
        let (mut state, warn) = load_mods_state(mods_dir);
        if warn.is_none() && state.off.remove(mod_id) {
            let _ = save_mods_state(mods_dir, &state);
        }
    }

    Ok(RemoveOutcome {
        mod_id: mod_id.to_owned(),
        removed_dir: target_dir,
        kept_copy,
        warning,
    })
}
