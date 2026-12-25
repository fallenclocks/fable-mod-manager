//! Everything this app keeps a copy of: old mod versions that did not fit in the Recycle Bin, save
//! backups, settings backups and modpacks. Lists them with their size, and clears the ones the
//! player picked.
//!
//! Nothing here runs by itself, and nothing is deleted that was not asked for by name.

use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fablex_scene::{ManifestParseOptions, ModManifest};

use crate::error::InstallError;
use crate::kept_copies::{forget_in, interrupted_copies, kept_folders, remove_if_empty, INSTALLING_FILE};
use crate::{move_to_recycle_bin, parse_utc, SETUP_BACKUP_ENDING};
use crate::save_backups::SAVE_BACKUPS_REL_DIR;
use crate::transaction::{is_reparse, occupied};

const BACKUPS_DIR: &str = "_backups";
const SETTINGS_BACKUP_PREFIX: &str = "fmm-config-backup-";

/// What an old copy is a copy of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OldCopyKind {
    /// A replaced or removed mod that did not fit in the Recycle Bin.
    Mod,
    /// A backup of saves.
    Saves,
    /// A backup of mod settings and load order.
    Settings,
    /// A backup of a whole setup.
    Setup,
    /// A modpack that an earlier version made with **Export modpack**.
    Modpack,
}

/// One old copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldCopy {
    /// What it is a copy of.
    pub kind: OldCopyKind,
    /// Name of the mod, or the file name.
    pub name: String,
    /// Version of a mod, when readable.
    pub version: Option<String>,
    /// The folder or file.
    pub path: PathBuf,
    /// Size on disk.
    pub bytes: u64,
    /// When it was made, in seconds since 1970 (UTC).
    pub made_at: u64,
    /// Why it can't be cleared now, as a plain sentence.
    pub needed: Option<&'static str>,
}

/// The date in a file name, or else the one Windows keeps, which copying a library can change.
fn made_at(name: &str, on_disk: std::io::Result<SystemTime>) -> u64 {
    let date = name.match_indices('T').find_map(|(at, _)| {
        parse_utc(name.get(at.checked_sub(10)?..)?).and_then(|s| u64::try_from(s).ok())
    });
    date.unwrap_or_else(|| on_disk.map_or(0, seconds))
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn folder_bytes(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !is_reparse(&entry.path()))
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => folder_bytes(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .fold(0, u64::saturating_add)
}

fn mod_copies(mods_dir: &Path) -> Vec<OldCopy> {
    let folders = kept_folders(mods_dir);
    if folders.is_empty() {
        return Vec::new();
    }
    let interrupted = interrupted_copies(mods_dir);
    let mut found = Vec::new();
    for folder in folders {
        let folder_name = folder.file_name().unwrap_or_default().to_string_lossy();
        let made = made_at(&folder_name, fs::metadata(&folder).and_then(|m| m.created()));
        // Held open by the install that is running.
        let record = folder.join(INSTALLING_FILE);
        let in_use = occupied(&record) && fs::File::open(&record).is_err();
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path.is_dir() || is_reparse(&path) {
                continue;
            }
            let mod_id = entry.file_name().to_string_lossy().into_owned();
            let manifest = ModManifest::from_file_with_options(
                &path.join("manifest.json"),
                Some(&mod_id),
                &ManifestParseOptions::runtime(),
            )
            .ok();
            let (name, version) = manifest.map(|m| (m.name, m.version)).unzip();
            found.push(OldCopy {
                kind: OldCopyKind::Mod,
                name: name.unwrap_or(mod_id),
                version,
                bytes: folder_bytes(&path),
                made_at: made,
                needed: if in_use {
                    Some("An install is using this copy right now.")
                } else if interrupted.iter().any(|c| c.path == path) {
                    Some("This is the only copy of a mod whose install didn't finish. Put it back on the Mods page, or choose to leave it, first.")
                } else {
                    None
                },
                path,
            });
        }
    }
    found
}

fn zip_files(folder: &Path, kind_of: impl Fn(&str) -> OldCopyKind) -> Vec<OldCopy> {
    let read = |entry: DirEntry| {
        let name = entry.file_name().into_string().ok()?;
        let meta = entry.metadata().ok()?;
        let hidden = name.starts_with('.') || !name.to_ascii_lowercase().ends_with(".zip");
        (meta.is_file() && !hidden).then(|| OldCopy {
            kind: kind_of(&name),
            path: entry.path(),
            version: None,
            bytes: meta.len(),
            made_at: made_at(&name, meta.modified()),
            needed: None,
            name,
        })
    };
    if is_reparse(folder) {
        return Vec::new();
    }
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(read).collect()
}

/// Lists every old copy of the library, by kind and newest first.
#[must_use]
pub fn list_old_copies(mods_dir: &Path) -> Vec<OldCopy> {
    let mut found = mod_copies(mods_dir);
    found.extend(zip_files(&mods_dir.join(SAVE_BACKUPS_REL_DIR), |_| OldCopyKind::Saves));
    found.extend(zip_files(&mods_dir.join(BACKUPS_DIR), |name| {
        if name.starts_with(SETTINGS_BACKUP_PREFIX) {
            OldCopyKind::Settings
        } else if name.to_ascii_lowercase().ends_with(SETUP_BACKUP_ENDING) {
            OldCopyKind::Setup
        } else {
            OldCopyKind::Modpack
        }
    }));
    found.sort_by(|a, b| {
        (a.kind, b.made_at, &a.path).cmp(&(b.kind, a.made_at, &b.path))
    });
    found
}

