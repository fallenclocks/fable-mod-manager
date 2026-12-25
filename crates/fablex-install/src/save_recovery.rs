//! Finishing or undoing a save restore that was cut short by a crash or a power loss.
//!
//! A restore keeps a small record in `_save_backups/` from before its first change until its
//! working folders are gone. Each line is written and synced before the step it announces, so a
//! record that is still there says exactly how far the restore can have come. What happened to
//! each file is then read from the disk: a file is in `new/`, `old/` or its real place, and every
//! change is one rename.
//!
//! Rules this module keeps:
//! - A file that something else changed since is left alone.
//! - Nothing outside the restore's own working folders is ever deleted, apart from empty folders
//!   the restore made.
//! - Recovery can itself be interrupted at any point and started again.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::archive::validate_entry_path;
use crate::save_backups::{
    check_save_folder, check_target, describe, modified_ms, SaveArea, MOD_SAVE_DATA_REL_DIR,
    SAVE_BACKUPS_REL_DIR,
};
use crate::state::is_game_running;

const RECORD_PREFIX: &str = ".fmm-restore-";
const RECORD_SUFFIX: &str = ".jsonl";
const RECORD_VERSION: u32 = 1;
const MAX_RECORD_BYTES: u64 = 64 * 1024 * 1024;
const NAMES_SHOWN: usize = 5;

/// Marks a point where the process may die. Tests stop there.
pub(crate) fn step() {
    #[cfg(test)]
    tests::step();
}

/// One line of the record.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
enum Line {
    /// Unpacking into the working folders. No save was touched.
    Start {
        schema_version: u32,
        mod_data: bool,
        game_saves: Option<PathBuf>,
    },
    /// Files are being swapped in.
    Swap(Swap),
    /// Every file is back where it was. Only the working folders are left to delete.
    Undone,
    /// The player was told how it ended. Only working folders that could not be deleted are left.
    CleanUp,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Swap {
    /// File name of the safety snapshot in `_save_backups/`.
    safety: Option<String>,
    files: Vec<SwapFile>,
    /// Folders that do not exist yet, relative to the save folder, outermost first.
    new_dirs: Vec<(SaveArea, String)>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SwapFile {
    area: SaveArea,
    path: String,
    /// Whether a file was there before.
    replaces: bool,
    /// Size and date of the restored file, to recognize it later.
    size_bytes: u64,
    modified_ms: Option<u64>,
}

impl SwapFile {
    fn is_restored_file(&self, meta: &Metadata) -> bool {
        meta.len() == self.size_bytes && modified_ms(meta) == self.modified_ms
    }
}

/// One save folder and the working folder beside it.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    pub(crate) area: SaveArea,
    pub(crate) root: PathBuf,
    pub(crate) work: PathBuf,
}

/// Working folder of the restore called `id` for each kind of save data.
pub(crate) fn places(
    mods_dir: &Path,
    id: &str,
    mod_data: bool,
    game_saves: Option<&Path>,
) -> Vec<Place> {
    let name = format!("_fmm_restore-{id}");
    let mut places = Vec::new();
    if mod_data {
        places.push(Place {
            area: SaveArea::ModData,
            root: mods_dir.join(MOD_SAVE_DATA_REL_DIR),
            work: mods_dir.join(&name),
        });
    }
    if let Some(folder) = game_saves {
        places.push(Place {
            area: SaveArea::GameSaves,
            root: folder.to_path_buf(),
            work: folder.parent().unwrap_or(folder).join(&name),
        });
    }
    places
}

fn place(places: &[Place], area: SaveArea) -> Option<&Place> {
    places.iter().find(|p| p.area == area)
}

/// The record of a restore that is running now. It stays open, so no other window takes the
/// restore for an interrupted one; Windows closes it when the process dies.
#[derive(Debug)]
pub(crate) struct Record {
    path: PathBuf,
    file: File,
}

fn exclusive() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options
}

