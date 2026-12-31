//! Game-Update Shield: tracks `Fable.exe` SHA-256 across launches and alerts the player calmly
//! when a game patch changes the executable before an address-library ID table refresh.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config_editor::atomic_write_text;
use crate::discovery::GAME_EXES;
use crate::updater::sha256_file_hex;

const HASH_RECORD_REL: &str = "_runtime/fmm-game-hash.json";

/// Saved baseline hash of the *Fable* executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameHashRecord {
    /// Executable filename (e.g. `Fable.exe`).
    pub exe_name: String,
    /// Lowercase SHA-256 hex digest of the executable.
    pub sha256: String,
    /// File length in bytes.
    pub size_bytes: u64,
}

/// Result of checking `Fable.exe` against the previously recorded baseline.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GameUpdateStatus {
    /// No `Fable.exe` is present in this directory (for example sample library).
    #[default]
    NoExecutable,
    /// First scan recorded the current `Fable.exe` hash as the baseline.
    BaselineRecorded {
        /// Recorded SHA-256 digest.
        sha256: String,
    },
    /// Current `Fable.exe` matches the recorded baseline.
    Unchanged {
        /// Matching SHA-256 digest.
        sha256: String,
    },
    /// `Fable.exe` changed since the last recorded baseline (game patched/updated).
    GameUpdated {
        /// Executable filename.
        exe_name: String,
        /// Previously recorded SHA-256 digest.
        previous_sha256: String,
        /// Newly observed SHA-256 digest.
        current_sha256: String,
    },
}

/// What [`inspect_game_exe`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameHashCheck {
    /// How the executable compares with the recorded baseline.
    pub status: GameUpdateStatus,
    /// The baseline to store with [`save_baseline`], when none was recorded yet.
    pub new_baseline: Option<GameHashRecord>,
}

/// Path to `FableExtMods/_runtime/fmm-game-hash.json`.
#[must_use]
pub fn hash_record_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join(HASH_RECORD_REL)
}

/// Inspects `game_dir` for `Fable.exe` and compares its SHA-256 against the baseline stored under
/// `mods_dir/_runtime/fmm-game-hash.json`. Records the baseline when there is none yet.
pub fn check_game_update(game_dir: &Path, mods_dir: &Path) -> io::Result<GameUpdateStatus> {
    let check = inspect_game_exe(game_dir, mods_dir, &mut sha256_file_hex)?;
    if let Some(ref baseline) = check.new_baseline {
        save_baseline(mods_dir, baseline)?;
    }
    Ok(check.status)
}

/// Like [`check_game_update`], but writes nothing and hashes the executable with `hash`.
pub fn inspect_game_exe(
    game_dir: &Path,
    mods_dir: &Path,
    hash: &mut dyn FnMut(&Path) -> io::Result<String>,
) -> io::Result<GameHashCheck> {
    let Some((exe_name, exe_path)) = find_game_exe(game_dir) else {
        return Ok(GameHashCheck::default());
    };
    let meta = fs::metadata(&exe_path)?;
    let current_sha256 = hash(&exe_path)?;
    let record_path = hash_record_path(mods_dir);

    if let Ok(raw) = fs::read_to_string(&record_path) {
        if let Ok(prev) = serde_json::from_str::<GameHashRecord>(&raw) {
            if prev.sha256.eq_ignore_ascii_case(&current_sha256) {
                return Ok(GameHashCheck {
                    status: GameUpdateStatus::Unchanged {
                        sha256: current_sha256,
                    },
                    new_baseline: None,
                });
            }
            return Ok(GameHashCheck {
                status: GameUpdateStatus::GameUpdated {
                    exe_name,
                    previous_sha256: prev.sha256,
                    current_sha256,
                },
                new_baseline: None,
            });
        }
    }

    Ok(GameHashCheck {
        new_baseline: Some(GameHashRecord {
            exe_name,
            sha256: current_sha256.clone(),
            size_bytes: meta.len(),
        }),
        status: GameUpdateStatus::BaselineRecorded {
            sha256: current_sha256,
        },
    })
}

