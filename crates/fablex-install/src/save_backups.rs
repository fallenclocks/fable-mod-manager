//! Save snapshots: `.zip` backups of mod save data (`FableExtMods/_cosave_vault/`) and, when the
//! player picked one, the folder holding the game's own saves.
//!
//! Rules this module keeps:
//! - Files are streamed, so size does not matter. Anything that cannot be backed up is recorded by
//!   name inside the snapshot, which then stays marked incomplete for good.
//! - The save folder recorded in a snapshot is shown to the player and never used as a destination.
//! - A restore unpacks everything next to the destination first, then takes a safety snapshot of
//!   every file it will replace, and only then swaps files in by rename. Any failure puts the
//!   previous files back.
//! - Files that exist now but are not in the snapshot are left alone. Deleting them could destroy
//!   newer saves the player still wants.
//!
//! Errors are plain sentences meant to be shown to the player as they are.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::archive::{register_path_case_check, validate_entry_path};
use crate::load_order::utc_rfc3339_now;
use crate::state::{atomic_write, is_game_running, is_loaded_by_process};

/// Relative directory under `FableExtMods/` storing save snapshots.
pub const SAVE_BACKUPS_REL_DIR: &str = "_save_backups";

/// Relative directory under `FableExtMods/` where FableExt mods keep their save data.
pub const MOD_SAVE_DATA_REL_DIR: &str = "_cosave_vault";

/// Relative path remembering the game saves folder the player chose for this library.
pub const SAVE_FOLDER_REL: &str = "_runtime/fmm_save_folder.json";

const MANIFEST_NAME: &str = "fmm_snapshot.json";
const MANIFEST_VERSION: u32 = 2;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
const PARTIAL_PREFIX: &str = ".fmm-snapshot-";
const COPY_BUFFER_BYTES: usize = 256 * 1024;

/// Which kind of save data a file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveArea {
    /// Data FableExt mods store in `_cosave_vault/`.
    ModData,
    /// The game saves folder the player chose.
    GameSaves,
}

impl SaveArea {
    /// Plain name shown to the player.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ModData => "mod save data",
            Self::GameSaves => "game saves",
        }
    }

    /// Top-level folder inside the archive. Both names predate the manifest, so old snapshots use
    /// them too.
    const fn prefix(self) -> &'static str {
        match self {
            Self::ModData => MOD_SAVE_DATA_REL_DIR,
            Self::GameSaves => "saves",
        }
    }

    fn from_prefix(prefix: &str) -> Option<Self> {
        [Self::ModData, Self::GameSaves]
            .into_iter()
            .find(|area| area.prefix() == prefix)
    }
}

/// One file or folder that could not be backed up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotProblem {
    /// Which save data it belongs to.
    pub area: SaveArea,
    /// Path relative to that save folder.
    pub path: String,
    /// Why it is missing.
    pub reason: String,
}

/// Why a snapshot was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotKind {
    /// Created by the player.
    Manual,
    /// Safety copy of the files a restore was about to replace.
    BeforeRestore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SnapshotFile {
    area: SaveArea,
    path: String,
    size_bytes: u64,
    modified_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotManifest {
    schema_version: u32,
    created_at: String,
    kind: SnapshotKind,
    /// Where the game saves came from. Display only: never a restore destination.
    game_saves_folder: Option<String>,
    files: Vec<SnapshotFile>,
    problems: Vec<SnapshotProblem>,
}

/// How far a snapshot can be trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotState {
    /// Every file that was meant to be in it is there.
    Complete,
    /// Some files could not be backed up; see [`SaveSnapshotInfo::problems`].
    Incomplete,
    /// Made by an older version, which left out files over 32 MB without recording it.
    OldFormat,
    /// Cannot be read or does not match its own contents list.
    Damaged(String),
}

/// Summary of one snapshot under `FableExtMods/_save_backups/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSnapshotInfo {
    /// Full path to the snapshot `.zip`.
    pub path: PathBuf,
    /// Archive filename.
    pub file_name: String,
    /// Archive size in bytes.
    pub size_bytes: u64,
    /// Number of save files stored inside the snapshot.
    pub file_count: usize,
    /// How many of them are mod save data.
    pub mod_data_files: usize,
    /// How many of them are game saves.
    pub game_save_files: usize,
    /// Folder the game saves came from, for display only.
    pub game_saves_folder: Option<String>,
    /// Why the snapshot was taken.
    pub kind: SnapshotKind,
    /// Whether anything is missing.
    pub state: SnapshotState,
    /// Files and folders that could not be backed up.
    pub problems: Vec<SnapshotProblem>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SaveFolderDoc {
    folder: Option<PathBuf>,
}

/// Loads the game saves folder the player chose for this library, if any.
#[must_use]
pub fn load_save_folder(mods_dir: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(mods_dir.join(SAVE_FOLDER_REL)).ok()?;
    serde_json::from_str::<SaveFolderDoc>(&raw).ok()?.folder
}

/// Remembers (or with `None` forgets) the game saves folder for this library.
pub fn store_save_folder(mods_dir: &Path, folder: Option<&Path>) -> Result<(), String> {
    let doc = SaveFolderDoc {
        folder: folder.map(Path::to_path_buf),
    };
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    atomic_write(&mods_dir.join(SAVE_FOLDER_REL), &bytes).map_err(|e| e.to_string())
}

/// Checks that `folder` can serve as the game saves folder: a real folder, not a link or a whole
/// drive, and not overlapping `FableExtMods` (a snapshot would then contain older snapshots).
pub fn check_save_folder(mods_dir: &Path, folder: &Path) -> Result<(), String> {
    let shown = folder.display();
    let meta = fs::symlink_metadata(folder).map_err(|e| {
        format!(
            "The game saves folder '{shown}' can't be opened ({}). Choose it again.",
            describe(&e)
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "'{shown}' is a link to another folder. Choose the real folder instead."
        ));
    }
    if !meta.is_dir() {
        return Err(format!("'{shown}' is not a folder."));
    }
    if !folder.is_absolute() || folder.parent().is_none() {
        return Err("Choose the folder that holds the saves, not a whole drive.".to_owned());
    }
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (folder, mods) = (real(folder), real(mods_dir));
    if folder.starts_with(&mods) || mods.starts_with(&folder) {
        return Err(format!(
            "'{shown}' overlaps FableExtMods. Choose the folder that holds only the game's saves."
        ));
    }
    Ok(())
}