impl Record {
    pub(crate) fn start(
        mods_dir: &Path,
        id: &str,
        mod_data: bool,
        game_saves: Option<&Path>,
    ) -> io::Result<Self> {
        let dir = mods_dir.join(SAVE_BACKUPS_REL_DIR);
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{RECORD_PREFIX}{id}{RECORD_SUFFIX}"));
        let file = exclusive().create_new(true).open(&path)?;
        step();
        let mut record = Self { path, file };
        let line = Line::Start {
            schema_version: RECORD_VERSION,
            mod_data,
            game_saves: game_saves.map(Path::to_path_buf),
        };
        if let Err(e) = record.write(&line) {
            record.remove();
            return Err(e);
        }
        Ok(record)
    }

    fn write(&mut self, line: &Line) -> io::Result<()> {
        let mut bytes = serde_json::to_vec(line)?;
        bytes.push(b'\n');
        self.file.write_all(&bytes)?;
        self.file.sync_all()?;
        step();
        Ok(())
    }

    /// Announces the swap. `files` are the unpacked files, still in `new/`.
    pub(crate) fn begin_swap(
        &mut self,
        places: &[Place],
        files: &[(SaveArea, &str)],
        safety: Option<&Path>,
    ) -> Result<SwapPlan, String> {
        let mut swap = Swap {
            safety: safety
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned()),
            ..Swap::default()
        };
        for &(area, path) in files {
            let Some(place) = place(places, area) else {
                continue;
            };
            let staged = place.work.join("new").join(path);
            let meta = fs::symlink_metadata(&staged)
                .map_err(|e| format!("Could not read '{}': {}.", staged.display(), describe(&e)))?;
            swap.files.push(SwapFile {
                area,
                path: path.to_owned(),
                replaces: check_target(&place.root, path)?.is_some(),
                size_bytes: meta.len(),
                modified_ms: modified_ms(&meta),
            });
            let mut dir = String::new();
            for segment in path.split('/') {
                if !place.root.join(&dir).exists() && !swap.new_dirs.contains(&(area, dir.clone())) {
                    swap.new_dirs.push((area, dir.clone()));
                }
                if !dir.is_empty() {
                    dir.push('/');
                }
                dir.push_str(segment);
            }
        }
        let line = Line::Swap(swap);
        self.write(&line)
            .map_err(|e| format!("Could not keep a record of the restore: {}.", describe(&e)))?;
        let Line::Swap(swap) = line else {
            unreachable!("built above")
        };
        Ok(SwapPlan(swap))
    }

    fn remove(self) {
        drop(self.file);
        let _ = fs::remove_file(&self.path);
        step();
    }

    /// Deletes the working folders and then the record. Call only when each file is in its final
    /// place. What can't be deleted now is tried again when the library is next opened.
    pub(crate) fn clean_up(mut self, places: &[Place]) {
        #[cfg(test)]
        for place in places {
            tests::delete_one_by_one(&place.work);
        }
        for place in places {
            let _ = fs::remove_dir_all(&place.work);
            step();
        }
        if places.iter().any(|p| fs::symlink_metadata(&p.work).is_ok())
            && self.write(&Line::CleanUp).is_ok()
        {
            return;
        }
        self.remove();
    }

    /// Puts every file back and returns what could not be, by name and reason. The record and the
    /// working folders are gone afterwards unless something is left in them that is needed.
    pub(crate) fn undo(mut self, places: &[Place], plan: &SwapPlan) -> UndoReport {
        let report = undo_files(places, &plan.0, false);
        if report.stuck.is_empty() && self.write(&Line::Undone).is_ok() {
            self.clean_up(places);
        }
        report
    }
}

/// What a running restore is about to swap in.
#[derive(Debug)]
pub(crate) struct SwapPlan(Swap);

