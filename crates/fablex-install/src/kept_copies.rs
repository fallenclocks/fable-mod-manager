//! Old mod copies stranded in [`KEPT_MODS_DIR`] by an install that never finished.
//!
//! While an install replaces mods, `_kept_mods/<time>-<pid>-<n>/` also holds a small record
//! naming them. It goes away when the install finishes or is undone, so one that is still there
//! means a crash, a power loss, or an undo that failed. Copies kept for any other reason (an old
//! version or a removed mod that could not be recycled) have no record and are never offered.
//!
//! Nothing here deletes a copy.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use fablex_scene::{ManifestParseOptions, ModManifest};
use fablex_sdk::validate_mod_id;
use serde::{Deserialize, Serialize};

use crate::error::InstallError;
use crate::is_game_running;
use crate::state::atomic_write;
use crate::transaction::{is_reparse, occupied, FileOps, MoveStep, RealOps, KEPT_MODS_DIR};

/// Record inside a `_kept_mods/` folder while an install is replacing mods.
pub(crate) const INSTALLING_FILE: &str = ".fablex-installing.json";

/// Contents of [`INSTALLING_FILE`].
#[derive(Debug, Serialize, Deserialize)]
struct InstallingRecord {
    schema_version: u32,
    /// Mods whose old copy is moved into this folder and may have to be put back.
    mods: BTreeSet<String>,
}

/// An old copy that an interrupted install left behind while its mod is not installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptedCopy {
    /// Mod the copy belongs to.
    pub mod_id: String,
    /// Display name from the copy's manifest, when readable.
    pub name: Option<String>,
    /// Version from the copy's manifest, when readable.
    pub version: Option<String>,
    /// Folder holding the copy (`_kept_mods/<time>-<pid>-<n>/<mod_id>`).
    pub path: PathBuf,
}

/// Writes the record to disk and returns it still open.
///
/// On Windows nobody else can read it while it is open, so another app or window never mistakes
/// a running install for an interrupted one. The system closes it when the process dies.
pub(crate) fn write_record(
    folder: &Path,
    mods: impl Iterator<Item = String>,
) -> Result<File, InstallError> {
    let path = folder.join(INSTALLING_FILE);
    let bytes = serde_json::to_vec_pretty(&InstallingRecord {
        schema_version: 1,
        mods: mods.collect(),
    })?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options
        .open(&path)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            // Must survive a power loss that happens right after the first mod was moved.
            file.sync_all()?;
            Ok(file)
        })
        .map_err(|e| InstallError::io(&path, e))
}

fn read_record(folder: &Path) -> Option<InstallingRecord> {
    let raw = fs::read_to_string(folder.join(INSTALLING_FILE)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Folders inside `_kept_mods/`, newest first. Links are skipped.
pub(crate) fn kept_folders(mods_dir: &Path) -> Vec<PathBuf> {
    let root = mods_dir.join(KEPT_MODS_DIR);
    if is_reparse(&root) {
        return Vec::new();
    }
    let mut folders: Vec<PathBuf> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !is_reparse(path))
        .collect();
    folders.sort();
    folders.reverse();
    folders
}

/// Lists old copies left by interrupted installs whose mod is not installed now, newest first.
#[must_use]
pub fn interrupted_copies(mods_dir: &Path) -> Vec<InterruptedCopy> {
    let mut found = Vec::new();
    for folder in kept_folders(mods_dir) {
        let Some(record) = read_record(&folder) else {
            continue;
        };
        for mod_id in record.mods {
            let path = folder.join(&mod_id);
            if validate_mod_id(&mod_id).is_err()
                || !path.is_dir()
                || occupied(&mods_dir.join(&mod_id))
            {
                continue;
            }
            let manifest = ModManifest::from_file_with_options(
                &path.join("manifest.json"),
                Some(&mod_id),
                &ManifestParseOptions::runtime(),
            )
            .ok();
            let (name, version) = manifest.map(|m| (m.name, m.version)).unzip();
            found.push(InterruptedCopy {
                mod_id,
                name,
                version,
                path,
            });
        }
    }
    found
}

/// Moves `copy` back to `FableExtMods/<mod_id>`.
///
/// Refuses while the game is running, and when anything is at that place already. On error the
/// copy stays where it is.
pub fn put_back_kept_copy(mods_dir: &Path, copy: &InterruptedCopy) -> Result<(), InstallError> {
    put_back_with(mods_dir, copy, &RealOps)
}

/// [`put_back_kept_copy`] on top of replaceable filesystem actions.
pub(crate) fn put_back_with(
    mods_dir: &Path,
    copy: &InterruptedCopy,
    ops: &dyn FileOps,
) -> Result<(), InstallError> {
    if is_game_running(mods_dir) {
        return Err(InstallError::GameRunning);
    }
    let target = mods_dir.join(&copy.mod_id);
    if occupied(&target) {
        return Err(InstallError::PlaceTaken(target));
    }
    if !interrupted_copies(mods_dir).contains(copy) {
        return Err(InstallError::MissingInput(copy.path.clone()));
    }
    ops.rename(MoveStep::Restore, &copy.mod_id, &copy.path, &target)
        .map_err(|e| InstallError::io(&copy.path, e))?;
    // The mod is back, so a record that cannot be updated must not turn this into a failure.
    let _ = forget_copy(copy);
    Ok(())
}

/// Stops [`interrupted_copies`] from listing `copy`. The copy itself stays where it is.
pub fn forget_copy(copy: &InterruptedCopy) -> Result<(), InstallError> {
    match copy.path.parent() {
        Some(folder) => forget_in(folder, &copy.mod_id),
        None => Ok(()),
    }
}

/// Forgets every copy of `mod_id`, because the player removed the mod on purpose.
pub(crate) fn forget_mod(mods_dir: &Path, mod_id: &str) {
    for folder in kept_folders(mods_dir) {
        let _ = forget_in(&folder, mod_id);
    }
}

pub(crate) fn forget_in(folder: &Path, mod_id: &str) -> Result<(), InstallError> {
    let Some(mut record) = read_record(folder) else {
        return Ok(());
    };
    if !record.mods.remove(mod_id) {
        return Ok(());
    }
    let path = folder.join(INSTALLING_FILE);
    if record.mods.is_empty() {
        fs::remove_file(&path).map_err(|e| InstallError::io(&path, e))?;
        remove_if_empty(folder);
        Ok(())
    } else {
        atomic_write(&path, &serde_json::to_vec_pretty(&record)?)
    }
}

/// Removes `folder` and then `_kept_mods/`, each only when it is empty.
pub(crate) fn remove_if_empty(folder: &Path) {
    // `remove_dir` refuses non-empty folders, so a kept copy can never be deleted here.
    let _ = fs::remove_dir(folder);
    if let Some(root) = folder.parent() {
        let _ = fs::remove_dir(root);
    }
}