/// Lists snapshots under `FableExtMods/_save_backups/`, newest first. Unreadable ones are listed
/// as damaged rather than hidden.
#[must_use]
pub fn list_save_snapshots(mods_dir: &Path) -> Vec<SaveSnapshotInfo> {
    let Ok(entries) = fs::read_dir(mods_dir.join(SAVE_BACKUPS_REL_DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<SaveSnapshotInfo> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        })
        .map(|p| summarize(&p))
        .collect();
    out.sort_by(|a, b| b.file_name.cmp(&a.file_name));
    out
}

fn summarize(path: &Path) -> SaveSnapshotInfo {
    let mut info = SaveSnapshotInfo {
        path: path.to_path_buf(),
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size_bytes: fs::metadata(path).map_or(0, |m| m.len()),
        file_count: 0,
        mod_data_files: 0,
        game_save_files: 0,
        game_saves_folder: None,
        kind: SnapshotKind::Manual,
        state: SnapshotState::OldFormat,
        problems: Vec::new(),
    };
    let read = open_archive(path).and_then(|mut archive| {
        let manifest = read_manifest(&mut archive)?;
        Ok((archive, manifest))
    });
    let (archive, manifest) = match read {
        Ok(found) => found,
        Err(reason) => {
            info.state = SnapshotState::Damaged(reason);
            return info;
        }
    };
    for name in archive.file_names().flatten() {
        if name.ends_with('/') {
            continue;
        }
        match name.split('/').next().and_then(SaveArea::from_prefix) {
            Some(SaveArea::ModData) => info.mod_data_files += 1,
            Some(SaveArea::GameSaves) => info.game_save_files += 1,
            None => {}
        }
    }
    info.file_count = info.mod_data_files + info.game_save_files;
    if let Some(manifest) = manifest {
        info.state = if manifest.files.len() != info.file_count {
            SnapshotState::Damaged("its contents do not match its own list".to_owned())
        } else if manifest.problems.is_empty() {
            SnapshotState::Complete
        } else {
            SnapshotState::Incomplete
        };
        info.game_saves_folder = manifest.game_saves_folder;
        info.kind = manifest.kind;
        info.problems = manifest.problems;
    }
    info
}

/// Creates a snapshot of the mod save data and, if given, the chosen game saves folder.
///
/// Succeeds with a snapshot marked incomplete when some files could not be read. Fails when there
/// is nothing to back up, nothing could be read, or the archive could not be written.
pub fn create_save_snapshot(
    mods_dir: &Path,
    label: &str,
    game_saves: Option<&Path>,
) -> Result<SaveSnapshotInfo, String> {
    let mut found = Found::default();
    found.collect_root(SaveArea::ModData, &mods_dir.join(MOD_SAVE_DATA_REL_DIR));
    if let Some(folder) = game_saves {
        check_save_folder(mods_dir, folder)?;
        found.collect_root(SaveArea::GameSaves, folder);
    }
    if found.files.is_empty() && found.problems.is_empty() {
        return Err(if game_saves.is_some() {
            "Nothing to back up yet: there is no mod save data and the game saves folder is empty."
        } else {
            "Nothing to back up yet: there is no mod save data and no game saves folder is chosen."
        }
        .to_owned());
    }
    let (path, manifest) =
        write_snapshot(mods_dir, label, SnapshotKind::Manual, game_saves, found)?;
    if manifest.files.is_empty() {
        let _ = fs::remove_file(&path);
        return Err(format!(
            "No snapshot was made because no file could be read: {}.",
            name_problems(&manifest.problems)
        ));
    }
    Ok(summarize(&path))
}

/// Joins problem names and reasons into one sentence, shortening long lists.
fn name_problems(problems: &[SnapshotProblem]) -> String {
    let mut text = problems
        .iter()
        .take(5)
        .map(|p| format!("{} ({})", p.path, p.reason))
        .collect::<Vec<_>>()
        .join(", ");
    if problems.len() > 5 {
        text.push_str(&format!(" and {} more", problems.len() - 5));
    }
    text
}

struct FoundFile {
    area: SaveArea,
    source: PathBuf,
    path: String,
}

#[derive(Default)]
struct Found {
    files: Vec<FoundFile>,
    problems: Vec<SnapshotProblem>,
    seen: HashMap<String, (String, bool)>,
}

impl Found {
    fn problem(&mut self, area: SaveArea, path: &str, reason: impl Into<String>) {
        self.problems.push(SnapshotProblem {
            area,
            path: path.to_owned(),
            reason: reason.into(),
        });
    }

    fn collect_root(&mut self, area: SaveArea, root: &Path) {
        match fs::symlink_metadata(root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => self.problem(area, "(whole folder)", describe(&e)),
            Ok(m) if m.file_type().is_symlink() => {
                self.problem(area, "(whole folder)", "it is a link to another place");
            }
            Ok(_) => self.collect(area, root, ""),
        }
    }

    fn collect(&mut self, area: SaveArea, dir: &Path, rel: &str) {
        let shown = if rel.is_empty() { "(whole folder)" } else { rel };
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => return self.problem(area, shown, describe(&e)),
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => paths.push(entry.path()),
                Err(e) => self.problem(area, shown, describe(&e)),
            }
        }
        paths.sort();
        for path in paths {
            let name = path.file_name().unwrap_or_default();
            let lossy = name.to_string_lossy();
            let child = if rel.is_empty() {
                lossy.to_string()
            } else {
                format!("{rel}/{lossy}")
            };
            if name.to_str().is_none() {
                self.problem(area, &child, "its name contains invalid characters");
                continue;
            }
            // `is_symlink` covers junctions too. Other reparse points, such as OneDrive files, read
            // like ordinary files and are backed up.
            match fs::symlink_metadata(&path) {
                Err(e) => self.problem(area, &child, describe(&e)),
                Ok(m) if m.file_type().is_symlink() => {
                    self.problem(area, &child, "it is a link to another place");
                }
                Ok(m) if m.is_dir() => self.collect(area, &path, &child),
                Ok(m) if m.is_file() => {
                    // Never store a name the restore would later refuse.
                    let check = validate_entry_path(&entry_name(area, &child))
                        .and_then(|s| register_path_case_check(&mut self.seen, &s, false));
                    match check {
                        Ok(()) => self.files.push(FoundFile {
                            area,
                            source: path,
                            path: child,
                        }),
                        Err(reason) => self.problem(area, &child, reason),
                    }
                }
                Ok(_) => self.problem(area, &child, "it is not an ordinary file"),
            }
        }
    }
}

