//! One-click FableExt bootstrap and layout repair for vanilla *Fable* folders.
//!
//! Safely initializes the `FableExtMods/` directory hierarchy without touching
//! `Fable.exe`, user saves, or existing mods.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::discovery::GAME_EXES;

/// Subdirectories required for a healthy FableExt mod library.
pub const REQUIRED_DIRS: &[&str] = &[
    "FableExtMods",
    "FableExtMods/_config",
    "FableExtMods/_loadouts",
    "FableExtMods/_runtime",
    "FableExtMods/_runtime/logs",
];

/// Health status of a target game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallStatus {
    /// Contains *Fable*, complete `FableExtMods/` layout, and `version.dll` proxy.
    ModdedReady,
    /// Contains *Fable* (`Fable.exe`) with no `FableExtMods/` yet.
    Vanilla,
    /// Partially initialized: lists missing directories or runtime files.
    Incomplete {
        /// Relative paths of missing directories or runtime files.
        missing: Vec<String>,
    },
    /// Neither `Fable.exe` nor `FableExtMods/` exists here.
    NotFable,
}

/// Summary of actions performed by [`bootstrap_layout`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapOutcome {
    /// Directories newly created during bootstrap or repair.
    pub created_dirs: Vec<PathBuf>,
    /// Whether `version.dll` is present in the game directory.
    pub proxy_present: bool,
    /// Whether an address-library ID table (`fablex-ids.json`) is present.
    pub id_table_present: bool,
}

/// Inspect a directory and report its FableExt readiness.
#[must_use]
pub fn inspect(game_dir: &Path) -> InstallStatus {
    if !game_dir.is_dir() {
        return InstallStatus::NotFable;
    }
    let has_exe = GAME_EXES.iter().any(|exe| game_dir.join(exe).is_file());
    let has_mods = game_dir.join("FableExtMods").is_dir();
    if !has_exe && !has_mods {
        return InstallStatus::NotFable;
    }
    if has_exe && !has_mods {
        return InstallStatus::Vanilla;
    }

    let mut missing = Vec::new();
    for rel in REQUIRED_DIRS {
        if !game_dir.join(rel).is_dir() {
            missing.push((*rel).to_owned());
        }
    }
    if has_exe && !game_dir.join("version.dll").is_file() {
        missing.push("version.dll".to_owned());
    }
    if missing.is_empty() {
        InstallStatus::ModdedReady
    } else {
        InstallStatus::Incomplete { missing }
    }
}

/// Returns `true` if `game_dir` contains a recognized *Fable* executable.
#[must_use]
pub fn has_game_executable(game_dir: &Path) -> bool {
    GAME_EXES.iter().any(|exe| game_dir.join(exe).is_file())
}

/// Create missing `FableExtMods/` subdirectories safely.
///
/// Refuses directories that are not valid *Fable* installations or contain
/// reparse points/symlinks along created paths.
pub fn bootstrap_layout(game_dir: &Path) -> io::Result<BootstrapOutcome> {
    match inspect(game_dir) {
        InstallStatus::NotFable => {
            return Err(io::Error::new(
                ErrorKind::NotFound,
                "This folder does not look like a Fable installation.",
            ));
        }
        InstallStatus::ModdedReady | InstallStatus::Vanilla | InstallStatus::Incomplete { .. } => {}
    }

    reject_reparse_point(game_dir)?;

    let mut created_dirs = Vec::new();
    for rel in REQUIRED_DIRS {
        let target = game_dir.join(rel);
        match fs::symlink_metadata(&target) {
            Ok(meta) => {
                reject_meta_reparse(&meta, &target)?;
                if !meta.is_dir() {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        format!("Expected a folder at {} but found a file.", target.display()),
                    ));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                fs::create_dir(&target)?;
                created_dirs.push(target);
            }
            Err(err) => return Err(err),
        }
    }

    let proxy_present = game_dir.join("version.dll").is_file();
    let id_table_present = game_dir
        .join("FableExtMods/_bin/fablex-ids.json")
        .is_file()
        || game_dir
            .join("FableExtMods/_runtime/fablex-ids.json")
            .is_file()
        || game_dir.join("FableExtMods/fablex-ids.json").is_file();

    Ok(BootstrapOutcome {
        created_dirs,
        proxy_present,
        id_table_present,
    })
}

fn reject_reparse_point(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    reject_meta_reparse(&meta, path)
}

fn reject_meta_reparse(meta: &fs::Metadata, path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = meta.is_symlink();
    if linked {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("Refusing to modify linked path: {}", path.display()),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "fmm-boot-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bootstraps_vanilla_install_and_reports_missing_proxy() {
        let scratch = Scratch::new();
        assert_eq!(inspect(&scratch.0), InstallStatus::NotFable);
        assert!(bootstrap_layout(&scratch.0).is_err());

        fs::write(scratch.0.join("Fable.exe"), b"MZ").unwrap();
        assert_eq!(inspect(&scratch.0), InstallStatus::Vanilla);

        let outcome = bootstrap_layout(&scratch.0).unwrap();
        assert_eq!(outcome.created_dirs.len(), REQUIRED_DIRS.len());
        assert!(!outcome.proxy_present);
        assert!(!outcome.id_table_present);
        assert_eq!(
            inspect(&scratch.0),
            InstallStatus::Incomplete {
                missing: vec!["version.dll".to_owned()]
            }
        );

        fs::write(scratch.0.join("version.dll"), b"MZ").unwrap();
        assert_eq!(inspect(&scratch.0), InstallStatus::ModdedReady);
    }

    #[test]
    fn bootstrap_is_idempotent_on_existing_layout() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join("Fable.exe"), b"MZ").unwrap();
        fs::write(scratch.0.join("version.dll"), b"MZ").unwrap();

        let first = bootstrap_layout(&scratch.0).unwrap();
        assert!(!first.created_dirs.is_empty());
        let second = bootstrap_layout(&scratch.0).unwrap();
        assert!(second.created_dirs.is_empty());
        assert!(second.proxy_present);
    }
}