#[derive(Debug, Default)]
pub(crate) struct UndoReport {
    /// Files that could not be put back, with the reason.
    pub(crate) stuck: Vec<String>,
    /// Files that were left alone because something changed them since.
    pub(crate) changed: Vec<String>,
}

fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// One rename, creating the folder it goes to.
pub(crate) fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)?;
    step();
    Ok(())
}

/// Puts one file back. Returns `false` when it was left alone because it changed since.
fn undo_file(place: &Place, file: &SwapFile, already_undone: bool) -> Result<bool, String> {
    let target = place.root.join(&file.path);
    let staged = place.work.join("new").join(&file.path);
    let kept = place.work.join("old").join(&file.path);
    let plain = |e: io::Error| describe(&e);
    let is_staged = metadata(&staged).map_err(plain)?.is_some();
    let is_kept = metadata(&kept).map_err(plain)?.is_some();
    if !is_kept && (is_staged || already_undone) {
        return Ok(true);
    }
    let current = check_target(&place.root, &file.path)?;
    if !is_kept && file.replaces {
        // The working folder was tampered with. The safety snapshot has the only copy.
        return Ok(current.is_some_and(|meta| !file.is_restored_file(&meta)));
    }
    match current {
        Some(meta) if !is_staged && file.is_restored_file(&meta) => {
            move_file(&target, &staged).map_err(plain)?;
        }
        Some(_) => return Ok(false),
        None => {}
    }
    if is_kept {
        move_file(&kept, &target).map_err(plain)?;
    }
    Ok(true)
}

fn undo_files(places: &[Place], swap: &Swap, already_undone: bool) -> UndoReport {
    let mut report = UndoReport::default();
    for file in swap.files.iter().rev() {
        let Some(place) = place(places, file.area) else {
            continue;
        };
        let target = place.root.join(&file.path);
        match undo_file(place, file, already_undone) {
            Ok(true) => {}
            Ok(false) => report.changed.push(target.display().to_string()),
            Err(why) => report.stuck.push(format!("{} ({why})", target.display())),
        }
    }
    for (area, dir) in swap.new_dirs.iter().rev() {
        if let Some(place) = place(places, *area) {
            // Refuses a folder that has anything in it.
            let _ = fs::remove_dir(place.root.join(dir));
        }
    }
    report
}

/// How an interrupted restore ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryResult {
    /// It had not changed any save yet.
    NothingChanged,
    /// The saves from before the restore are back.
    PutBack,
    /// Every file had been restored already.
    Finished,
}

/// An interrupted restore that was dealt with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredRestore {
    /// How it ended.
    pub result: RecoveryResult,
    /// Backup of the files the restore replaced, when it made one that is still there.
    pub safety_snapshot: Option<PathBuf>,
    /// Files that were left alone because something changed them after the interruption.
    pub changed_since: Vec<String>,
}

impl RecoveredRestore {
    /// What happened, in plain sentences.
    #[must_use]
    pub fn message(&self) -> String {
        let mut text = match self.result {
            RecoveryResult::NothingChanged => {
                "Restoring your saves was interrupted before anything was changed. Your saves are \
                 as they were. You can restore the backup again."
            }
            RecoveryResult::PutBack => {
                "Restoring your saves was interrupted partway, so the saves you had before it were \
                 put back. You can restore the backup again."
            }
            RecoveryResult::Finished => {
                "The app closed while it was restoring your saves. Every file had been restored."
            }
        }
        .to_owned();
        if !self.changed_since.is_empty() && self.result == RecoveryResult::PutBack {
            let shown: Vec<&str> = self
                .changed_since
                .iter()
                .take(NAMES_SHOWN)
                .map(String::as_str)
                .collect();
            text.push_str(&format!(
                " Changed since then, so left as they are now: {}",
                shown.join(", ")
            ));
            match self.changed_since.len() - shown.len() {
                0 => text.push('.'),
                more => text.push_str(&format!(" and {more} more.")),
            }
        }
        if let Some(name) = self.safety_snapshot.as_deref().and_then(Path::file_name) {
            text.push_str(&format!(
                " The saves from before the restore are also in the backup {}.",
                name.to_string_lossy()
            ));
        }
        text
    }
}