fn entry_name(area: SaveArea, rel: &str) -> String {
    format!("{}/{rel}", area.prefix())
}

fn describe(err: &io::Error) -> String {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    match (err.raw_os_error(), err.kind()) {
        (Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION), _) => {
            "it is in use by another program".to_owned()
        }
        (_, io::ErrorKind::PermissionDenied) => "Windows denied access".to_owned(),
        (_, io::ErrorKind::NotFound) => "it no longer exists".to_owned(),
        _ => err.to_string(),
    }
}

fn modified_ms(meta: &Metadata) -> Option<u64> {
    let since = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(since.as_millis()).ok()
}

fn unique_suffix() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos:x}-{seq}", std::process::id())
}

fn slug(label: &str) -> String {
    let clean: String = label
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(36)
        .collect();
    let trimmed = clean.trim_matches('-');
    if trimmed.is_empty() {
        "snapshot".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Writes the archive under a temporary name and renames it once finished, so an interrupted
/// backup never shows up as a snapshot.
fn write_snapshot(
    mods_dir: &Path,
    label: &str,
    kind: SnapshotKind,
    game_saves: Option<&Path>,
    found: Found,
) -> Result<(PathBuf, SnapshotManifest), String> {
    let dir = mods_dir.join(SAVE_BACKUPS_REL_DIR);
    let fail = |e: &dyn std::fmt::Display| format!("Could not write the snapshot: {e}");
    fs::create_dir_all(&dir).map_err(|e| fail(&e))?;
    remove_stale_partials(&dir);

    let created_at = utc_rfc3339_now();
    let partial = dir.join(format!("{PARTIAL_PREFIX}{}.partial", unique_suffix()));
    let mut manifest = SnapshotManifest {
        schema_version: MANIFEST_VERSION,
        created_at: created_at.clone(),
        kind,
        game_saves_folder: game_saves.map(|p| p.display().to_string()),
        files: Vec::new(),
        problems: found.problems,
    };
    let written = (|| {
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&partial)
            .map_err(|e| fail(&e))?;
        let mut writer = ZipWriter::new(file);
        for item in &found.files {
            match store_file(&mut writer, item)? {
                Ok(stored) => manifest.files.push(stored),
                Err(reason) => manifest.problems.push(SnapshotProblem {
                    area: item.area,
                    path: item.path.clone(),
                    reason,
                }),
            }
        }
        writer
            .start_file(MANIFEST_NAME, zip_options())
            .map_err(|e| fail(&e))?;
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| fail(&e))?;
        writer.write_all(&json).map_err(|e| fail(&e))?;
        let mut file = writer.finish().map_err(|e| fail(&e))?;
        // A dropped entry rewinds the archive and can leave old bytes behind the new end.
        let end = file.stream_position().map_err(|e| fail(&e))?;
        file.set_len(end).map_err(|e| fail(&e))?;
        file.sync_all().map_err(|e| fail(&e))?;
        drop(file);

        let stem = format!("{}-{}", created_at.replace(':', "-"), slug(label));
        let mut target = dir.join(format!("{stem}.zip"));
        let mut n = 2;
        while target.exists() {
            target = dir.join(format!("{stem}-{n}.zip"));
            n += 1;
        }
        fs::rename(&partial, &target).map_err(|e| fail(&e))?;
        Ok(target)
    })();
    match written {
        Ok(target) => Ok((target, manifest)),
        Err(err) => {
            let _ = fs::remove_file(&partial);
            Err(err)
        }
    }
}

/// Removes half-written archives left behind when the app was closed during a backup.
fn remove_stale_partials(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(PARTIAL_PREFIX) && name.ends_with(".partial") {
            // Fails harmlessly if another snapshot is still being written.
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn zip_options() -> SimpleFileOptions {
    // `large_file` allows entries over 4 GiB, including files that grow while being read.
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true)
}

/// Streams one file into the archive. The outer error means the archive itself cannot be written;
/// the inner one says why this file had to be left out.
fn store_file(
    writer: &mut ZipWriter<File>,
    item: &FoundFile,
) -> Result<Result<SnapshotFile, String>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("Could not write the snapshot: {e}");
    // A file written to during the copy could be stored half old, half new, so try once more.
    for _ in 0..2 {
        let opened = File::open(&item.source).and_then(|f| Ok((f.metadata()?, f)));
        let (before, mut source) = match opened {
            Ok(found) => found,
            Err(e) => return Ok(Err(describe(&e))),
        };
        writer
            .start_file(entry_name(item.area, &item.path), zip_options())
            .map_err(|e| fail(&e))?;
        let mut buf = vec![0u8; COPY_BUFFER_BYTES];
        let mut copied = 0u64;
        let read_error = loop {
            match source.read(&mut buf) {
                Ok(0) => break None,
                Ok(n) => {
                    writer.write_all(&buf[..n]).map_err(|e| fail(&e))?;
                    copied += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => break Some(e),
            }
        };
        if let Some(e) = read_error {
            writer.abort_file().map_err(|e| fail(&e))?;
            return Ok(Err(describe(&e)));
        }
        let unchanged = fs::metadata(&item.source).is_ok_and(|after| {
            copied == before.len()
                && after.len() == before.len()
                && after.modified().ok() == before.modified().ok()
        });
        if unchanged {
            return Ok(Ok(SnapshotFile {
                area: item.area,
                path: item.path.clone(),
                size_bytes: copied,
                modified_ms: modified_ms(&before),
            }));
        }
        writer.abort_file().map_err(|e| fail(&e))?;
    }
    Ok(Err("it kept changing while it was being copied".to_owned()))
}

fn open_archive(path: &Path) -> Result<ZipArchive<File>, String> {
    let file = File::open(path).map_err(|e| describe(&e))?;
    ZipArchive::new(file).map_err(|e| e.to_string())
}

/// Reads the contents list, or `None` for a snapshot made before it existed.
fn read_manifest(archive: &mut ZipArchive<File>) -> Result<Option<SnapshotManifest>, String> {
    let entry = match archive.by_name(MANIFEST_NAME) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut raw = Vec::new();
    entry
        .take(MAX_MANIFEST_BYTES)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    let version = serde_json::from_slice::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.get("schema_version")?.as_u64());
    if version.is_some_and(|v| v > u64::from(MANIFEST_VERSION)) {
        return Err("it was made by a newer version of this app".to_owned());
    }
    serde_json::from_slice(&raw)
        .map(Some)
        .map_err(|_| "its contents list can't be read".to_owned())
}