impl GameHashCheck {
    /// Accepts an update by itself when FableExt already supports the new version, so that the
    /// player is only told about one that can break mods.
    #[must_use]
    pub fn accept_if_supported(
        self,
        game_dir: &Path,
        supported: impl FnOnce(&str) -> bool,
    ) -> Self {
        match self.status {
            GameUpdateStatus::GameUpdated {
                exe_name,
                current_sha256,
                ..
            } if supported(&current_sha256) => Self {
                new_baseline: Some(GameHashRecord {
                    size_bytes: fs::metadata(game_dir.join(&exe_name)).map_or(0, |m| m.len()),
                    exe_name,
                    sha256: current_sha256.clone(),
                }),
                status: GameUpdateStatus::Unchanged {
                    sha256: current_sha256,
                },
            },
            _ => self,
        }
    }
}

/// Stores `record` as the executable the player last accepted.
pub fn save_baseline(mods_dir: &Path, record: &GameHashRecord) -> io::Result<()> {
    write_record(&hash_record_path(mods_dir), record)
}

/// Updates the stored `Fable.exe` baseline to the current executable after the player refreshes
/// their ID table or acknowledges the game update.
pub fn acknowledge_game_update(game_dir: &Path, mods_dir: &Path) -> io::Result<Option<GameHashRecord>> {
    let Some((exe_name, exe_path)) = find_game_exe(game_dir) else {
        return Ok(None);
    };
    let meta = fs::metadata(&exe_path)?;
    let sha256 = sha256_file_hex(&exe_path)?;
    let record = GameHashRecord {
        exe_name,
        sha256,
        size_bytes: meta.len(),
    };
    save_baseline(mods_dir, &record)?;
    Ok(Some(record))
}

/// Like [`acknowledge_game_update`] for the executable that `seen` describes, without reading it.
pub fn acknowledge_status(
    game_dir: &Path,
    mods_dir: &Path,
    seen: &GameUpdateStatus,
) -> io::Result<GameUpdateStatus> {
    let GameUpdateStatus::GameUpdated {
        exe_name,
        current_sha256,
        ..
    } = seen
    else {
        return Ok(seen.clone());
    };
    let size_bytes = fs::metadata(game_dir.join(exe_name)).map_or(0, |meta| meta.len());
    let record = GameHashRecord {
        exe_name: exe_name.clone(),
        sha256: current_sha256.clone(),
        size_bytes,
    };
    save_baseline(mods_dir, &record)?;
    Ok(GameUpdateStatus::Unchanged {
        sha256: record.sha256,
    })
}

pub(crate) fn find_game_exe(game_dir: &Path) -> Option<(String, PathBuf)> {
    for exe in GAME_EXES {
        let p = game_dir.join(exe);
        if p.is_file() {
            return Some(((*exe).to_owned(), p));
        }
    }
    None
}

fn write_record(path: &Path, record: &GameHashRecord) -> io::Result<()> {
    let json = serde_json::to_string_pretty(record).map_err(io::Error::other)?;
    atomic_write_text(path, &format!("{json}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn records_baseline_detects_exe_change_and_acknowledges_update() {
        let tmp = TempDir::new().unwrap();
        let game_dir = tmp.path().join("Fable");
        let mods_dir = game_dir.join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(game_dir.join("Fable.exe"), b"build-1").unwrap();

        assert!(matches!(
            check_game_update(&game_dir, &mods_dir).unwrap(),
            GameUpdateStatus::BaselineRecorded { .. }
        ));
        assert!(matches!(
            check_game_update(&game_dir, &mods_dir).unwrap(),
            GameUpdateStatus::Unchanged { .. }
        ));

        fs::write(game_dir.join("Fable.exe"), b"build-2-patched").unwrap();
        assert!(matches!(
            check_game_update(&game_dir, &mods_dir).unwrap(),
            GameUpdateStatus::GameUpdated { .. }
        ));

        let seen = check_game_update(&game_dir, &mods_dir).unwrap();
        fs::write(game_dir.join("Fable.exe"), b"build-3").unwrap();
        acknowledge_status(&game_dir, &mods_dir, &seen).unwrap();
        assert!(matches!(
            check_game_update(&game_dir, &mods_dir).unwrap(),
            GameUpdateStatus::GameUpdated { .. }
        ), "only the update that was shown is accepted");

        acknowledge_game_update(&game_dir, &mods_dir).unwrap();
        assert!(matches!(
            check_game_update(&game_dir, &mods_dir).unwrap(),
            GameUpdateStatus::Unchanged { .. }
        ));
    }
}
