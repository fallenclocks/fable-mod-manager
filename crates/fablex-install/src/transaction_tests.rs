//! Failure-injection tests for [`super`].

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::{clean_incoming, FileOps, MoveStep, RealOps, KEPT_MODS_DIR};
use crate::error::InstallError;
use crate::{
    commit_install_with, list_mods, prepare_install, remove_mod_with, ArchiveLimits, CommitOptions,
    InstallOutcome,
};

const IDS: [&str; 3] = ["mod_a", "mod_b", "mod_c"];

/// Real renames, a fake Recycle Bin (plain delete, so tests never fill the user's), and a list
/// of `(step, mod_id)` that must fail.
#[derive(Default)]
struct FaultyOps {
    fail_moves: Vec<(MoveStep, &'static str)>,
    fail_recycle: Vec<&'static str>,
}

impl FileOps for FaultyOps {
    fn rename(&self, step: MoveStep, mod_id: &str, from: &Path, to: &Path) -> io::Result<()> {
        if self.fail_moves.contains(&(step, mod_id)) {
            return Err(io::Error::other(format!("injected {step:?} failure")));
        }
        fs::rename(from, to)
    }

    fn recycle(&self, mod_id: &str, path: &Path) -> Result<(), InstallError> {
        if self.fail_recycle.contains(&mod_id) {
            return Err(InstallError::io(
                path,
                io::Error::other("injected recycle failure"),
            ));
        }
        fs::remove_dir_all(path).map_err(|e| InstallError::io(path, e))
    }
}

struct Fixture {
    _tmp: TempDir,
    mods_dir: PathBuf,
    root: PathBuf,
}

impl Fixture {
    /// `FableExtMods/` with version 1.0.0 of `installed`.
    fn new(installed: &[&str]) -> Self {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        let mods_dir = root.join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();
        let fx = Self {
            _tmp: tmp,
            mods_dir,
            root,
        };
        if !installed.is_empty() {
            fx.install(installed, "1.0.0", &FaultyOps::default())
                .unwrap();
        }
        fx
    }

    fn install(
        &self,
        ids: &[&str],
        version: &str,
        ops: &dyn FileOps,
    ) -> Result<InstallOutcome, InstallError> {
        let src = self.root.join(format!("pack-{version}"));
        for id in ids {
            let dir = src.join(id);
            fs::create_dir_all(dir.join("sub")).unwrap();
            fs::write(
                dir.join("manifest.json"),
                format!(
                    r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"{version}","author":"T"}}"#
                ),
            )
            .unwrap();
            fs::write(dir.join("sub/data.txt"), content(id, version)).unwrap();
        }
        let plan = prepare_install(&self.mods_dir, &src, &ArchiveLimits::default()).unwrap();
        commit_install_with(plan, CommitOptions::default(), ops)
    }

    /// Every file and folder under `FableExtMods/` except the staging root.
    fn snapshot(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut out = BTreeMap::new();
        walk(&self.mods_dir, &mut out);
        out.remove(&self.mods_dir.join("_incoming"));
        out
    }

    fn installed_content(&self, id: &str) -> Option<String> {
        fs::read_to_string(self.mods_dir.join(id).join("sub/data.txt")).ok()
    }

    /// Folders holding `id` at `version`, wherever they are under `FableExtMods/`.
    fn copies_of(&self, id: &str, version: &str) -> Vec<PathBuf> {
        let mut out = BTreeMap::new();
        walk(&self.mods_dir, &mut out);
        out.into_iter()
            .filter(|(_, data)| data.as_deref() == Some(content(id, version).as_bytes()))
            .map(|(p, _)| p.parent().unwrap().parent().unwrap().to_path_buf())
            .collect()
    }
}

fn content(id: &str, version: &str) -> String {
    format!("{id} data {version}")
}

fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.insert(path.clone(), None);
            walk(&path, out);
        } else {
            out.insert(path.clone(), Some(fs::read(&path).unwrap()));
        }
    }
}

#[test]
fn recycle_failure_never_fails_the_install_or_loses_the_old_copy() {
    for id in IDS {
        let fx = Fixture::new(&IDS);
        let ops = FaultyOps {
            fail_recycle: vec![id],
            ..FaultyOps::default()
        };
        let outcome = fx.install(&IDS, "2.0.0", &ops);
        assert!(outcome.is_ok(), "{id}: {outcome:?}");
        for other in IDS {
            assert_eq!(
                fx.installed_content(other),
                Some(content(other, "2.0.0")),
                "{id}: {other}"
            );
        }
        assert_eq!(fx.copies_of(id, "1.0.0").len(), 1, "{id}: old copy lost");
    }
}