/// What to restore, and where to.
#[derive(Debug, Clone)]
pub struct RestoreRequest {
    /// The `FableExtMods` folder.
    pub mods_dir: PathBuf,
    /// The snapshot `.zip`.
    pub snapshot: PathBuf,
    /// Restore mod save data to `_cosave_vault/`.
    pub mod_data: bool,
    /// Restore game saves to this folder, which the player must have confirmed.
    pub game_saves: Option<PathBuf>,
    /// Game executables whose running process blocks the restore even without FableExt loaded.
    pub game_exes: Vec<PathBuf>,
}

/// What a finished restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// Mod save data files put back.
    pub mod_data_files: usize,
    /// Game save files put back.
    pub game_save_files: usize,
    /// Safety snapshot of the files that were replaced, or `None` if nothing was replaced.
    pub safety_snapshot: Option<PathBuf>,
}

struct PlannedFile {
    index: usize,
    path: String,
    size_bytes: u64,
    modified_ms: Option<u64>,
}

/// One destination folder with its working folder beside it, so moving files in is a rename.
struct AreaPlan {
    area: SaveArea,
    root: PathBuf,
    work: PathBuf,
    files: Vec<PlannedFile>,
}

enum UndoStep {
    RemoveFile(PathBuf),
    RemoveDir(PathBuf),
    PutBack { kept: PathBuf, target: PathBuf },
}

/// Restores a snapshot. See the module docs for the order of steps and what is guaranteed.
pub fn restore_save_snapshot(request: &RestoreRequest) -> Result<RestoreOutcome, String> {
    refuse_while_running(request)?;
    let mut archive = open_archive(&request.snapshot)
        .map_err(|e| format!("This snapshot can't be opened: {e}."))?;
    let plans = plan_restore(request, &mut archive)?;

    let mut leave_work = false;
    let result = (|| {
        for plan in &plans {
            unpack_area(&mut archive, plan)?;
        }
        let safety = take_safety_snapshot(request, &plans)?;
        refuse_while_running(request)?;
        let known: BTreeMap<(SaveArea, &str), &SnapshotFile> = safety
            .iter()
            .flat_map(|(_, m)| &m.files)
            .map(|f| ((f.area, f.path.as_str()), f))
            .collect();
        let mut undo = Vec::new();
        if let Err(err) = swap_in(&plans, &known, &mut undo) {
            let stuck = roll_back(undo);
            if stuck.is_empty() {
                return Err(format!("{err} Nothing was changed."));
            }
            leave_work = true;
            let copies = safety
                .as_ref()
                .map_or_else(String::new, |(p, _)| format!(" and in '{}'", p.display()));
            return Err(format!(
                "{err} These files could not be put back: {}. Their previous contents are in {}{copies}.",
                stuck.join(", "),
                plans
                    .iter()
                    .map(|p| format!("'{}'", p.work.join("old").display()))
                    .collect::<Vec<_>>()
                    .join(" or "),
            ));
        }
        let count = |area| {
            plans
                .iter()
                .filter(|p| p.area == area)
                .map(|p| p.files.len())
                .sum()
        };
        Ok(RestoreOutcome {
            mod_data_files: count(SaveArea::ModData),
            game_save_files: count(SaveArea::GameSaves),
            safety_snapshot: safety.map(|(path, _)| path),
        })
    })();
    if !leave_work {
        for plan in &plans {
            let _ = fs::remove_dir_all(&plan.work);
        }
    }
    result
}

fn refuse_while_running(request: &RestoreRequest) -> Result<(), String> {
    if is_game_running(&request.mods_dir)
        || request.game_exes.iter().any(|exe| is_loaded_by_process(exe))
    {
        return Err("Close Fable before restoring saves. Nothing was changed.".to_owned());
    }
    Ok(())
}

