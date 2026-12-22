//! Player on/off switch state (`_config/disabled_mods.toml`) and running-game check
//! (`_bin/fablex_core.dll`) (`#286`).

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::InstallError;

/// File name inside `FableExtMods/_config/` storing the player's switched-off mods.
///
/// FableExt reads this file at boot and its in-game F10 page writes it, so the library switches
/// and F10 always share one list.
pub const MODS_STATE_FILE: &str = "disabled_mods.toml";

/// Current schema version of [`ModsState`] inside undo and restore snapshots.
pub const MODS_STATE_SCHEMA_VERSION: u32 = 1;

/// Path under `FableExtMods/` of the runtime DLL the game keeps loaded while it runs.
pub const CORE_DLL_REL: &str = "_bin/fablex_core.dll";

/// On-disk shape of `disabled_mods.toml`, matching FableExt's own reader and writer.
#[derive(Debug, Default, Serialize, Deserialize)]
struct DisabledModsDoc {
    #[serde(default)]
    disabled: Vec<String>,
}

/// The player's switched-off mods, loaded from `FableExtMods/_config/disabled_mods.toml`.
///
/// Serialized as JSON only inside undo and restore snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModsState {
    /// Format version (`1`).
    pub schema_version: u32,
    /// Sorted set of `mod_id`s switched off by the player.
    pub off: BTreeSet<String>,
}

impl Default for ModsState {
    fn default() -> Self {
        Self {
            schema_version: MODS_STATE_SCHEMA_VERSION,
            off: BTreeSet::new(),
        }
    }
}

/// Path to `FableExtMods/_config/disabled_mods.toml`.
#[must_use]
pub fn mods_state_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join("_config").join(MODS_STATE_FILE)
}

/// Loads `FableExtMods/_config/disabled_mods.toml`.
///
/// - Missing file -> empty [`ModsState`], `None` warning.
/// - Unknown keys or unknown mod IDs -> ignored cleanly, `None` warning.
/// - Unreadable, corrupt, or truncated file -> empty [`ModsState`] plus `Some(warning)`.
///   FableExt also treats such a file as empty and loads every mod.
#[must_use]
pub fn load_mods_state(mods_dir: &Path) -> (ModsState, Option<String>) {
    let path = mods_state_path(mods_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (ModsState::default(), None),
        Err(e) => {
            return (
                ModsState::default(),
                Some(format!(
                    "Could not read '{}': {e}; treating all mods as switched on.",
                    path.display()
                )),
            );
        }
    };
    match toml::from_str::<DisabledModsDoc>(&raw) {
        Ok(doc) => {
            let off = doc
                .disabled
                .iter()
                .map(|id| id.trim())
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            (
                ModsState {
                    off,
                    ..ModsState::default()
                },
                None,
            )
        }
        Err(e) => (
            ModsState::default(),
            Some(format!(
                "Could not parse '{}': {e}; treating all mods as switched on.",
                path.display()
            )),
        ),
    }
}

/// Atomically saves `state` to `FableExtMods/_config/disabled_mods.toml` (temp file + sync + rename).
pub fn save_mods_state(mods_dir: &Path, state: &ModsState) -> Result<(), InstallError> {
    let path = mods_state_path(mods_dir);
    let doc = DisabledModsDoc {
        disabled: state.off.iter().cloned().collect(),
    };
    let body = toml::to_string_pretty(&doc)
        .map_err(|e| InstallError::io(&path, io::Error::new(io::ErrorKind::InvalidData, e)))?;
    let text = format!(
        "# Managed by FableExt Mod Settings (F10) and Fable Mod Manager. Mods listed here stay disabled at boot.\n{body}"
    );
    atomic_write(&path, text.as_bytes())
}

/// Writes `bytes` to `target` via a sibling temp file, `sync_all()`, handle close, and rename.
pub(crate) fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), InstallError> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("fablex");
    let pid = std::process::id();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{name}.{pid}.{seq}.tmp"));

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|e| InstallError::io(&tmp_path, e))?;
    let write_res = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(InstallError::io(&tmp_path, err));
    }
    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(InstallError::io(target, err));
    }
    Ok(())
}

/// Path to `FableExtMods/_bin/fablex_core.dll`.
#[must_use]
pub fn core_dll_path(mods_dir: &Path) -> PathBuf {
    mods_dir.join(CORE_DLL_REL)
}

/// Returns `true` while a running game has `FableExtMods/_bin/fablex_core.dll` loaded.
///
/// Windows refuses to open a loaded DLL for writing, and drops that restriction as soon as the
/// process exits or crashes. The file is only opened, never modified.
#[must_use]
pub fn is_game_running(mods_dir: &Path) -> bool {
    is_loaded_by_process(&core_dll_path(mods_dir))
}

/// Returns `true` while a running process has the executable or DLL at `path` loaded.
pub(crate) fn is_loaded_by_process(path: &Path) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_USER_MAPPED_FILE: i32 = 1224;
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => false,
        Err(e) => matches!(
            e.raw_os_error(),
            Some(ERROR_SHARING_VIOLATION | ERROR_USER_MAPPED_FILE)
        ),
    }
}
