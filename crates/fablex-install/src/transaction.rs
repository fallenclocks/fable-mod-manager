//! All-or-nothing folder swaps behind [`crate::commit_install`] and [`crate::remove_mod`].
//!
//! The old copy of a replaced mod is moved to [`KEPT_MODS_DIR`], never into the staging folder:
//! staging is deleted on every exit path, so a crash, a failed rollback, or a failed recycle
//! would otherwise take the only old copy with it.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{InstallError, UnrestoredMod};
use crate::kept_copies::{remove_if_empty, write_record, INSTALLING_FILE};
use crate::load_order::utc_rfc3339_now;
use crate::recycle::move_to_recycle_bin;
use crate::{PlannedModInstall, INCOMING_DIR};

/// Folder under `FableExtMods/` holding old mod copies that could not go to the Recycle Bin.
///
/// Layout: `_kept_mods/<UTC time>-<pid>-<n>/<mod_id>/`. Starts with `_` so mod discovery ignores
/// it. Nothing in this crate ever deletes a copy from here; the player decides. Copies stranded by
/// a crash are listed by [`crate::interrupted_copies`].
pub const KEPT_MODS_DIR: &str = "_kept_mods";

/// Which folder move is being performed (lets tests fail one precisely).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveStep {
    /// Installed version out of the way.
    Backup,
    /// Staged version into its final folder.
    Place,
    /// Rollback: new version back out of its final folder.
    Unplace,
    /// Rollback: old version back into its final folder.
    Restore,
    /// Removed mod into [`KEPT_MODS_DIR`] because it could not be recycled.
    Keep,
}

/// Filesystem actions of an install. Crate-private on purpose: only unit tests can replace it.
pub(crate) trait FileOps {
    /// Renames `from` to `to` for `mod_id`.
    fn rename(&self, step: MoveStep, mod_id: &str, from: &Path, to: &Path) -> io::Result<()>;
    /// Sends `path` to the Recycle Bin.
    fn recycle(&self, mod_id: &str, path: &Path) -> Result<(), InstallError>;
}

/// The real filesystem.
pub(crate) struct RealOps;

impl FileOps for RealOps {
    fn rename(&self, _step: MoveStep, _mod_id: &str, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn recycle(&self, _mod_id: &str, path: &Path) -> Result<(), InstallError> {
        move_to_recycle_bin(path)
    }
}

/// What happened to an old copy that is not in the Recycle Bin.
#[derive(Debug)]
pub(crate) struct NotRecycled {
    /// Where the copy is now, if it still exists.
    pub(crate) kept_copy: Option<PathBuf>,
    /// Message for the player.
    pub(crate) warning: String,
}

/// `true` if anything is at `path`, including a dangling link.
pub(crate) fn occupied(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// One `_kept_mods/<id>/` folder. Dropping it removes the folder only when it holds no copy.
struct KeptDir {
    path: PathBuf,
    /// Held open while an install replaces mods; see [`crate::kept_copies`].
    record: Option<File>,
}

impl KeptDir {
    fn create(mods_dir: &Path) -> Result<Self, InstallError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "{}-{}-{}",
            utc_rfc3339_now().replace(':', "-"),
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let path = mods_dir.join(KEPT_MODS_DIR).join(name);
        fs::create_dir_all(&path).map_err(|e| InstallError::io(&path, e))?;
        Ok(Self { path, record: None })
    }

    /// A folder for the old copies of `mods`, recorded as an install in progress.
    fn for_install(mods_dir: &Path, mods: &[PlannedModInstall]) -> Result<Self, InstallError> {
        let mut kept = Self::create(mods_dir)?;
        let replaced = mods.iter().filter(|m| occupied(&m.target_dir));
        kept.record = Some(write_record(
            &kept.path,
            replaced.map(|m| m.manifest.mod_id.clone()),
        )?);
        Ok(kept)
    }

    /// Every new version is in place: copies that stay here are no longer needed by any mod.
    fn install_finished(&mut self) {
        self.remove_record();
    }

    fn remove_record(&mut self) {
        if let Some(file) = self.record.take() {
            drop(file); // Windows does not delete a file that is held open
            let _ = fs::remove_file(self.path.join(INSTALLING_FILE));
        }
    }

    fn holds_a_copy(&self) -> bool {
        fs::read_dir(&self.path).map_or(true, |mut entries| {
            entries.any(|e| e.map_or(true, |e| e.file_name() != INSTALLING_FILE))
        })
    }
}

impl Drop for KeptDir {
    fn drop(&mut self) {
        // A copy that is still here could not be put back, so its record stays with it.
        if !self.holds_a_copy() {
            self.remove_record();
        }
        remove_if_empty(&self.path);
    }
}

/// A folder swap that has been started and may need undoing.
struct Swap<'a> {
    item: &'a PlannedModInstall,
    backup: Option<PathBuf>,
    placed: bool,
}