/// Checks every archive entry and every destination before anything is written.
fn plan_restore(
    request: &RestoreRequest,
    archive: &mut ZipArchive<File>,
) -> Result<Vec<AreaPlan>, String> {
    let manifest = read_manifest(archive)
        .map_err(|e| format!("This snapshot can't be used: {e}."))?;
    let mut listed: BTreeMap<(SaveArea, String), &SnapshotFile> = manifest
        .iter()
        .flat_map(|m| &m.files)
        .map(|f| ((f.area, f.path.clone()), f))
        .collect();
    let refuse = |why: String| format!("This snapshot was refused as unsafe or damaged: {why}. Nothing was changed.");

    let mut by_area: BTreeMap<SaveArea, Vec<PlannedFile>> = BTreeMap::new();
    let mut seen = HashMap::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|e| refuse(e.to_string()))?;
        let name = entry.name().map_err(|e| refuse(e.to_string()))?.into_owned();
        if name == MANIFEST_NAME {
            continue;
        }
        let is_link = entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o170000) == 0o120000);
        if is_link {
            return Err(refuse(format!("'{name}' is a link")));
        }
        let segments = validate_entry_path(&name).map_err(&refuse)?;
        register_path_case_check(&mut seen, &segments, entry.is_dir()).map_err(&refuse)?;
        let area = SaveArea::from_prefix(&segments[0])
            .ok_or_else(|| refuse(format!("unexpected entry '{name}'")))?;
        if entry.is_dir() {
            continue;
        }
        let path = segments[1..].join("/");
        if path.is_empty() {
            return Err(refuse(format!("unexpected entry '{name}'")));
        }
        let mut modified_ms = None;
        if manifest.is_some() {
            let file = listed
                .remove(&(area, path.clone()))
                .filter(|f| f.size_bytes == entry.size())
                .ok_or_else(|| refuse(format!("'{name}' does not match its contents list")))?;
            modified_ms = file.modified_ms;
        }
        by_area.entry(area).or_default().push(PlannedFile {
            index,
            path,
            size_bytes: entry.size(),
            modified_ms,
        });
    }
    if let Some((_, path)) = listed.keys().next() {
        return Err(refuse(format!("'{path}' is missing from it")));
    }

    let mut plans = Vec::new();
    if request.mod_data {
        if let Some(files) = by_area.remove(&SaveArea::ModData) {
            plans.push(AreaPlan {
                area: SaveArea::ModData,
                root: request.mods_dir.join(MOD_SAVE_DATA_REL_DIR),
                work: request.mods_dir.join(work_dir_name()),
                files,
            });
        }
    }
    if let (Some(folder), Some(files)) =
        (&request.game_saves, by_area.remove(&SaveArea::GameSaves))
    {
        check_save_folder(&request.mods_dir, folder)?;
        let parent = folder.parent().unwrap_or(folder);
        plans.push(AreaPlan {
            area: SaveArea::GameSaves,
            root: folder.clone(),
            work: parent.join(work_dir_name()),
            files,
        });
    }
    if plans.is_empty() {
        return Err("Nothing to restore: choose at least one kind of save data.".to_owned());
    }
    for plan in &plans {
        for file in &plan.files {
            check_target(&plan.root, &file.path).map_err(unchanged)?;
        }
    }
    Ok(plans)
}

fn unchanged(err: String) -> String {
    format!("{err} Nothing was changed.")
}

fn work_dir_name() -> String {
    format!("_fmm_restore-{}", unique_suffix())
}

/// Returns the metadata of the file to be replaced, or `None` if there is none yet. Refuses to go
/// through links or to replace anything but an ordinary file.
fn check_target(root: &Path, rel: &str) -> Result<Option<Metadata>, String> {
    let refuse = |path: &Path, why: &str| {
        Err(format!(
            "Can't restore to '{}' because {why}.",
            path.display()
        ))
    };
    let mut path = root.to_path_buf();
    let mut rest = rel.split('/').peekable();
    loop {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return refuse(&path, &describe(&e)),
        };
        if meta.file_type().is_symlink() {
            return refuse(&path, "it is a link to another place");
        }
        match rest.next() {
            Some(_) if !meta.is_dir() => return refuse(&path, "a file is in the way"),
            Some(segment) => path.push(segment),
            None if !meta.is_file() => return refuse(&path, "a folder is in the way"),
            None => return Ok(Some(meta)),
        }
    }
}

/// Unpacks one area into its working folder. The zip reader checks each file's CRC at the end.
fn unpack_area(archive: &mut ZipArchive<File>, plan: &AreaPlan) -> Result<(), String> {
    let fail = |path: &str, e: &dyn std::fmt::Display| {
        format!("Could not unpack '{path}' from the snapshot: {e}. Nothing was changed.")
    };
    fs::create_dir(&plan.work).map_err(|e| {
        format!(
            "Could not create a working folder at '{}': {}. Nothing was changed.",
            plan.work.display(),
            describe(&e)
        )
    })?;
    for file in &plan.files {
        let staged = plan.work.join("new").join(&file.path);
        if let Some(parent) = staged.parent() {
            fs::create_dir_all(parent).map_err(|e| fail(&file.path, &e))?;
        }
        let entry = archive
            .by_index(file.index)
            .map_err(|e| fail(&file.path, &e))?;
        let mut out = File::create_new(&staged).map_err(|e| fail(&file.path, &e))?;
        // Never write more than the size announced up front.
        let written = io::copy(&mut entry.take(file.size_bytes + 1), &mut out)
            .map_err(|e| fail(&file.path, &e))?;
        if written != file.size_bytes {
            return Err(fail(&file.path, &"its size is wrong"));
        }
        // Games often pick the latest save by date, so dates come back too.
        if let Some(ms) = file.modified_ms {
            let _ = out.set_modified(UNIX_EPOCH + Duration::from_millis(ms));
        }
        out.sync_all().map_err(|e| fail(&file.path, &e))?;
    }
    Ok(())
}

/// Backs up every file about to be replaced. Any gap aborts the restore.
fn take_safety_snapshot(
    request: &RestoreRequest,
    plans: &[AreaPlan],
) -> Result<Option<(PathBuf, SnapshotManifest)>, String> {
    let mut found = Found::default();
    for plan in plans {
        for file in &plan.files {
            let current = check_target(&plan.root, &file.path).map_err(unchanged)?;
            if current.is_some() {
                found.files.push(FoundFile {
                    area: plan.area,
                    source: plan.root.join(&file.path),
                    path: file.path.clone(),
                });
            }
        }
    }
    if found.files.is_empty() {
        return Ok(None);
    }
    let game_saves = plans
        .iter()
        .find(|p| p.area == SaveArea::GameSaves)
        .map(|p| p.root.as_path());
    let (path, manifest) = write_snapshot(
        &request.mods_dir,
        "before-restore",
        SnapshotKind::BeforeRestore,
        game_saves,
        found,
    )
    .map_err(|e| format!("The safety snapshot failed, so nothing was restored. {e}"))?;
    if !manifest.problems.is_empty() {
        let _ = fs::remove_file(&path);
        return Err(format!(
            "Nothing was restored, because these current files could not be saved first: {}.",
            name_problems(&manifest.problems)
        ));
    }
    Ok(Some((path, manifest)))
}

