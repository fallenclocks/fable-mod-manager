//! The file swap behind FableExt installs: a journal, a rollback copy and an undo that can finish
//! after a crash.
//!
//! Everything lives in `FableExtMods/_fableext/`, on the same volume as the game, so each file is
//! put in place with a rename. The order keeps the game startable at every moment: FableExt's
//! loader (`version.dll`) is taken away first and put back last, so an interrupted swap leaves a
//! game that starts without mods, never one that loads half of two versions.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{is_loader_slot, is_runtime_target, CHAIN_DLL, LOADER, RECORD_FILE, STATE_DIR};
use crate::updater::sha256_file_hex;

const JOURNAL_SCHEMA: u32 = 1;
const PENDING_FILE: &str = "FableExtMods/_fableext/pending.json";
const PREVIOUS_FILE: &str = "FableExtMods/_fableext/previous.json";
const LOCK_FILE: &str = "FableExtMods/_fableext/lock";
const RUN_PREFIX: &str = "run-";
const REPARSE_POINT: u32 = 0x400;

/// Called before every change on disk; tests return an error to stop at that point.
pub(super) type StepHook<'a> = &'a mut dyn FnMut(&str) -> Result<(), String>;

/// One file to replace, add or take away. Paths are relative to the game folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Move {
    /// Where the file belongs.
    pub(super) target: String,
    /// The staged new file, or `None` when the target is only taken away.
    pub(super) source: Option<String>,
    /// Whether a file was at the target before.
    pub(super) had_old: bool,
}

/// What one swap does. Written before the first change and kept afterwards for "go back".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Journal {
    pub(super) schema: u32,
    /// Folder name under `_fableext/` that holds this run's files.
    pub(super) run: String,
    pub(super) from_version: Option<String>,
    pub(super) to_version: Option<String>,
    /// Folders that did not exist before, parents first.
    pub(super) created_dirs: Vec<String>,
    /// Extra copies of another mod's files: `(original, copy)`.
    pub(super) set_aside: Vec<(String, String)>,
    pub(super) moves: Vec<Move>,
}

impl Journal {
    pub(super) fn new(run: &str) -> Self {
        Self {
            schema: JOURNAL_SCHEMA,
            run: run.to_owned(),
            from_version: None,
            to_version: None,
            created_dirs: Vec::new(),
            set_aside: Vec::new(),
            moves: Vec::new(),
        }
    }

    /// Where the file that was at `target` is kept.
    pub(super) fn backup_rel(&self, target: &str) -> String {
        format!("{STATE_DIR}/{}/old/{target}", self.run)
    }

    /// The journal is read back from the game folder, so its paths are checked like any input.
    fn is_sane(&self) -> bool {
        let run_ok = |run: &str| {
            run.strip_prefix(RUN_PREFIX).is_some_and(|rest| {
                !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
            })
        };
        let inside_state = |rel: &str| {
            rel.strip_prefix(STATE_DIR)
                .and_then(|r| r.strip_prefix('/'))
                .is_some_and(|r| {
                    r.split('/')
                        .all(|s| !s.is_empty() && s != ".." && s != "." && !s.contains([':', '\\']))
                })
        };
        let target_ok = |rel: &str| {
            is_loader_slot(rel)
                || rel == CHAIN_DLL
                || rel == RECORD_FILE
                || is_runtime_target(rel)
        };
        self.schema == JOURNAL_SCHEMA
            && run_ok(&self.run)
            && self
                .moves
                .iter()
                .all(|m| target_ok(&m.target) && m.source.as_deref().is_none_or(inside_state))
            && self
                .set_aside
                .iter()
                .all(|(from, to)| is_loader_slot(from) && inside_state(to))
            && self.created_dirs.iter().all(|d| {
                d == "FableExtMods"
                    || d == STATE_DIR
                    || inside_state(d)
                    || matches!(
                        d.as_str(),
                        "FableExtMods/_bin" | "FableExtMods/_config" | "FableExtMods/licenses"
                    )
            })
    }
}

/// Keeps two manager windows from changing the same FableExt files at once.
#[derive(Debug)]
pub(super) struct OperationLock {
    file: Option<File>,
    root: PathBuf,
    /// Folders to remove again if they end up empty, parents first.
    pub(super) created: Vec<String>,
}

impl OperationLock {
    pub(super) fn take(root: &Path) -> Result<Self, String> {
        let mut lock = Self {
            file: None,
            root: root.to_path_buf(),
            created: Vec::new(),
        };
        for rel in ["FableExtMods", STATE_DIR] {
            if ensure_plain_dir(&root.join(rel))? {
                lock.created.push(rel.to_owned());
            }
        }
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(root.join(LOCK_FILE))
            .map_err(|e| {
                if is_in_use(&e) {
                    "Another window is already installing FableExt here. Wait for it to finish."
                        .to_owned()
                } else {
                    format!("Could not write to the game folder: {e}")
                }
            })?;
        lock.file = Some(file);
        Ok(lock)
    }
}