/// Moves every staged mod into place, or none of them.
///
/// Returns, in `mods` order, what happened to each old copy that could not be recycled.
pub(crate) fn swap_all(
    mods_dir: &Path,
    mods: &[PlannedModInstall],
    ops: &dyn FileOps,
) -> Result<Vec<Option<NotRecycled>>, InstallError> {
    let mut kept = if mods.iter().any(|m| occupied(&m.target_dir)) {
        Some(KeptDir::for_install(mods_dir, mods)?)
    } else {
        None
    };

    let mut swaps: Vec<Swap<'_>> = Vec::with_capacity(mods.len());
    for item in mods {
        let mut swap = Swap {
            item,
            backup: None,
            placed: false,
        };
        let result = swap_one(&mut swap, kept.as_ref(), ops);
        swaps.push(swap);
        if let Err(cause) = result {
            return Err(roll_back(cause, &swaps, ops));
        }
    }

    // Every mod is in place, so from here on nothing may fail the install.
    if let Some(kept) = &mut kept {
        kept.install_finished();
    }
    Ok(swaps
        .iter()
        .map(|swap| {
            let backup = swap.backup.as_deref()?;
            let mod_id = &swap.item.manifest.mod_id;
            let err = ops.recycle(mod_id, backup).err()?;
            Some(not_recycled(mod_id, backup, &err))
        })
        .collect())
}

fn swap_one(
    swap: &mut Swap<'_>,
    kept: Option<&KeptDir>,
    ops: &dyn FileOps,
) -> Result<(), InstallError> {
    let item = swap.item;
    let mod_id = &item.manifest.mod_id;
    if let Some(kept) = kept.filter(|_| occupied(&item.target_dir)) {
        let backup = kept.path.join(mod_id);
        ops.rename(MoveStep::Backup, mod_id, &item.target_dir, &backup)
            .map_err(|e| InstallError::io(&item.target_dir, e))?;
        swap.backup = Some(backup);
    }
    ops.rename(MoveStep::Place, mod_id, &item.staged_dir, &item.target_dir)
        .map_err(|e| InstallError::io(&item.target_dir, e))?;
    swap.placed = true;
    Ok(())
}