fn swap_in(
    plans: &[AreaPlan],
    known: &BTreeMap<(SaveArea, &str), &SnapshotFile>,
    undo: &mut Vec<UndoStep>,
) -> Result<(), String> {
    for plan in plans {
        for file in &plan.files {
            let target = plan.root.join(&file.path);
            let fail = |e: &io::Error| {
                format!(
                    "The restore stopped because '{}' could not be replaced: {}.",
                    target.display(),
                    describe(e)
                )
            };
            let current = check_target(&plan.root, &file.path)?;
            let saved = known.get(&(plan.area, file.path.as_str()));
            let same = match (&current, saved) {
                (None, None) => true,
                (Some(meta), Some(saved)) => {
                    meta.len() == saved.size_bytes && modified_ms(meta) == saved.modified_ms
                }
                _ => false,
            };
            if !same {
                return Err(format!(
                    "The restore stopped because '{}' changed after the safety snapshot was taken.",
                    target.display()
                ));
            }
            if current.is_some() {
                let kept = plan.work.join("old").join(&file.path);
                if let Some(parent) = kept.parent() {
                    fs::create_dir_all(parent).map_err(|e| fail(&e))?;
                }
                fs::rename(&target, &kept).map_err(|e| fail(&e))?;
                undo.push(UndoStep::PutBack {
                    kept,
                    target: target.clone(),
                });
            } else {
                create_missing_dirs(&target, undo).map_err(|e| fail(&e))?;
            }
            fs::rename(plan.work.join("new").join(&file.path), &target).map_err(|e| fail(&e))?;
            undo.push(UndoStep::RemoveFile(target));
        }
    }
    Ok(())
}

fn create_missing_dirs(target: &Path, undo: &mut Vec<UndoStep>) -> io::Result<()> {
    let missing: Vec<&Path> = target
        .ancestors()
        .skip(1)
        .take_while(|dir| !dir.exists())
        .collect();
    for dir in missing.into_iter().rev() {
        fs::create_dir(dir)?;
        undo.push(UndoStep::RemoveDir(dir.to_path_buf()));
    }
    Ok(())
}

