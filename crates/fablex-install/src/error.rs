//! Error types for [`crate`] mod installation, switching, and removal (`#286`).

use std::io;
use std::path::PathBuf;

/// Failures returned by `fablex-install` operations.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    /// Filesystem I/O error.
    #[error("I/O error at '{path}': {source}")]
    Io {
        /// Involved path.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: io::Error,
    },
    /// Game is currently running (`_bin/fablex_core.dll` is loaded).
    #[error("The game is currently running (FableExtMods/_bin/fablex_core.dll is in use). Close the game before installing or removing mods. (You can still switch mods on or off; switches apply on the next start.)")]
    GameRunning,
    /// Input path does not exist or is neither a file nor directory.
    #[error("Input path does not exist: '{0}'")]
    MissingInput(PathBuf),
    /// `.7z` or `.rar` archive was passed directly.
    #[error("'{path}' is a {format} archive, which FableExt does not unpack directly. Unpack it first (for example with 7-Zip), then install the unpacked folder.")]
    UnsupportedArchiveFormat {
        /// Archive path.
        path: PathBuf,
        /// Format label (`.7z` or `.rar`).
        format: &'static str,
    },
    /// Archive failed safety validation (path traversal, reserved name, case collision, bomb, etc.).
    #[error("Refused unsafe archive '{path}': {reason}")]
    UnsafeArchive {
        /// Archive path.
        path: PathBuf,
        /// Specific safety violation (including cap numbers when triggered).
        reason: String,
    },
    /// Archive is the FableExt runtime release zip rather than a mod.
    #[error("'{0}' is the FableExt runtime archive, not a mod. Unpack it directly into your game folder (next to the game's .exe), not with `fablex install`.")]
    RuntimeArchive(PathBuf),
    /// Archive contains an interactive FOMOD installer with choices.
    #[error("'{0}' contains a FOMOD installer with choices that FableExt's built-in installer cannot run. Use Mod Organizer 2, or unpack the archive and install the specific mod folder you want.")]
    FomodWithChoices(PathBuf),
    /// No valid `manifest.json` or `fablex-ids.json` was found in the archive or folder.
    #[error("No FableExt mod (manifest.json) or ID table (fablex-ids.json) found in '{0}'.")]
    NoModFound(PathBuf),
    /// Manifest failed to parse or validate.
    #[error("Invalid mod manifest in '{path}': {reason}")]
    InvalidManifest {
        /// Manifest path.
        path: PathBuf,
        /// Explanation.
        reason: String,
    },
    /// ID table JSON failed validation (`fablex addrlib validate` rules).
    #[error("Invalid ID table '{path}': {reason}")]
    InvalidIdTable {
        /// File path.
        path: PathBuf,
        /// Explanation.
        reason: String,
    },
    /// Target mod folder exists without `.fablex-install.json` (deployed by a manager or copied by hand).
    #[error("Mod '{mod_id}' at '{path}' was not installed by FableExt's built-in installer (no .fablex-install.json marker). It may be managed by MO2/Vortex or copied by hand. Pass --force to override, or manage it where you installed it.")]
    UnmanagedMod {
        /// Offending mod ID.
        mod_id: String,
        /// Mod directory path.
        path: PathBuf,
    },
    /// Mod ID not found when removing or switching.
    #[error("Mod '{0}' is not installed in FableExtMods.")]
    ModNotInstalled(String),
    /// A kept copy cannot be put back because something is at the mod's place.
    #[error("'{0}' already exists, so the old copy was left where it is.")]
    PlaceTaken(PathBuf),
    /// Two mods in the same archive declare the same `mod_id`.
    #[error("Archive contains duplicate mod_id '{0}'.")]
    DuplicateModId(String),
    /// Loadout name is empty, too long, or contains control characters.
    #[error("Invalid loadout name: {0}")]
    InvalidLoadoutName(String),
    /// A share code that cannot be read, or a loadout that does not fit in one.
    #[error("{0}")]
    InvalidShareCode(String),
    /// A modpack that cannot be opened.
    #[error("{0}")]
    InvalidModpack(String),
    /// State or marker JSON failed to serialize.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// A folder could not go to the Recycle Bin. It was not deleted.
    #[error("'{path}' could not be moved to the Recycle Bin: {reason}")]
    NotRecycled {
        /// Folder that is still in place.
        path: PathBuf,
        /// Explanation.
        reason: String,
    },
    /// An install failed and undoing it failed too, so some mods are not in their prior state.
    #[error("{cause}. Undoing the install also failed. {}", describe_unrestored(.unrestored))]
    RollbackIncomplete {
        /// Why the install failed.
        #[source]
        cause: Box<InstallError>,
        /// Mods that could not be put back.
        unrestored: Vec<UnrestoredMod>,
    },
    /// Injected test failure prior to rename (verifies rollback atomicity).
    #[error("Injected failure before rename (test seam)")]
    InjectedBeforeRename,
}

/// One mod that a failed install could not put back ([`InstallError::RollbackIncomplete`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnrestoredMod {
    /// Affected `mod_id`.
    pub mod_id: String,
    /// Folder the mod belongs in (`FableExtMods/<mod_id>`).
    pub target_dir: PathBuf,
    /// Where the version from before the install is, or `None` if the mod was new.
    pub old_copy: Option<PathBuf>,
    /// Why it could not be put back.
    pub reason: String,
}

fn describe_unrestored(mods: &[UnrestoredMod]) -> String {
    let lines: Vec<String> = mods
        .iter()
        .map(|m| match &m.old_copy {
            Some(copy) => format!(
                "The old copy of '{}' is safe at '{}'; move it back to '{}' ({}).",
                m.mod_id,
                copy.display(),
                m.target_dir.display(),
                m.reason
            ),
            None => format!(
                "'{}' is new and was left at '{}' ({}).",
                m.mod_id,
                m.target_dir.display(),
                m.reason
            ),
        })
        .collect();
    lines.join(" ")
}

impl InstallError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