/// Undoes `swaps` newest first and returns the error to report. Keeps going when one mod cannot
/// be restored so the others still are.
fn roll_back(cause: InstallError, swaps: &[Swap<'_>], ops: &dyn FileOps) -> InstallError {
    let mut unrestored = Vec::new();
    for swap in swaps.iter().rev() {
        let item = swap.item;
        let mod_id = &item.manifest.mod_id;
        let mut result = Ok(());
        if swap.placed {
            result = ops.rename(
                MoveStep::Unplace,
                mod_id,
                &item.target_dir,
                &item.staged_dir,
            );
        }
        if let (Ok(()), Some(backup)) = (&result, &swap.backup) {
            result = ops.rename(MoveStep::Restore, mod_id, backup, &item.target_dir);
        }
        if let Err(e) = result {
            unrestored.push(UnrestoredMod {
                mod_id: mod_id.clone(),
                target_dir: item.target_dir.clone(),
                old_copy: swap.backup.clone(),
                reason: e.to_string(),
            });
        }
    }
    if unrestored.is_empty() {
        cause
    } else {
        InstallError::RollbackIncomplete {
            cause: Box::new(cause),
            unrestored,
        }
    }
}

/// Takes `target_dir` out of `FableExtMods/`: to the Recycle Bin, else to [`KEPT_MODS_DIR`].
///
/// On error the mod is still installed.
pub(crate) fn take_out(
    mods_dir: &Path,
    mod_id: &str,
    target_dir: &Path,
    ops: &dyn FileOps,
) -> Result<Option<NotRecycled>, InstallError> {
    // Recycled from its real location so "Restore" in the Recycle Bin puts the mod back.
    let Err(err) = ops.recycle(mod_id, target_dir) else {
        return Ok(None);
    };
    if !occupied(target_dir) {
        return Ok(Some(not_recycled(mod_id, target_dir, &err)));
    }
    let kept = KeptDir::create(mods_dir)?;
    let copy = kept.path.join(mod_id);
    ops.rename(MoveStep::Keep, mod_id, target_dir, &copy)
        .map_err(|e| InstallError::io(target_dir, e))?;
    Ok(Some(not_recycled(mod_id, &copy, &err)))
}

fn not_recycled(mod_id: &str, copy: &Path, err: &InstallError) -> NotRecycled {
    if occupied(copy) {
        NotRecycled {
            kept_copy: Some(copy.to_path_buf()),
            warning: format!(
                "The old copy of '{mod_id}' could not go to the Recycle Bin, so it was kept at '{}'. Delete it yourself when you no longer need it. ({err})",
                copy.display()
            ),
        }
    } else {
        NotRecycled {
            kept_copy: None,
            warning: format!(
                "Windows did not confirm that the old copy of '{mod_id}' is in the Recycle Bin. Check there if you need it. ({err})"
            ),
        }
    }
}

/// Result of [`clean_incoming`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncomingCleanup {
    /// Staging entries deleted from `_incoming/`.
    pub removed: usize,
    /// Old mod copies found in a crashed install's staging folder, now under [`KEPT_MODS_DIR`].
    pub rescued: Vec<PathBuf>,
}

/// Deletes stale staging entries inside `FableExtMods/_incoming/`, skipping reparse points.
///
/// Earlier versions kept the replaced mod in `_incoming/<stage>/backup/` during an install, so
/// after a crash that can be the only copy left. Such copies are moved to [`KEPT_MODS_DIR`]
/// first, and an entry whose copies cannot be moved is left alone.
pub fn clean_incoming(mods_dir: &Path) -> Result<IncomingCleanup, InstallError> {
    let mut out = IncomingCleanup::default();
    let incoming = mods_dir.join(INCOMING_DIR);
    if !incoming.is_dir() || is_reparse(&incoming) {
        return Ok(out);
    }
    for entry in fs::read_dir(&incoming)
        .map_err(|e| InstallError::io(&incoming, e))?
        .flatten()
    {
        let path = entry.path();
        if is_reparse(&path) {
            continue;
        }
        let removed = if path.is_dir() {
            rescue_backups(mods_dir, &path, &mut out.rescued).is_ok()
                && fs::remove_dir_all(&path).is_ok()
        } else {
            fs::remove_file(&path).is_ok()
        };
        if removed {
            out.removed += 1;
        }
    }
    Ok(out)
}

fn rescue_backups(
    mods_dir: &Path,
    stage: &Path,
    rescued: &mut Vec<PathBuf>,
) -> Result<(), InstallError> {
    let backup_root = stage.join("backup");
    if !backup_root.is_dir() || is_reparse(&backup_root) {
        return Ok(());
    }
    let kept = KeptDir::create(mods_dir)?;
    for entry in fs::read_dir(&backup_root).map_err(|e| InstallError::io(&backup_root, e))? {
        let entry = entry.map_err(|e| InstallError::io(&backup_root, e))?;
        let from = entry.path();
        let to = kept.path.join(entry.file_name());
        fs::rename(&from, &to).map_err(|e| InstallError::io(&from, e))?;
        rescued.push(to);
    }
    Ok(())
}

/// `true` for symlinks, junctions, and other reparse points.
pub(crate) fn is_reparse(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        }
        #[cfg(not(windows))]
        {
            meta.file_type().is_symlink()
        }
    })
}

#[cfg(test)]
#[path = "transaction_tests.rs"]
mod tests;