impl Drop for OperationLock {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(self.root.join(LOCK_FILE));
        }
        for rel in self.created.iter().rev() {
            // Only succeeds on an empty folder.
            let _ = fs::remove_dir(self.root.join(rel));
        }
    }
}

/// `true` when Windows refused because another program has the file open or loaded.
pub(super) fn is_in_use(err: &std::io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    const ERROR_USER_MAPPED_FILE: i32 = 1224;
    matches!(
        err.raw_os_error(),
        Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_USER_MAPPED_FILE)
    )
}

/// Creates `dir` if it is missing (returning `true`) and refuses links and files in its place.
fn ensure_plain_dir(dir: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_attributes() & REPARSE_POINT != 0 => Err(linked(dir)),
        Ok(meta) if meta.is_dir() => Ok(false),
        Ok(_) => Err(format!("Expected a folder but found a file: {}", dir.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => fs::create_dir(dir)
            .map(|()| true)
            .map_err(|e| format!("Could not create {}: {e}", dir.display())),
        Err(e) => Err(format!("Could not read {}: {e}", dir.display())),
    }
}

fn linked(path: &Path) -> String {
    format!(
        "{} is a link, so another program probably manages it. Update FableExt there instead.",
        path.display()
    )
}

/// Whether an ordinary file exists at `path`. Links and folders are refused.
pub(super) fn plain_file_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_attributes() & REPARSE_POINT != 0 => Err(linked(path)),
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(format!("Expected a file but found a folder: {}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Could not read {}: {e}", path.display())),
    }
}

/// Refuses a folder that is itself a link (or not a folder at all).
pub(super) fn require_plain_dir(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    if meta.file_attributes() & REPARSE_POINT != 0 {
        return Err(linked(path));
    }
    if !meta.is_dir() {
        return Err(format!("Expected a folder: {}", path.display()));
    }
    Ok(())
}

/// Renames a file, waiting briefly when antivirus software is still looking at it.
fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if tries < 5 && (is_in_use(&e) || e.kind() == ErrorKind::PermissionDenied) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(e) if is_in_use(&e) => {
                return Err(format!(
                    "{} is in use by another program. Close Fable and any tool that has it open.",
                    from.display()
                ))
            }
            Err(e) => return Err(format!("Could not move {}: {e}", from.display())),
        }
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    (|| {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })()
    .map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Could not write {}: {e}", path.display())
    })
}

fn read_journal(path: &Path) -> Result<Option<Journal>, String> {
    if !plain_file_exists(path)? {
        return Ok(None);
    }
    let raw = fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    serde_json::from_slice::<Journal>(&raw)
        .ok()
        .filter(Journal::is_sane)
        .map(Some)
        .ok_or_else(|| format!("{} is damaged.", path.display()))
}

/// Whether an earlier swap stopped half way.
pub(super) fn has_pending(root: &Path) -> bool {
    root.join(PENDING_FILE).is_file()
}

/// The last finished swap, if its record is readable.
pub(super) fn previous(root: &Path) -> Option<Journal> {
    read_journal(&root.join(PREVIOUS_FILE)).ok().flatten()
}

/// Working folder for one operation; removed on drop unless the journal took it over.
#[derive(Debug)]
pub(super) struct RunDir {
    pub(super) name: String,
    path: PathBuf,
    keep: bool,
}

impl RunDir {
    pub(super) fn create(root: &Path) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!("{RUN_PREFIX}{nanos:x}-{:x}", std::process::id());
        let path = root.join(STATE_DIR).join(&name);
        fs::create_dir(&path).map_err(|e| format!("Could not create a working folder: {e}"))?;
        Ok(Self {
            name,
            path,
            keep: false,
        })
    }

    /// Path of a staged file, relative to the game folder.
    pub(super) fn staged_rel(&self, rel: &str) -> String {
        format!("{STATE_DIR}/{}/new/{rel}", self.name)
    }

    pub(super) fn new_dir(&self) -> PathBuf {
        self.path.join("new")
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        if !self.keep {
            tidy_up(&self.path);
        }
    }
}