#[test]
fn failed_restore_never_loses_the_old_copy() {
    for id in IDS {
        let fx = Fixture::new(&IDS);
        let ops = FaultyOps {
            fail_moves: vec![(MoveStep::Place, id), (MoveStep::Restore, id)],
            ..FaultyOps::default()
        };
        fx.install(&IDS, "2.0.0", &ops).unwrap_err();
        assert_eq!(fx.copies_of(id, "1.0.0").len(), 1, "{id}: old copy lost");
    }
}

#[test]
fn recycle_failure_returns_a_warning_naming_the_kept_copy() {
    for id in IDS {
        let fx = Fixture::new(&IDS);
        let ops = FaultyOps {
            fail_recycle: vec![id],
            ..FaultyOps::default()
        };
        let outcome = fx.install(&IDS, "2.0.0", &ops).unwrap();
        let InstallOutcome::Mods(records) = &outcome else {
            panic!("expected Mods");
        };
        let kept = fx.copies_of(id, "1.0.0").remove(0);
        assert!(kept.starts_with(fx.mods_dir.join(KEPT_MODS_DIR)));
        for r in records {
            assert_eq!(r.kept_copy.is_some(), r.mod_id == id, "{id}: {}", r.mod_id);
        }
        let warnings = outcome.warnings();
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains(&kept.display().to_string()),
            "{}",
            warnings[0]
        );

        // Discovery ignores the kept copy, and cleanup leaves it alone.
        assert_eq!(list_mods(&fx.mods_dir).unwrap().mods.len(), 3);
        clean_incoming(&fx.mods_dir).unwrap();
        assert!(kept.is_dir());
    }
}

/// Which mods exist before the archive with all three is installed.
const STARTS: [&[&str]; 4] = [&IDS, &[], &["mod_b"], &["mod_a", "mod_c"]];

#[test]
fn failure_at_any_mod_rolls_everything_back_to_the_exact_prior_state() {
    for installed in STARTS {
        for id in IDS {
            for step in [MoveStep::Backup, MoveStep::Place] {
                if step == MoveStep::Backup && !installed.contains(&id) {
                    continue; // a new mod has nothing to back up
                }
                let case = format!("{installed:?} {step:?} {id}");
                let fx = Fixture::new(installed);
                let before = fx.snapshot();
                let ops = FaultyOps {
                    fail_moves: vec![(step, id)],
                    ..FaultyOps::default()
                };
                let err = fx.install(&IDS, "2.0.0", &ops).unwrap_err();
                assert!(matches!(err, InstallError::Io { .. }), "{case}: {err}");
                assert_eq!(fx.snapshot(), before, "{case}");
                assert_eq!(
                    fs::read_dir(fx.mods_dir.join("_incoming")).unwrap().count(),
                    0,
                    "{case}: staging left behind"
                );
            }
        }
    }
}

#[test]
fn failed_rollback_names_the_old_copy_and_still_restores_the_others() {
    // The third mod fails to install; undoing `stuck` fails at either rollback rename.
    for stuck in IDS {
        for step in [MoveStep::Unplace, MoveStep::Restore] {
            if step == MoveStep::Unplace && stuck == "mod_c" {
                continue; // never placed
            }
            let case = format!("{step:?} {stuck}");
            let fx = Fixture::new(&IDS);
            let ops = FaultyOps {
                fail_moves: vec![(MoveStep::Place, "mod_c"), (step, stuck)],
                ..FaultyOps::default()
            };
            let err = fx.install(&IDS, "2.0.0", &ops).unwrap_err();
            let text = err.to_string();
            let InstallError::RollbackIncomplete { unrestored, .. } = err else {
                panic!("{case}: {text}");
            };
            assert_eq!(unrestored.len(), 1, "{case}");
            let old_copy = unrestored[0].old_copy.clone().unwrap();
            assert_eq!(
                fx.copies_of(stuck, "1.0.0"),
                vec![old_copy.clone()],
                "{case}"
            );
            assert!(
                old_copy.starts_with(fx.mods_dir.join(KEPT_MODS_DIR)),
                "{case}"
            );
            assert!(
                text.contains(&old_copy.display().to_string()),
                "{case}: {text}"
            );
            assert!(text.contains("injected Place failure"), "{case}: {text}");
            for other in IDS.into_iter().filter(|o| *o != stuck) {
                assert_eq!(
                    fx.installed_content(other),
                    Some(content(other, "1.0.0")),
                    "{case}: {other}"
                );
            }
        }
    }
}