/// Where a cleared copy goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearTo {
    /// The Windows Recycle Bin. On error the copy is still where it was.
    RecycleBin,
    /// Nowhere: deleted for good. Only after the player agreed to exactly that.
    Nowhere,
}

/// Clears one copy that [`list_old_copies`] returned. Refuses one that is needed or has changed.
pub fn clear_old_copy(mods_dir: &Path, copy: &OldCopy, to: ClearTo) -> Result<(), InstallError> {
    let current = list_old_copies(mods_dir);
    if !current.contains(copy) || copy.needed.is_some() {
        return Err(InstallError::MissingInput(copy.path.clone()));
    }
    match to {
        ClearTo::RecycleBin => move_to_recycle_bin(&copy.path)?,
        ClearTo::Nowhere => {
            let deleted = match copy.kind {
                OldCopyKind::Mod => fs::remove_dir_all(&copy.path),
                _ => fs::remove_file(&copy.path),
            };
            deleted.map_err(|e| InstallError::io(&copy.path, e))?;
        }
    }
    if let (OldCopyKind::Mod, Some(folder), Some(id)) =
        (copy.kind, copy.path.parent(), copy.path.file_name())
    {
        let _ = forget_in(folder, &id.to_string_lossy());
        remove_if_empty(folder);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kept_copies::write_record;
    use crate::KEPT_MODS_DIR;
    use tempfile::TempDir;

    fn library() -> (TempDir, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("FableExtMods");
        let put = |rel: &str, bytes: &[u8]| {
            let path = mods.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        put("_kept_mods/2026-01-01T00-00-00Z-1-0/mod_a/manifest.json",
            br#"{"schema_version":1,"mod_id":"mod_a","name":"Mod A","version":"1.2.0"}"#);
        put("_kept_mods/2026-01-01T00-00-00Z-1-0/mod_a/deep/data.bin", &[0; 1000]);
        put("_kept_mods/2026-01-02T00-00-00Z-1-0/mod_b/x.lua", b"x");
        put("_save_backups/2026-01-01T00-00-00Z-Boss.zip", b"save");
        put("_save_backups/.fmm-snapshot-1.zip", b"unfinished");
        put("_backups/fmm-config-backup-2026.zip", b"config");
        put("_backups/friends-To-2026-01-03T00-00-00Z.fmmpack.zip", b"pack");
        put("_backups/private-setup-2026-01-04T00-00-00Z.fmmbackup.zip", b"setup");
        put("_backups/.private-setup-2026-01-05T00-00-00Z.fmmbackup.zip", b"unfinished");
        put("mod_c/manifest.json", b"{}");
        (tmp, mods)
    }

    #[test]
    fn every_kind_is_listed_with_its_size_and_cleared_one_by_one() {
        let (_tmp, mods) = library();
        let all = list_old_copies(&mods);
        let shown: Vec<_> = all.iter().map(|c| (c.kind, c.name.as_str())).collect();
        assert_eq!(all.len(), 6, "{shown:?}");
        assert_eq!(all[4].kind, OldCopyKind::Setup, "{shown:?}");
        let a = all.iter().find(|c| c.name == "Mod A").unwrap();
        assert_eq!(a.version.as_deref(), Some("1.2.0"));
        assert!(a.bytes > 1000 && a.needed.is_none());
        let dated: Vec<u64> = all.iter().map(|c| c.made_at / 86_400).collect();
        assert_eq!((dated[0], dated[1], dated[2], dated[5]), (20_455, 20_454, 20_454, 20_456), "from the names");

        for (n, copy) in all.iter().enumerate() {
            let to = if n % 2 == 0 { ClearTo::RecycleBin } else { ClearTo::Nowhere };
            clear_old_copy(&mods, copy, to).unwrap();
            assert!(!copy.path.exists());
            assert_eq!(list_old_copies(&mods).len(), all.len() - n - 1);
            assert!(clear_old_copy(&mods, copy, to).is_err(), "it is gone already");
        }
        assert!(!mods.join(KEPT_MODS_DIR).exists());
        assert!(mods.join("mod_c").is_dir() && mods.join("_save_backups/.fmm-snapshot-1.zip").is_file());
    }

    #[test]
    fn the_only_copy_of_a_mod_and_a_running_install_are_not_cleared() {
        let (_tmp, mods) = library();
        let folder = mods.join("_kept_mods/2026-01-01T00-00-00Z-1-0");
        let record = write_record(&folder, ["mod_a".to_owned()].into_iter()).unwrap();
        #[cfg(windows)]
        {
            let a = list_old_copies(&mods).into_iter().find(|c| c.name == "Mod A").unwrap();
            assert!(a.needed.unwrap().contains("right now"));
        }
        drop(record); // The install crashed.
        let a = list_old_copies(&mods).into_iter().find(|c| c.name == "Mod A").unwrap();
        assert!(a.needed.unwrap().contains("only copy"));
        let mut asked = a.clone();
        asked.needed = None;
        for copy in [&a, &asked] {
            assert!(clear_old_copy(&mods, copy, ClearTo::Nowhere).is_err());
        }
        assert!(a.path.is_dir());
        // Installed again since: the old copy is only an old copy.
        fs::create_dir_all(mods.join("mod_a")).unwrap();
        let a = list_old_copies(&mods).into_iter().find(|c| c.name == "Mod A").unwrap();
        clear_old_copy(&mods, &a, ClearTo::RecycleBin).unwrap();
        assert!(!folder.exists(), "the record of the crashed install went with it");
    }
}