fn record_files(mods_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = fs::read_dir(mods_dir.join(SAVE_BACKUPS_REL_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_prefix(RECORD_PREFIX)?.strip_suffix(RECORD_SUFFIX)?;
            Some((id.to_owned(), entry.path()))
        })
        .collect();
    found.sort();
    found
}

/// Whether an interrupted restore is waiting. Looks at file names only, so a restore running in
/// another window counts too.
#[must_use]
pub fn has_interrupted_restore(mods_dir: &Path) -> bool {
    !record_files(mods_dir).is_empty()
}

/// Finishes or undoes every interrupted restore of this library. An error is a plain sentence, and
/// means that the restore is still waiting and nothing of it was lost.
///
/// Restores that another window is running are skipped.
#[must_use]
pub fn recover_interrupted_restores(mods_dir: &Path) -> Vec<Result<RecoveredRestore, String>> {
    record_files(mods_dir)
        .into_iter()
        .filter_map(|(id, path)| recover(mods_dir, &id, &path).transpose())
        .collect()
}

fn recover(mods_dir: &Path, id: &str, path: &Path) -> Result<Option<RecoveredRestore>, String> {
    // Held by the window that is restoring.
    let Ok(file) = exclusive().open(path) else {
        return Ok(None);
    };
    let mut record = Record {
        path: path.to_path_buf(),
        file,
    };
    if is_game_running(mods_dir) {
        return Err(
            "Restoring your saves was interrupted. Close Fable, and the app will put things right."
                .to_owned(),
        );
    }
    let cannot = |why: &str| {
        format!(
            "Restoring your saves was interrupted, and the app could not put things right: {why}. \
             Its record is '{}'.",
            path.display()
        )
    };
    let mut raw = String::new();
    (&record.file)
        .take(MAX_RECORD_BYTES)
        .read_to_string(&mut raw)
        .map_err(|e| cannot(&describe(&e)))?;

    // The last line can be cut off: then its step was never started.
    let mut lines = raw
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .map(serde_json::from_str::<Line>);
    let (mod_data, game_saves) = match lines.next() {
        None => {
            // Not even the first line was finished, so nothing else was started.
            record.remove();
            return Ok(Some(RecoveredRestore {
                result: RecoveryResult::NothingChanged,
                safety_snapshot: None,
                changed_since: Vec::new(),
            }));
        }
        Some(Ok(Line::Start {
            schema_version: RECORD_VERSION,
            mod_data,
            game_saves,
        })) => (mod_data, game_saves),
        Some(_) => return Err(cannot("it was made by another version of this app or is damaged")),
    };
    // The record is only a file in the library, so it gets no more trust than a snapshot.
    if let Some(folder) = &game_saves {
        check_save_folder(mods_dir, folder)
            .map_err(|e| cannot(e.trim_end_matches('.')))?;
    }
    let places = places(mods_dir, id, mod_data, game_saves.as_deref());
    for place in &places {
        let linked = metadata(&place.work)
            .map_err(|e| cannot(&describe(&e)))?
            .is_some_and(|meta| !meta.is_dir());
        if linked {
            return Err(cannot(&format!("'{}' is not a folder", place.work.display())));
        }
    }

    let (mut swap, mut undone, mut clean_only) = (None, false, false);
    for line in lines {
        match line.map_err(|_| cannot("its record is damaged"))? {
            Line::Start { .. } => return Err(cannot("its record is damaged")),
            Line::Swap(it) => swap = Some(it),
            Line::Undone => undone = true,
            Line::CleanUp => clean_only = true,
        }
    }
    if clean_only {
        record.clean_up(&places);
        return Ok(None);
    }
    let Some(swap) = swap else {
        record.clean_up(&places);
        return Ok(Some(RecoveredRestore {
            result: RecoveryResult::NothingChanged,
            safety_snapshot: None,
            changed_since: Vec::new(),
        }));
    };
    let paths = swap.files.iter().map(|f| &f.path);
    for path in paths.chain(swap.new_dirs.iter().map(|(_, dir)| dir).filter(|d| !d.is_empty())) {
        validate_entry_path(path).map_err(|_| cannot("its record is damaged"))?;
    }
    let safety_snapshot = swap
        .safety
        .as_deref()
        .and_then(|name| Path::new(name).file_name())
        .map(|name| mods_dir.join(SAVE_BACKUPS_REL_DIR).join(name))
        .filter(|path| path.is_file());

    let mut left = 0;
    for file in &swap.files {
        if let Some(place) = place(&places, file.area) {
            let staged = metadata(&place.work.join("new").join(&file.path));
            left += usize::from(staged.map_err(|e| cannot(&describe(&e)))?.is_some());
        }
    }
    if left == 0 && !undone {
        record.clean_up(&places);
        return Ok(Some(RecoveredRestore {
            result: RecoveryResult::Finished,
            safety_snapshot,
            changed_since: Vec::new(),
        }));
    }

    let report = undo_files(&places, &swap, undone);
    if !report.stuck.is_empty() {
        let copies = safety_snapshot
            .map_or_else(String::new, |p| format!(" They are also in the backup '{}'.", p.display()));
        return Err(format!(
            "Restoring your saves was interrupted, and these files could not be put back yet: {}. \
             The app tries again the next time it opens.{copies}",
            report.stuck.join(", ")
        ));
    }
    if !undone {
        record
            .write(&Line::Undone)
            .map_err(|e| cannot(&describe(&e)))?;
    }
    if report.changed.is_empty() || safety_snapshot.is_some() {
        record.clean_up(&places);
    }
    Ok(Some(RecoveredRestore {
        result: RecoveryResult::PutBack,
        safety_snapshot,
        changed_since: report.changed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_backups::tests::{setup, Setup};
    use crate::save_backups::{
        create_save_snapshot, list_save_snapshots, restore_save_snapshot, SnapshotKind,
    };
    use std::cell::Cell;
    use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

    thread_local! {
        /// Steps left before this thread stops as if the process had died.
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
        static ABORT: Cell<bool> = const { Cell::new(false) };
    }

    struct Killed;

    pub(super) fn step() {
        match LEFT.get() {
            Some(0) if ABORT.get() => std::process::abort(),
            Some(0) => {
                LEFT.set(None);
                resume_unwind(Box::new(Killed));
            }
            Some(n) => LEFT.set(Some(n - 1)),
            None => {}
        }
    }

    /// Stretches out what `remove_dir_all` does, so a test can stop halfway.
    pub(super) fn delete_one_by_one(dir: &Path) {
        if LEFT.get().is_none() {
            return;
        }
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                delete_one_by_one(&entry.path());
            } else {
                let _ = fs::remove_file(entry.path());
                step();
            }
        }
        let _ = fs::remove_dir(dir);
        step();
    }

    /// Runs `work` and stops it after `steps` steps. `None` means that it was stopped.
    fn killed_after<T>(steps: usize, work: impl FnOnce() -> T) -> Option<T> {
        LEFT.set(Some(steps));
        let result = catch_unwind(AssertUnwindSafe(work));
        LEFT.set(None);
        match result {
            Ok(value) => Some(value),
            Err(payload) if payload.is::<Killed>() => None,
            Err(payload) => resume_unwind(payload),
        }
    }

    type Contents = Vec<(String, Vec<u8>)>;

    fn contents(dir: &Path) -> Contents {
        fn walk(root: &Path, dir: &Path, out: &mut Contents) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    out.push((format!("{name}/"), Vec::new()));
                    walk(root, &path, out);
                } else {
                    out.push((name, fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    fn both(s: &Setup) -> (Contents, Contents) {
        (contents(&s.vault), contents(&s.saves))
    }

    /// A library whose current saves differ from the returned backup in every way: files that are
    /// replaced, files and folders the restore creates, and a newer file it must not touch.
    fn half_different() -> (Setup, PathBuf) {
        let s = setup();
        fs::write(s.vault.join("slot.fxcs"), b"mod-old").unwrap();
        fs::create_dir_all(s.saves.join("gone/deep")).unwrap();
        for name in ["a.sav", "gone/deep/b.sav", "c.sav"] {
            fs::write(s.saves.join(name), format!("old {name}")).unwrap();
        }
        let snap = create_save_snapshot(&s.mods, "x", Some(&s.saves)).unwrap();
        fs::write(s.vault.join("slot.fxcs"), b"mod-current").unwrap();
        fs::remove_dir_all(s.saves.join("gone")).unwrap();
        fs::write(s.saves.join("a.sav"), b"current a, longer").unwrap();
        fs::write(s.saves.join("c.sav"), b"current c, longer").unwrap();
        fs::write(s.saves.join("newer.sav"), b"keep").unwrap();
        (s, snap.path)
    }

    fn recover_one(s: &Setup) -> Option<RecoveredRestore> {
        let mut all = recover_interrupted_restores(&s.mods);
        assert!(all.len() <= 1);
        all.pop().map(Result::unwrap)
    }

    /// Checks that the saves are all from before or all from the backup, and match what was said.
    fn assert_whole(
        s: &Setup,
        before: &(Contents, Contents),
        after: &(Contents, Contents),
        said: Option<&RecoveredRestore>,
        at: &str,
    ) -> bool {
        s.assert_no_leftovers();
        let now = both(s);
        let restored = &now == after;
        assert!(restored || &now == before, "mixed saves after {at}: {now:?}");
        if let Some(said) = said {
            assert_eq!(said.result == RecoveryResult::Finished, restored, "{at}");
            assert!(said.changed_since.is_empty(), "{at}");
            assert!(said.message().contains("interrupted") || restored);
        }
        restored
    }

    fn expected() -> ((Contents, Contents), (Contents, Contents), usize) {
        let (s, snapshot) = half_different();
        let before = both(&s);
        LEFT.set(Some(usize::MAX));
        restore_save_snapshot(&s.request(&snapshot)).unwrap();
        let steps = usize::MAX - LEFT.replace(None).unwrap();
        (before, both(&s), steps)
    }

    #[test]
    fn a_restore_killed_at_any_step_ends_whole_at_the_next_start() {
        let (before, after, steps) = expected();
        assert!(steps > 20, "{steps}");
        let mut seen = [0, 0];
        for stop in 0..steps {
            let (s, snapshot) = half_different();
            let run = killed_after(stop, || restore_save_snapshot(&s.request(&snapshot)));
            assert!(run.is_none(), "step {stop} was never reached");
            let said = recover_one(&s);
            let restored = assert_whole(&s, &before, &after, said.as_ref(), &format!("step {stop}"));
            seen[usize::from(restored)] += 1;
            // Said once, and the app works as usual afterwards.
            assert_eq!(recover_one(&s), None);
            restore_save_snapshot(&s.request(&snapshot)).unwrap();
            assert_eq!(both(&s), after);
        }
        assert!(seen[0] > 5 && seen[1] > 2, "{seen:?}");
    }

    #[test]
    fn recovery_killed_at_any_step_is_finished_by_the_next_one() {
        const THREADS: usize = 8;
        let (before, after, steps) = expected();
        let run = &|first: usize| {
            for stop in (first..steps).step_by(THREADS) {
                for again in 0.. {
                    let (s, snapshot) = half_different();
                    let _ = killed_after(stop, || restore_save_snapshot(&s.request(&snapshot)));
                    let ended = killed_after(again, || recover_one(&s));
                    let said = recover_one(&s);
                    let at = format!("steps {stop} and {again}");
                    assert_whole(&s, &before, &after, said.as_ref(), &at);
                    if ended.is_some() {
                        break;
                    }
                }
            }
        };
        std::thread::scope(|scope| {
            for first in 0..THREADS {
                scope.spawn(move || run(first));
            }
        });
    }

    const CHILD_DIR: &str = "FMM_TEST_RESTORE_CHILD";

    /// Not a test by itself: the process that the next test kills.
    #[test]
    fn restore_child_process() {
        let Ok(task) = std::env::var(CHILD_DIR) else {
            return;
        };
        let mut parts = task.split('|');
        let (stop, mods, saves, snapshot) = (
            parts.next().unwrap().parse().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        ABORT.set(true);
        LEFT.set(Some(stop));
        let _ = restore_save_snapshot(&crate::save_backups::RestoreRequest {
            mods_dir: mods.into(),
            snapshot: snapshot.into(),
            mod_data: true,
            game_saves: Some(saves.into()),
        });
    }

    #[test]
    fn a_restore_whose_process_really_dies_ends_whole() {
        let (before, after, steps) = expected();
        for stop in 0..steps {
            let (s, snapshot) = half_different();
            let task = format!(
                "{stop}|{}|{}|{}",
                s.mods.display(),
                s.saves.display(),
                snapshot.display()
            );
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "save_recovery::tests::restore_child_process"])
                .env(CHILD_DIR, task)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(!status.success(), "step {stop} did not kill the process");
            let said = recover_one(&s);
            assert_whole(&s, &before, &after, said.as_ref(), &format!("step {stop}"));
        }
    }

    /// Stops a restore right after the first `files` files were swapped in.
    fn stopped_in_swap(files: usize) -> (Setup, PathBuf, usize) {
        let (_, _, steps) = expected();
        for stop in 0..steps {
            let (s, snapshot) = half_different();
            let _ = killed_after(stop, || restore_save_snapshot(&s.request(&snapshot)));
            let restored = ["a.sav", "gone/deep/b.sav", "c.sav"]
                .iter()
                .filter(|n| fs::read(s.saves.join(n)).is_ok_and(|b| b.starts_with(b"old")))
                .count();
            if restored == files {
                return (s, snapshot, stop);
            }
        }
        panic!("never stopped after {files} files");
    }

    #[test]
    fn saves_written_after_the_crash_are_kept() {
        let (s, _, _) = stopped_in_swap(1);
        // The player started the game without this app, and it saved over the restored file.
        fs::write(s.saves.join("a.sav"), b"played on for an hour").unwrap();
        let said = recover_one(&s).unwrap();
        assert_eq!(said.result, RecoveryResult::PutBack);
        assert_eq!(said.changed_since, [s.saves.join("a.sav").display().to_string()]);
        assert!(said.message().contains("a.sav") && said.message().contains("before-restore"));
        assert_eq!(fs::read(s.saves.join("a.sav")).unwrap(), b"played on for an hour");
        assert_eq!(fs::read(s.saves.join("c.sav")).unwrap(), b"current c, longer");
        assert_eq!(fs::read(s.vault.join("slot.fxcs")).unwrap(), b"mod-current");
        s.assert_no_leftovers();
    }

    #[test]
    fn the_only_old_copy_is_never_deleted() {
        let (s, _, _) = stopped_in_swap(1);
        fs::write(s.saves.join("a.sav"), b"played on for an hour").unwrap();
        for snap in list_save_snapshots(&s.mods) {
            if snap.kind == SnapshotKind::BeforeRestore {
                fs::remove_file(snap.path).unwrap();
            }
        }
        for _ in 0..2 {
            let said = recover_one(&s).unwrap();
            assert_eq!(said.changed_since.len(), 1);
            assert_eq!(said.safety_snapshot, None);
            let kept = fs::read_dir(s.saves.parent().unwrap())
                .unwrap()
                .flatten()
                .map(|e| e.path().join("old/a.sav"))
                .find(|p| p.is_file())
                .unwrap();
            assert_eq!(fs::read(kept).unwrap(), b"current a, longer");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_is_named_and_tried_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let (s, _, _) = stopped_in_swap(1);
        let held = File::options()
            .read(true)
            .share_mode(1)
            .open(s.saves.join("a.sav"))
            .unwrap();
        let err = recover_interrupted_restores(&s.mods).remove(0).unwrap_err();
        assert!(err.contains("a.sav") && err.contains("tries again"), "{err}");
        assert!(has_interrupted_restore(&s.mods));
        drop(held);
        assert_eq!(recover_one(&s).unwrap().result, RecoveryResult::PutBack);
        assert_eq!(fs::read(s.saves.join("a.sav")).unwrap(), b"current a, longer");
        s.assert_no_leftovers();
    }

    #[cfg(windows)]
    #[test]
    fn a_restore_that_is_running_is_left_alone() {
        let s = setup();
        let record = Record::start(&s.mods, "1", true, None).unwrap();
        assert!(has_interrupted_restore(&s.mods));
        assert!(recover_interrupted_restores(&s.mods).is_empty());
        record.remove();
        assert!(!has_interrupted_restore(&s.mods));
    }

    #[cfg(windows)]
    #[test]
    fn recovery_waits_until_the_game_is_closed() {
        use std::os::windows::fs::OpenOptionsExt;
        let (s, _, _) = stopped_in_swap(1);
        let now = both(&s);
        let exe = s.mods.parent().unwrap().join("Fable.exe");
        fs::write(&exe, b"MZ").unwrap();
        let game = File::options().read(true).share_mode(1).open(&exe).unwrap();
        let err = recover_interrupted_restores(&s.mods).remove(0).unwrap_err();
        assert!(err.contains("Close Fable"), "{err}");
        assert_eq!(both(&s), now);
        drop(game);
        assert_eq!(recover_one(&s).unwrap().result, RecoveryResult::PutBack);
    }

    #[test]
    fn altered_records_change_nothing_outside_the_restore() {
        let s = setup();
        fs::write(s.saves.join("a.sav"), b"mine").unwrap();
        let outside = s.saves.parent().unwrap().join("outside.txt");
        fs::write(&outside, b"mine").unwrap();
        let dir = s.mods.join(SAVE_BACKUPS_REL_DIR);
        fs::create_dir_all(&dir).unwrap();
        let start = |saves: &Path| {
            serde_json::to_string(&Line::Start {
                schema_version: 1,
                mod_data: true,
                game_saves: Some(saves.to_path_buf()),
            })
            .unwrap()
        };
        let swap = r#"{"step":"swap","safety":null,"files":[{"area":"game_saves","path":"../outside.txt","replaces":false,"size_bytes":4,"modified_ms":null}],"new_dirs":[]}"#;
        let bad = [
            format!("{}\n{swap}\n", start(&s.saves)),
            format!("{}\n", start(&s.mods)),
            format!("{}\nnonsense\n", start(&s.saves)),
            "nonsense\n".to_owned(),
            r#"{"step":"start","schema_version":2,"mod_data":true,"game_saves":null}"#.to_owned() + "\n",
        ];
        for text in bad {
            let path = dir.join(".fmm-restore-1.jsonl");
            fs::write(&path, &text).unwrap();
            let err = recover_interrupted_restores(&s.mods).remove(0).unwrap_err();
            assert!(err.contains("could not put things right"), "{text}: {err}");
            assert_eq!(fs::read(&path).unwrap(), text.as_bytes());
            assert_eq!(fs::read(&outside).unwrap(), b"mine");
            assert_eq!(fs::read(s.saves.join("a.sav")).unwrap(), b"mine");
        }
    }
}