/// Deletes a working folder that is not needed any more. A virus scanner can hold a file in it for a
/// moment, so this tries again for a little while. What is still left goes with the next install.
fn tidy_up(dir: &Path) {
    for _ in 0..10 {
        if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Removes working folders left behind by a crash before anything was changed.
pub(super) fn remove_stale_runs(root: &Path) {
    if has_pending(root) {
        return;
    }
    let keep = match read_journal(&root.join(PREVIOUS_FILE)) {
        Ok(journal) => journal.map(|j| j.run),
        // An unreadable record may still point at the only rollback copy.
        Err(_) => return,
    };
    let Ok(entries) = fs::read_dir(root.join(STATE_DIR)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(RUN_PREFIX) && Some(&name) != keep.as_ref() {
            tidy_up(&entry.path());
        }
    }
}

/// Fills in the folders `journal` needs, parents first.
fn plan_dirs(root: &Path, journal: &mut Journal) -> Result<(), String> {
    let targets: Vec<&str> = journal
        .moves
        .iter()
        .map(|m| m.target.as_str())
        .chain(journal.set_aside.iter().map(|(_, to)| to.as_str()))
        .collect();
    let mut dirs = Vec::new();
    for target in targets {
        let mut end = 0;
        while let Some(next) = target[end..].find('/') {
            let dir = &target[..end + next];
            end += next + 1;
            match fs::symlink_metadata(root.join(dir)) {
                Ok(_) => require_plain_dir(&root.join(dir))?,
                Err(_) if dirs.iter().any(|d| d == dir) => {}
                Err(_) => dirs.push(dir.to_owned()),
            }
        }
    }
    journal.created_dirs.extend(dirs);
    Ok(())
}

/// Settings for [`run`].
pub(super) struct SwapOptions<'a> {
    /// Expected SHA-256 of files after they are in place, by target.
    pub(super) expected: &'a BTreeMap<String, String>,
    /// Leave the existing "go back" copy alone (used when the same version is reinstalled).
    pub(super) keep_previous: bool,
    /// Last look before the first change.
    pub(super) before_swap: &'a mut dyn FnMut() -> Result<(), String>,
    pub(super) hook: StepHook<'a>,
    /// Tests only: stop without undoing, as a power cut would.
    pub(super) crash_on_error: bool,
}

/// Carries out `journal`, or puts everything back and reports why it could not.
pub(super) fn run(
    root: &Path,
    lock: &OperationLock,
    mut run_dir: RunDir,
    mut journal: Journal,
    mut options: SwapOptions<'_>,
) -> Result<(), String> {
    for m in &mut journal.moves {
        m.had_old = plain_file_exists(&root.join(&m.target))?;
    }
    journal.moves.retain(|m| m.had_old || m.source.is_some());
    journal.created_dirs.clone_from(&lock.created);
    plan_dirs(root, &mut journal)?;

    (options.before_swap)()?;
    (options.hook)("write the journal")?;
    let bytes = serde_json::to_vec_pretty(&journal).map_err(|e| e.to_string())?;
    write_synced(&root.join(PENDING_FILE), &bytes)?;
    run_dir.keep = true;

    let old_previous = previous(root);
    match execute(root, &journal, &mut options) {
        Ok(()) => {
            // The swap is final from here on. What is left is tidying up.
            if options.keep_previous {
                tidy_up(&root.join(STATE_DIR).join(&journal.run));
            } else {
                tidy_up(&run_dir.new_dir());
                if let Some(old) = old_previous.filter(|old| old.run != journal.run) {
                    tidy_up(&root.join(STATE_DIR).join(&old.run));
                }
            }
            Ok(())
        }
        Err(err) if options.crash_on_error => Err(err),
        Err(err) => match undo(root, &journal) {
            Ok(()) => Err(format!("{err} Nothing was changed: the previous files are back.")),
            Err(undo_err) => Err(format!(
                "{err} Putting the previous files back also failed: {undo_err} They are safe in {}. Close Fable, then choose \"Put the previous files back\".",
                root.join(STATE_DIR).join(&journal.run).join("old").display()
            )),
        },
    }
}

fn execute(root: &Path, journal: &Journal, options: &mut SwapOptions<'_>) -> Result<(), String> {
    for dir in &journal.created_dirs {
        (options.hook)("create a folder")?;
        ensure_plain_dir(&root.join(dir))?;
    }
    for (from, to) in &journal.set_aside {
        (options.hook)("copy the other mod's file")?;
        fs::copy(root.join(from), root.join(to))
            .map_err(|e| format!("Could not keep a copy of {from}: {e}"))?;
    }

    let (loaders, others): (Vec<&Move>, Vec<&Move>) =
        journal.moves.iter().partition(|m| is_loader_slot(&m.target));
    for m in &loaders {
        take_old(root, journal, m, options.hook)?;
    }
    for m in &others {
        take_old(root, journal, m, options.hook)?;
        place_new(root, m, options.hook)?;
    }
    for m in &loaders {
        place_new(root, m, options.hook)?;
    }

    (options.hook)("check the installed files")?;
    for (target, hash) in options.expected {
        let actual = sha256_file_hex(&root.join(target)).map_err(|e| {
            format!("{target} disappeared right after it was installed ({e}). Antivirus software may have removed it.")
        })?;
        if &actual != hash {
            return Err(format!(
                "{target} changed right after it was installed. Antivirus software may have altered it."
            ));
        }
    }

    (options.hook)("finish")?;
    let pending = root.join(PENDING_FILE);
    if options.keep_previous {
        fs::remove_file(&pending).map_err(|e| format!("Could not finish the install: {e}"))
    } else {
        rename(&pending, &root.join(PREVIOUS_FILE))
    }
}

fn take_old(root: &Path, journal: &Journal, m: &Move, hook: StepHook<'_>) -> Result<(), String> {
    if !m.had_old {
        return Ok(());
    }
    hook(&format!("take away {}", m.target))?;
    let backup = root.join(journal.backup_rel(&m.target));
    if let Some(parent) = backup.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Could not make a rollback copy: {e}"))?;
    }
    rename(&root.join(&m.target), &backup)
}