#[test]
fn failed_rollback_of_a_new_mod_says_where_it_was_left() {
    let fx = Fixture::new(&[]);
    let ops = FaultyOps {
        fail_moves: vec![(MoveStep::Place, "mod_c"), (MoveStep::Unplace, "mod_a")],
        ..FaultyOps::default()
    };
    let text = fx.install(&IDS, "2.0.0", &ops).unwrap_err().to_string();
    let left = fx.mods_dir.join("mod_a").display().to_string();
    assert!(text.contains(&left), "{text}");
    assert!(!fx.mods_dir.join("mod_b").exists());
}

/// Unwinds out of the install when a new version is about to be placed.
struct CrashAt(&'static str);

impl FileOps for CrashAt {
    fn rename(&self, step: MoveStep, mod_id: &str, from: &Path, to: &Path) -> io::Result<()> {
        assert!(
            step != MoveStep::Place || mod_id != self.0,
            "simulated crash"
        );
        fs::rename(from, to)
    }

    fn recycle(&self, _mod_id: &str, _path: &Path) -> Result<(), InstallError> {
        unreachable!("crashed before recycling")
    }
}

#[test]
fn crash_between_renames_leaves_the_old_copy_where_no_cleanup_deletes_it() {
    for id in IDS {
        let fx = Fixture::new(&IDS);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fx.install(&IDS, "2.0.0", &CrashAt(id))
        }))
        .unwrap_err();
        clean_incoming(&fx.mods_dir).unwrap();
        assert_eq!(fx.copies_of(id, "1.0.0").len(), 1, "{id}: old copy lost");
    }
}

#[test]
fn clean_incoming_rescues_backups_left_by_earlier_versions() {
    let fx = Fixture::new(&[]);
    let incoming = fx.mods_dir.join("_incoming");
    let backup = incoming.join("stage-1/backup/mod_a/sub");
    fs::create_dir_all(&backup).unwrap();
    fs::write(backup.join("data.txt"), content("mod_a", "1.0.0")).unwrap();
    fs::create_dir_all(incoming.join("stage-1/ready/mod_b")).unwrap();
    fs::create_dir_all(incoming.join("stage-2/backup")).unwrap();

    let out = clean_incoming(&fx.mods_dir).unwrap();
    assert_eq!(out.removed, 2);
    assert_eq!(out.rescued, fx.copies_of("mod_a", "1.0.0"));
    assert!(out.rescued[0].starts_with(fx.mods_dir.join(KEPT_MODS_DIR)));
    assert_eq!(fs::read_dir(&incoming).unwrap().count(), 0);
}

#[test]
fn remove_keeps_the_mod_when_it_cannot_be_recycled() {
    let fx = Fixture::new(&IDS);
    let ops = FaultyOps {
        fail_recycle: vec!["mod_b"],
        ..FaultyOps::default()
    };
    let out = remove_mod_with(&fx.mods_dir, "mod_b", false, &ops).unwrap();
    let kept = out.kept_copy.unwrap();
    assert!(!fx.mods_dir.join("mod_b").exists());
    assert_eq!(fx.copies_of("mod_b", "1.0.0"), vec![kept.clone()]);
    assert!(out.warning.unwrap().contains(&kept.display().to_string()));

    // Not even movable: an error, and the mod is untouched.
    let before = fx.snapshot();
    let ops = FaultyOps {
        fail_moves: vec![(MoveStep::Keep, "mod_a")],
        fail_recycle: vec!["mod_a"],
    };
    remove_mod_with(&fx.mods_dir, "mod_a", false, &ops).unwrap_err();
    assert_eq!(fx.snapshot(), before);

    let out = remove_mod_with(&fx.mods_dir, "mod_c", false, &FaultyOps::default()).unwrap();
    assert_eq!((out.kept_copy, out.warning), (None, None));
}

/// No injection: a file another program holds open makes the real rename and recycle fail.
#[cfg(windows)]
#[test]
fn file_in_use_rolls_back_the_install_and_refuses_removal() {
    use std::os::windows::fs::OpenOptionsExt;

    let fx = Fixture::new(&IDS);
    let before = fx.snapshot();
    let open = || {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // others may read, not move or delete
            .open(fx.mods_dir.join("mod_c/sub/data.txt"))
            .unwrap()
    };

    let held = open();
    fx.install(&IDS, "2.0.0", &RealOps).unwrap_err();
    drop(held);
    assert_eq!(fx.snapshot(), before);

    let held = open();
    remove_mod_with(&fx.mods_dir, "mod_c", false, &RealOps).unwrap_err();
    drop(held);
    assert_eq!(fx.snapshot(), before);
}