/// Undoes the finished steps newest first and returns the files that could not be put back.
fn roll_back(undo: Vec<UndoStep>) -> Vec<String> {
    let mut stuck = Vec::new();
    for step in undo.into_iter().rev() {
        let (result, path) = match step {
            UndoStep::RemoveFile(path) => (fs::remove_file(&path), path),
            UndoStep::RemoveDir(path) => (fs::remove_dir(&path), path),
            UndoStep::PutBack { kept, target } => (fs::rename(&kept, &target), target),
        };
        if let Err(e) = result {
            stuck.push(format!("{} ({})", path.display(), describe(&e)));
        }
    }
    stuck
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    struct Setup {
        _tmp: TempDir,
        mods: PathBuf,
        vault: PathBuf,
        saves: PathBuf,
    }

    fn setup() -> Setup {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("Fable").join("FableExtMods");
        let vault = mods.join(MOD_SAVE_DATA_REL_DIR);
        let saves = tmp.path().join("Profile").join("GameSaves");
        fs::create_dir_all(&vault).unwrap();
        fs::create_dir_all(&saves).unwrap();
        Setup {
            _tmp: tmp,
            mods,
            vault,
            saves,
        }
    }

    impl Setup {
        fn request(&self, snapshot: &Path) -> RestoreRequest {
            RestoreRequest {
                mods_dir: self.mods.clone(),
                snapshot: snapshot.to_path_buf(),
                mod_data: true,
                game_saves: Some(self.saves.clone()),
                game_exes: Vec::new(),
            }
        }

        fn assert_no_leftovers(&self) {
            for dir in [&self.mods, self.saves.parent().unwrap()] {
                for entry in fs::read_dir(dir).unwrap().flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    assert!(!name.starts_with("_fmm_restore-"), "left behind: {name}");
                }
            }
        }
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut writer = ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn files_over_32_mib_are_backed_up_and_restored() {
        let s = setup();
        let big = s.vault.join("big.fxcs");
        let len = 33 * 1024 * 1024;
        let mut file = File::create(&big).unwrap();
        file.set_len(len).unwrap();
        file.seek(io::SeekFrom::End(-4)).unwrap();
        file.write_all(b"tail").unwrap();
        drop(file);
        fs::write(s.vault.join("small.fxcs"), b"s").unwrap();

        let snap = create_save_snapshot(&s.mods, "big", None).unwrap();
        assert_eq!(snap.file_count, 2);
        assert_eq!(snap.state, SnapshotState::Complete);

        fs::write(&big, b"overwritten").unwrap();
        restore_save_snapshot(&s.request(&snap.path)).unwrap();
        let bytes = fs::read(&big).unwrap();
        assert_eq!(bytes.len() as u64, len);
        assert!(bytes.ends_with(b"tail"));
    }

    #[test]
    fn restores_both_areas_keeps_newer_files_and_saves_replaced_ones_first() {
        let s = setup();
        fs::write(s.vault.join("slot.fxcs"), b"mod-1").unwrap();
        fs::create_dir_all(s.saves.join("hero")).unwrap();
        fs::write(s.saves.join("hero/a.sav"), b"game-1").unwrap();
        let old_time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        File::options()
            .write(true)
            .open(s.saves.join("hero/a.sav"))
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        let snap = create_save_snapshot(&s.mods, "Before Boss", Some(&s.saves)).unwrap();
        assert_eq!((snap.mod_data_files, snap.game_save_files), (1, 1));
        assert_eq!(snap.game_saves_folder, Some(s.saves.display().to_string()));

        fs::write(s.vault.join("slot.fxcs"), b"mod-2").unwrap();
        fs::write(s.saves.join("hero/a.sav"), b"game-2").unwrap();
        fs::write(s.saves.join("hero/newer.sav"), b"keep me").unwrap();

        let out = restore_save_snapshot(&s.request(&snap.path)).unwrap();
        assert_eq!((out.mod_data_files, out.game_save_files), (1, 1));
        assert_eq!(fs::read(s.vault.join("slot.fxcs")).unwrap(), b"mod-1");
        assert_eq!(fs::read(s.saves.join("hero/a.sav")).unwrap(), b"game-1");
        assert_eq!(fs::read(s.saves.join("hero/newer.sav")).unwrap(), b"keep me");
        let restored = fs::metadata(s.saves.join("hero/a.sav")).unwrap();
        assert_eq!(restored.modified().unwrap(), old_time);
        s.assert_no_leftovers();

        // The safety snapshot is listed and brings the replaced files back.
        let safety = out.safety_snapshot.unwrap();
        let listed = list_save_snapshots(&s.mods);
        assert_eq!(listed.len(), 2);
        let info = listed.iter().find(|i| i.path == safety).unwrap();
        assert_eq!(info.kind, SnapshotKind::BeforeRestore);
        assert_eq!(info.state, SnapshotState::Complete);
        restore_save_snapshot(&s.request(&safety)).unwrap();
        assert_eq!(fs::read(s.vault.join("slot.fxcs")).unwrap(), b"mod-2");
        assert_eq!(fs::read(s.saves.join("hero/a.sav")).unwrap(), b"game-2");
    }

    #[test]
    fn the_folder_recorded_in_a_snapshot_is_never_a_destination() {
        let s = setup();
        fs::write(s.saves.join("a.sav"), b"1").unwrap();
        let snap = create_save_snapshot(&s.mods, "x", Some(&s.saves)).unwrap();
        fs::write(s.saves.join("a.sav"), b"2").unwrap();

        let mut request = s.request(&snap.path);
        request.game_saves = None;
        assert!(restore_save_snapshot(&request).is_err());

        let other = s.saves.parent().unwrap().join("Elsewhere");
        fs::create_dir_all(&other).unwrap();
        request.game_saves = Some(other.clone());
        let out = restore_save_snapshot(&request).unwrap();
        assert_eq!(out.safety_snapshot, None);
        assert_eq!(fs::read(other.join("a.sav")).unwrap(), b"1");
        assert_eq!(fs::read(s.saves.join("a.sav")).unwrap(), b"2");
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_files_and_links_are_named_and_the_snapshot_stays_incomplete() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = setup();
        fs::write(s.saves.join("after.sav"), b"fine").unwrap();
        fs::write(s.saves.join("busy.sav"), b"x").unwrap();
        fs::write(s.saves.join("locked.sav"), b"locked").unwrap();
        fs::write(s.saves.join("z.sav"), b"also fine").unwrap();
        let outside = s.saves.parent().unwrap().join("Outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), b"no").unwrap();
        make_junction(&s.saves.join("link"), &outside);

        let _busy = File::options()
            .read(true)
            .share_mode(0)
            .open(s.saves.join("busy.sav"))
            .unwrap();
        // Opens fine for others but fails on the first read.
        let locked = File::options()
            .read(true)
            .write(true)
            .open(s.saves.join("locked.sav"))
            .unwrap();
        locked.lock().unwrap();

        create_save_snapshot(&s.mods, "x", Some(&s.saves)).unwrap();
        let info = list_save_snapshots(&s.mods).remove(0);
        assert_eq!(info.state, SnapshotState::Incomplete);
        assert_eq!(info.game_save_files, 2);
        let mut names: Vec<&str> = info.problems.iter().map(|p| p.path.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["busy.sav", "link", "locked.sav"]);

        // What was backed up still restores.
        drop(locked);
        fs::write(s.saves.join("z.sav"), b"changed").unwrap();
        restore_save_snapshot(&s.request(&info.path)).unwrap();
        assert_eq!(fs::read(s.saves.join("z.sav")).unwrap(), b"also fine");
    }

    #[cfg(windows)]
    fn make_junction(link: &Path, target: &Path) {
        let done = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    }

    #[cfg(windows)]
    #[test]
    fn restore_does_not_write_through_links() {
        let s = setup();
        fs::create_dir_all(s.saves.join("sub")).unwrap();
        fs::write(s.saves.join("sub/a.sav"), b"1").unwrap();
        let snap = create_save_snapshot(&s.mods, "x", Some(&s.saves)).unwrap();
        let outside = s.saves.parent().unwrap().join("Outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("a.sav"), b"outside").unwrap();
        fs::remove_dir_all(s.saves.join("sub")).unwrap();
        make_junction(&s.saves.join("sub"), &outside);

        let err = restore_save_snapshot(&s.request(&snap.path)).unwrap_err();
        assert!(err.contains("link"), "{err}");
        assert_eq!(fs::read(outside.join("a.sav")).unwrap(), b"outside");
        s.assert_no_leftovers();
    }

    #[cfg(windows)]
    #[test]
    fn restore_is_abandoned_when_the_safety_snapshot_fails() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = setup();
        for name in ["a.sav", "b.sav"] {
            fs::write(s.saves.join(name), b"old").unwrap();
        }
        let snap = create_save_snapshot(&s.mods, "x", Some(&s.saves)).unwrap();
        for name in ["a.sav", "b.sav"] {
            fs::write(s.saves.join(name), b"current").unwrap();
        }
        let busy = File::options()
            .read(true)
            .share_mode(0)
            .open(s.saves.join("b.sav"))
            .unwrap();
        let err = restore_save_snapshot(&s.request(&snap.path)).unwrap_err();
        assert!(err.contains("b.sav"), "{err}");
        drop(busy);
        for name in ["a.sav", "b.sav"] {
            assert_eq!(fs::read(s.saves.join(name)).unwrap(), b"current");
        }
        assert_eq!(list_save_snapshots(&s.mods).len(), 1);
        s.assert_no_leftovers();
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_restore_puts_everything_back() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_WRITE: u32 = 0x1 | 0x2;
        let s = setup();
        fs::write(s.vault.join("slot.fxcs"), b"old").unwrap();
        fs::create_dir_all(s.saves.join("b/deep")).unwrap();
        for name in ["a.sav", "b/deep/new.sav", "c.sav"] {
            fs::write(s.saves.join(name), b"old").unwrap();
        }
        let snap = create_save_snapshot(&s.mods, "x", Some(&s.saves)).unwrap();
        fs::write(s.vault.join("slot.fxcs"), b"current").unwrap();
        fs::write(s.saves.join("a.sav"), b"current").unwrap();
        fs::write(s.saves.join("c.sav"), b"current").unwrap();
        fs::remove_dir_all(s.saves.join("b")).unwrap();

        // Readable, so the safety snapshot works, but it cannot be moved out of the way.
        let held = File::options()
            .read(true)
            .share_mode(SHARE_READ_WRITE)
            .open(s.saves.join("c.sav"))
            .unwrap();
        let err = restore_save_snapshot(&s.request(&snap.path)).unwrap_err();
        assert!(err.contains("c.sav") && err.contains("Nothing was changed"), "{err}");
        drop(held);

        assert_eq!(fs::read(s.vault.join("slot.fxcs")).unwrap(), b"current");
        assert_eq!(fs::read(s.saves.join("a.sav")).unwrap(), b"current");
        assert_eq!(fs::read(s.saves.join("c.sav")).unwrap(), b"current");
        assert!(!s.saves.join("b").exists());
        s.assert_no_leftovers();
    }

    #[test]
    fn old_snapshots_are_listed_as_such_and_restore_both_folders() {
        let s = setup();
        let zip = s.mods.join(SAVE_BACKUPS_REL_DIR).join("2026-01-01-old.zip");
        write_zip(
            &zip,
            &[("_cosave_vault/slot.fxcs", b"mod"), ("saves/hero/a.sav", b"game")],
        );
        let info = list_save_snapshots(&s.mods).remove(0);
        assert_eq!(info.state, SnapshotState::OldFormat);
        assert_eq!((info.mod_data_files, info.game_save_files), (1, 1));

        restore_save_snapshot(&s.request(&zip)).unwrap();
        assert_eq!(fs::read(s.vault.join("slot.fxcs")).unwrap(), b"mod");
        assert_eq!(fs::read(s.saves.join("hero/a.sav")).unwrap(), b"game");
    }

    #[test]
    fn unsafe_archive_paths_are_refused_before_anything_is_written() {
        let s = setup();
        fs::write(s.saves.join("a.sav"), b"current").unwrap();
        let zip = s.mods.join(SAVE_BACKUPS_REL_DIR).join("bad.zip");
        for bad in [
            "saves/../../escaped.txt",
            "saves/..\\escaped.txt",
            "/saves/abs.txt",
            "saves/C:/abs.txt",
            "saves/a.sav:stream",
            "elsewhere/file.txt",
        ] {
            write_zip(&zip, &[("saves/a.sav", b"from zip"), (bad, b"bad")]);
            let err = restore_save_snapshot(&s.request(&zip)).unwrap_err();
            assert!(err.contains("refused"), "{bad}: {err}");
            assert_eq!(fs::read(s.saves.join("a.sav")).unwrap(), b"current");
            assert!(!s.saves.parent().unwrap().join("escaped.txt").exists());
        }
        s.assert_no_leftovers();
    }

    #[test]
    fn altered_or_unreadable_snapshots_are_not_restored() {
        let s = setup();
        let dir = s.mods.join(SAVE_BACKUPS_REL_DIR);
        let manifest = br#"{"schema_version":2,"created_at":"x","kind":"manual","game_saves_folder":null,
            "files":[{"area":"mod_data","path":"gone.fxcs","size_bytes":1,"modified_ms":null}],"problems":[]}"#;
        write_zip(&dir.join("a.zip"), &[(MANIFEST_NAME, manifest)]);
        fs::write(dir.join("b.zip"), b"not a zip").unwrap();
        let listed = list_save_snapshots(&s.mods);
        assert_eq!(listed.len(), 2);
        for info in listed {
            assert!(matches!(info.state, SnapshotState::Damaged(_)), "{info:?}");
            assert!(restore_save_snapshot(&s.request(&info.path)).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn restore_is_refused_while_the_game_runs_modded_or_vanilla() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let s = setup();
        fs::write(s.vault.join("slot.fxcs"), b"old").unwrap();
        let snap = create_save_snapshot(&s.mods, "x", None).unwrap();
        fs::write(s.vault.join("slot.fxcs"), b"current").unwrap();
        let core = crate::core_dll_path(&s.mods);
        let exe = s.mods.parent().unwrap().join("Fable.exe");
        fs::create_dir_all(core.parent().unwrap()).unwrap();
        let mut request = s.request(&snap.path);
        request.game_exes = vec![exe.clone()];
        for loaded in [&core, &exe] {
            fs::write(loaded, b"MZ").unwrap();
            let _game = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(loaded)
                .unwrap();
            let err = restore_save_snapshot(&request).unwrap_err();
            assert!(err.contains("Close Fable"), "{err}");
            assert_eq!(fs::read(s.vault.join("slot.fxcs")).unwrap(), b"current");
        }
        restore_save_snapshot(&request).unwrap();
    }

    #[test]
    fn save_folder_choice_is_checked_and_remembered() {
        let s = setup();
        assert_eq!(load_save_folder(&s.mods), None);
        store_save_folder(&s.mods, Some(&s.saves)).unwrap();
        assert_eq!(load_save_folder(&s.mods), Some(s.saves.clone()));
        store_save_folder(&s.mods, None).unwrap();
        assert_eq!(load_save_folder(&s.mods), None);

        assert!(check_save_folder(&s.mods, &s.saves).is_ok());
        assert!(check_save_folder(&s.mods, &s.vault).is_err());
        assert!(check_save_folder(&s.mods, s.mods.parent().unwrap()).is_err());
        assert!(check_save_folder(&s.mods, &s.saves.join("missing")).is_err());
        let drive = s.saves.ancestors().last().unwrap();
        assert!(check_save_folder(&s.mods, drive).is_err());
        assert!(create_save_snapshot(&s.mods, "x", None).is_err());
    }
}