fn place_new(root: &Path, m: &Move, hook: StepHook<'_>) -> Result<(), String> {
    let Some(source) = &m.source else {
        return Ok(());
    };
    hook(&format!("put {} in place", m.target))?;
    let target = root.join(&m.target);
    if plain_file_exists(&target)? {
        return Err(format!("{} appeared during the install.", target.display()));
    }
    rename(&root.join(source), &target)
}

/// Puts back everything `journal` changed, working only from what is on disk, so it can be run
/// again after a crash at any point (including a crash during an earlier undo).
fn undo(root: &Path, journal: &Journal) -> Result<(), String> {
    let take_new = |m: &Move| -> Result<(), String> {
        let Some(source) = &m.source else {
            return Ok(());
        };
        let (source, target) = (root.join(source), root.join(&m.target));
        // A missing staged file only means "was placed" once the old file is in the backup.
        let old_moved = !m.had_old || root.join(journal.backup_rel(&m.target)).is_file();
        if !source.exists() && target.is_file() && old_moved {
            rename(&target, &source)?;
        }
        Ok(())
    };
    let restore_old = |m: &Move| -> Result<(), String> {
        let (backup, target) = (root.join(journal.backup_rel(&m.target)), root.join(&m.target));
        if m.had_old && backup.is_file() {
            if target.exists() {
                return Err(format!("{} is in the way.", target.display()));
            }
            rename(&backup, &target)?;
        }
        Ok(())
    };

    let (loaders, others): (Vec<&Move>, Vec<&Move>) =
        journal.moves.iter().partition(|m| is_loader_slot(&m.target));
    for m in &loaders {
        take_new(m)?;
    }
    for m in others.iter().rev() {
        take_new(m)?;
        restore_old(m)?;
    }
    for m in &loaders {
        restore_old(m)?;
    }

    for (_, copy) in &journal.set_aside {
        let _ = fs::remove_file(root.join(copy));
    }
    fs::remove_file(root.join(PENDING_FILE))
        .map_err(|e| format!("Could not clear the install journal: {e}."))?;
    tidy_up(&root.join(STATE_DIR).join(&journal.run));
    for dir in journal.created_dirs.iter().rev() {
        let _ = fs::remove_dir(root.join(dir));
    }
    Ok(())
}

/// Finishes undoing a swap that a crash or power cut interrupted. Returns `false` when there was
/// nothing to do.
pub(super) fn recover(root: &Path, lock: &mut OperationLock) -> Result<bool, String> {
    let Some(journal) = read_journal(&root.join(PENDING_FILE))? else {
        return Ok(false);
    };
    undo(root, &journal)?;
    for dir in ["FableExtMods", STATE_DIR] {
        if journal.created_dirs.iter().any(|d| d == dir) && !lock.created.iter().any(|d| d == dir) {
            lock.created.push(dir.to_owned());
        }
    }
    Ok(true)
}

/// The loader file kept by `journal`, preferring the active one.
pub(super) fn kept_loader(root: &Path, journal: &Journal) -> Option<String> {
    let mut slots: Vec<&Move> = journal
        .moves
        .iter()
        .filter(|m| m.had_old && is_loader_slot(&m.target))
        .collect();
    slots.sort_by_key(|m| m.target != LOADER);
    slots
        .into_iter()
        .map(|m| journal.backup_rel(&m.target))
        .find(|rel| super::is_fableext_loader(&root.join(rel)).unwrap_or(false))
}
