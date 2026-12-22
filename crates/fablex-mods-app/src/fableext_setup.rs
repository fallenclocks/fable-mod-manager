//! Installing, updating and going back to an earlier version of FableExt itself.
//!
//! This module holds everything except the window ([`crate::app`] draws that) and the network
//! ([`FableExtBackend`] is supplied by the desktop shell, so this crate stays network-free).
//!
//! What is checked before a file reaches the game folder:
//! - a download must match the SHA-256 published with its release; without one nothing installs;
//! - every zip entry must be a known FableExt file at its known place;
//! - every DLL and EXE must match the `SHA256SUMS.txt` inside the zip.
//!
//! The player's mods, settings, saves and loadouts are never replaced. The files that are replaced
//! are kept for "Go back to the previous FableExt version", and any failure puts them back.
//!
//! # Known gap
//!
//! The game is detected by files Windows will not open for writing: `fablex_core.dll`,
//! `version.dll` and the game's own `.exe`. The last one also covers a game started with
//! Play Vanilla, which does not load FableExt. It does not cover a game whose `.exe` has another
//! name, or a folder where Windows refuses write access for a different reason. In those cases the
//! install goes ahead; files that are in use make it fail and roll back.

use std::cmp::Ordering as CmpOrdering;
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fablex_cli::commands::doctor::is_fablex_proxy;
use fablex_install::{is_game_running, list_zip_files, unpack_zip, ArchiveLimits};
use serde::{Deserialize, Serialize};

use crate::bootstrap;
use crate::discovery::GAME_EXES;
use crate::updater::{is_trusted_github_url, sha256_file_hex};
use crate::vanilla_restore;

mod swap;

use swap::{Journal, Move, OperationLock, RunDir, SwapOptions};

/// GitHub `owner/repo` that publishes FableExt.
pub const FABLEEXT_REPO: &str = "fallenclocks/fable-ext";
/// Largest runtime zip accepted (the first releases are about 7 MB).
pub const MAX_RUNTIME_ZIP_BYTES: u64 = 128 * 1024 * 1024;

const STATE_DIR: &str = "FableExtMods/_fableext";
const RECORD_FILE: &str = "FableExtMods/_fableext/installed.json";
const LOADER: &str = "version.dll";
const LOADER_PARKED: &str = "version.dll.fmm-disabled";
const CHAIN_DLL: &str = "version_chain.dll";
const CORE_DLL: &str = "FableExtMods/_bin/fablex_core.dll";
const SUMS_FILE: &str = "FableExtMods/SHA256SUMS.txt";
const EXAMPLE_CONFIG: &str = "FableExtMods/_config/fablex.example.toml";
const INSTALL_NOTES: &str = "INSTALL.txt";
const FALLBACK_LOADER: &str = "fallback-winhttp/winhttp.dll";

/// Files every runtime zip must contain.
const REQUIRED_FILES: &[&str] = &[
    LOADER,
    CORE_DLL,
    "FableExtMods/_bin/fablex-crashwatch.exe",
    "FableExtMods/_bin/fablex.exe",
    "FableExtMods/_bin/fablex-ids.bundled.json",
    SUMS_FILE,
    INSTALL_NOTES,
];

const RUNTIME_LIMITS: ArchiveLimits = ArchiveLimits {
    max_entries: 500,
    max_unpacked_bytes: 512 * 1024 * 1024,
    max_compression_ratio: fablex_install::DEFAULT_MAX_COMPRESSION_RATIO,
    ratio_min_bytes: fablex_install::DEFAULT_RATIO_MIN_BYTES,
};

// ---------------------------------------------------------------------------------------
// Versions and releases.

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum PreId {
    // Numbers sort before text, as semver asks.
    Number(u64),
    Text(String),
}

/// A FableExt release version: `v1.2.3` or a pre-release such as `v0.1.0-alpha.1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseVersion {
    core: (u64, u64, u64),
    pre: Vec<PreId>,
}

impl ReleaseVersion {
    /// Parses a release tag. Only `v` + semver is accepted, so tags such as `selftest-latest`
    /// are never taken for a release.
    #[must_use]
    pub fn parse_tag(tag: &str) -> Option<Self> {
        fn number(raw: &str) -> Option<u64> {
            let plain = !raw.is_empty()
                && raw.bytes().all(|b| b.is_ascii_digit())
                && (raw.len() == 1 || !raw.starts_with('0'));
            plain.then(|| raw.parse().ok()).flatten()
        }
        let rest = tag.strip_prefix('v')?;
        let (core, pre) = match rest.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (rest, None),
        };
        let mut parts = core.split('.');
        let core = (
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
        );
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => pre
                .split('.')
                .map(|id| {
                    if id.bytes().all(|b| b.is_ascii_digit()) {
                        number(id).map(PreId::Number)
                    } else {
                        id.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                            .then(|| PreId::Text(id.to_owned()))
                    }
                })
                .collect::<Option<Vec<_>>>()?,
        };
        Some(Self { core, pre })
    }

    /// Whether this is a pre-release (`-alpha.1`, `-rc.2`, ...).
    #[must_use]
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}.{}.{}", self.core.0, self.core.1, self.core.2)?;
        for (i, id) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match id {
                PreId::Number(n) => write!(f, "{n}")?,
                PreId::Text(t) => f.write_str(t)?,
            }
        }
        Ok(())
    }
}

impl Ord for ReleaseVersion {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        self.core
            .cmp(&other.core)
            // A finished version is newer than its own pre-releases.
            .then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty()))
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for ReleaseVersion {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

/// A published FableExt release that carries a Windows runtime zip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FableExtRelease {
    /// Release version (its tag).
    pub version: ReleaseVersion,
    /// Marked as a pre-release on GitHub or by its version number.
    pub prerelease: bool,
    /// File name of the runtime zip.
    pub asset_name: String,
    /// Download address of the runtime zip.
    pub asset_url: String,
    /// Size of the runtime zip in bytes.
    pub asset_size: u64,
    /// Download address of `SHA256SUMS.txt`, if the release has one.
    pub checksums_url: Option<String>,
}

/// Network access for FableExt releases, supplied by the desktop shell. Tests use a fake.
///
/// Nothing here is called until the player presses a button that says it contacts GitHub.
/// Implementations must only use HTTPS, only contact GitHub hosts, bound size and time, and stop
/// soon after `cancel` is set.
pub trait FableExtBackend: Send + Sync {
    /// Returns the JSON list of releases (GitHub's `/repos/<repo>/releases`).
    fn releases_json(&self, cancel: &CancelFlag) -> Result<String, String>;
    /// Returns the text of a release's `SHA256SUMS.txt`.
    fn checksums(&self, url: &str, cancel: &CancelFlag) -> Result<String, String>;
    /// Downloads a runtime zip of `size` bytes to `dest`.
    fn download(&self, url: &str, size: u64, dest: &Path, cancel: &CancelFlag)
        -> Result<(), String>;
}

/// Set from the window to stop a running job.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    /// Asks the job to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the job should stop.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn check(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err("Cancelled. Nothing was changed.".to_owned())
        } else {
            Ok(())
        }
    }
}

/// Reads GitHub's release list. Drafts, tags that are not versions, and releases without a usable
/// runtime zip are left out.
pub fn parse_releases(json: &str) -> Result<Vec<FableExtRelease>, String> {
    let raw: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("GitHub sent an unreadable answer: {e}"))?;
    let list = raw
        .as_array()
        .ok_or_else(|| "GitHub sent an unexpected answer.".to_owned())?;
    Ok(list.iter().filter_map(parse_release).collect())
}

fn parse_release(raw: &serde_json::Value) -> Option<FableExtRelease> {
    if raw["draft"].as_bool().unwrap_or(false) {
        return None;
    }
    let version = ReleaseVersion::parse_tag(raw["tag_name"].as_str()?)?;
    let asset = |name: &str| {
        let asset = raw["assets"]
            .as_array()?
            .iter()
            .find(|a| a["name"].as_str() == Some(name))?;
        let url = asset["browser_download_url"].as_str()?;
        let expected =
            format!("https://github.com/{FABLEEXT_REPO}/releases/download/{version}/{name}");
        (is_trusted_github_url(url) && url.eq_ignore_ascii_case(&expected))
            .then(|| (url.to_owned(), asset["size"].as_u64().unwrap_or(0)))
    };
    let asset_name = format!("fable-ext-{version}-win64-runtime.zip");
    let (asset_url, asset_size) = asset(&asset_name)?;
    if asset_size == 0 || asset_size > MAX_RUNTIME_ZIP_BYTES {
        return None;
    }
    Some(FableExtRelease {
        prerelease: raw["prerelease"].as_bool().unwrap_or(false) || version.is_prerelease(),
        checksums_url: asset("SHA256SUMS.txt").map(|(url, _)| url),
        version,
        asset_name,
        asset_url,
        asset_size,
    })
}

/// Picks the release to offer: the newest finished version, or the newest pre-release when there
/// is no finished one yet or the player already uses a newer pre-release.
#[must_use]
pub fn pick_release<'a>(
    releases: &'a [FableExtRelease],
    installed: Option<&ReleaseVersion>,
) -> Option<&'a FableExtRelease> {
    let newest = releases.iter().max_by(|a, b| a.version.cmp(&b.version));
    let finished = releases
        .iter()
        .filter(|r| !r.prerelease)
        .max_by(|a, b| a.version.cmp(&b.version));
    match (finished, installed) {
        (Some(f), Some(cur)) if cur.is_prerelease() && *cur > f.version => newest,
        (Some(f), _) => Some(f),
        (None, _) => newest,
    }
}

/// Reads `sha256sum` output into path → hash. Repeated paths and malformed lines are errors.
fn parse_sums(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut sums = BTreeMap::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parsed = line.split_once(char::is_whitespace).and_then(|(hash, rest)| {
            let path = rest.trim_start().trim_start_matches('*').replace('\\', "/");
            (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && !path.is_empty())
                .then(|| (path, hash.to_ascii_lowercase()))
        });
        let Some((path, hash)) = parsed else {
            return Err("The checksum list is damaged.".to_owned());
        };
        if sums.insert(path, hash).is_some() {
            return Err("The checksum list names a file twice.".to_owned());
        }
    }
    Ok(sums)
}

fn published_hash(
    backend: &dyn FableExtBackend,
    release: &FableExtRelease,
    cancel: &CancelFlag,
) -> Result<String, String> {
    let missing = || {
        format!(
            "FableExt {} has no published checksum for its download, so it cannot be checked and will not be installed.",
            release.version
        )
    };
    let url = release.checksums_url.as_deref().ok_or_else(missing)?;
    let mut sums = parse_sums(&backend.checksums(url, cancel)?)?;
    sums.remove(&release.asset_name).ok_or_else(missing)
}

// ---------------------------------------------------------------------------------------
// The runtime zip.

fn is_loader_slot(rel: &str) -> bool {
    rel == LOADER || rel == LOADER_PARKED
}

/// Whether `rel` is one of FableExt's own files, at the place FableExt ships it.
/// The player's `_config` files, mods and ID-table download are deliberately not included.
fn is_runtime_target(rel: &str) -> bool {
    if matches!(rel, LOADER | INSTALL_NOTES | SUMS_FILE | EXAMPLE_CONFIG) {
        return true;
    }
    let Some(rest) = rel.strip_prefix("FableExtMods/") else {
        return false;
    };
    let plain = |name: &str| {
        !name.is_empty()
            && !name.contains(['/', '\\', ':'])
            && !name.starts_with('.')
            && !name.ends_with(['.', ' '])
    };
    let has_ext = |name: &str, exts: &[&str]| {
        Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
    };
    if let Some(name) = rest.strip_prefix("_bin/") {
        return plain(name)
            && has_ext(name, &["dll", "exe", "json"])
            && !name.eq_ignore_ascii_case("fablex-ids.json");
    }
    if let Some(name) = rest.strip_prefix("licenses/") {
        return plain(name) && !has_ext(name, &["dll", "exe", "cmd", "bat"]);
    }
    plain(rest) && has_ext(rest, &["cmd"])
}

/// A runtime zip that was unpacked to `dir` and passed every check.
#[derive(Debug)]
struct Bundle {
    dir: PathBuf,
    version: ReleaseVersion,
    /// All files, relative to the game folder.
    files: Vec<String>,
    /// SHA-256 of every DLL and EXE.
    sums: BTreeMap<String, String>,
}

/// Checks the names in `zip` before anything is unpacked.
fn check_zip_layout(zip: &Path) -> Result<Vec<String>, String> {
    let files = list_zip_files(zip, &RUNTIME_LIMITS).map_err(|e| e.to_string())?;
    if let Some(missing) = REQUIRED_FILES.iter().find(|r| !files.iter().any(|f| f == *r)) {
        return Err(format!(
            "This is not a complete FableExt runtime zip: {missing} is missing."
        ));
    }
    if let Some(extra) = files
        .iter()
        .find(|f| !is_runtime_target(f) && *f != FALLBACK_LOADER)
    {
        return Err(format!(
            "This zip contains a file FableExt does not ship: {extra}. It was not installed."
        ));
    }
    Ok(files)
}

fn unpack_bundle(zip: &Path, dir: PathBuf) -> Result<Bundle, String> {
    let files = check_zip_layout(zip)?;
    unpack_zip(zip, &dir, &RUNTIME_LIMITS).map_err(|e| e.to_string())?;

    let sums_text = fs::read_to_string(dir.join(SUMS_FILE))
        .map_err(|e| format!("Could not read the checksum list in the zip: {e}"))?;
    let sums = parse_sums(&sums_text)?;
    let is_binary = |f: &str| {
        let f = f.to_ascii_lowercase();
        f.ends_with(".dll") || f.ends_with(".exe")
    };
    if let Some(unlisted) = files.iter().find(|f| is_binary(f) && !sums.contains_key(*f)) {
        return Err(format!("{unlisted} has no checksum in the zip, so it cannot be checked."));
    }
    for (rel, expected) in &sums {
        if !files.contains(rel) {
            return Err(format!("The zip's checksum list names a missing file: {rel}."));
        }
        let actual =
            sha256_file_hex(&dir.join(rel)).map_err(|e| format!("Could not read {rel}: {e}"))?;
        if &actual != expected {
            return Err(format!(
                "{rel} does not match its checksum. The zip is damaged or was changed."
            ));
        }
    }
    if !is_fablex_proxy(&dir.join(LOADER)) {
        return Err("The version.dll in this zip is not FableExt's.".to_owned());
    }
    let version = notes_version(&dir.join(INSTALL_NOTES))
        .ok_or_else(|| "The zip does not say which FableExt version it is.".to_owned())?;
    Ok(Bundle {
        dir,
        version,
        files,
        sums,
    })
}

/// Version named in the first line of FableExt's `INSTALL.txt`: `FableExt (v0.1.0) - ...`.
fn notes_version(path: &Path) -> Option<ReleaseVersion> {
    let text = fs::read_to_string(path).ok()?;
    let first = text.trim_start_matches('\u{feff}').lines().next()?;
    let (tag, _) = first.trim().strip_prefix("FableExt (")?.split_once(')')?;
    ReleaseVersion::parse_tag(tag)
}

// ---------------------------------------------------------------------------------------
// What is in the game folder now.

/// Written next to the rollback copy so later versions of the app know what they installed.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstallRecord {
    schema: u32,
    version: String,
    archive_sha256: String,
    /// Whether the zip matched the checksum published on GitHub.
    checked_against_github: bool,
    core_sha256: String,
    installed_unix_secs: u64,
}

/// Whether FableExt is in the game folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InstalledState {
    /// No FableExt files, or no usable game folder.
    #[default]
    NotInstalled,
    /// Some of FableExt's files are missing.
    Incomplete,
    /// The last install was interrupted and the previous files need to be put back.
    Interrupted,
    /// FableExt is installed.
    Installed,
}

/// Short answer to "how is FableExt set up here?".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FableExtStatus {
    /// Overall state.
    pub state: InstalledState,
    /// Installed version, when the files on disk identify it.
    pub version: Option<ReleaseVersion>,
    /// FableExt is switched off with Play Vanilla or Clean Vanilla Restore.
    pub bypassed: bool,
    /// Newer version found the last time the player checked GitHub.
    pub update_available: Option<ReleaseVersion>,
    /// Another mod's `version.dll` is in the way.
    pub other_mod_loader: bool,
}

/// What occupies a `version.dll` slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Empty,
    FableExt,
    OtherMod,
}

#[derive(Debug, Clone, Copy)]
struct Loaders {
    active: Slot,
    parked: Slot,
    unmounted: bool,
}

impl Loaders {
    fn read(root: &Path) -> Result<Self, String> {
        let slot = |name: &str| -> Result<Slot, String> {
            let path = root.join(name);
            Ok(if !swap::plain_file_exists(&path)? {
                Slot::Empty
            } else if is_fableext_loader(&path)? {
                Slot::FableExt
            } else {
                Slot::OtherMod
            })
        };
        Ok(Self {
            active: slot(LOADER)?,
            parked: slot(LOADER_PARKED)?,
            unmounted: vanilla_restore::is_unmounted(&root.join("FableExtMods")),
        })
    }

    /// FableExt is switched off: a new loader belongs in the parked slot, where Play Modded and
    /// "Restore version.dll" expect it.
    fn bypassed(self) -> bool {
        self.active == Slot::Empty && (self.parked != Slot::Empty || self.unmounted)
    }

    fn target(self) -> &'static str {
        if self.bypassed() {
            LOADER_PARKED
        } else {
            LOADER
        }
    }

    fn other_mod_slots(self) -> Vec<&'static str> {
        [(self.active, LOADER), (self.parked, LOADER_PARKED)]
            .into_iter()
            .filter(|(slot, _)| *slot == Slot::OtherMod)
            .map(|(_, name)| name)
            .collect()
    }

    /// Puts `source` into the right slot and clears the other one, so no old copy stays behind.
    fn moves(self, source: String) -> Vec<Move> {
        [(self.active, LOADER), (self.parked, LOADER_PARKED)]
            .into_iter()
            .filter(|(slot, name)| *slot != Slot::Empty || *name == self.target())
            .map(|(slot, name)| Move {
                target: name.to_owned(),
                source: (name == self.target()).then(|| source.clone()),
                had_old: slot != Slot::Empty,
            })
            .collect()
    }
}

/// Whether the file is FableExt's loader. An empty file counts too: that is what antivirus
/// software leaves behind, and there is nothing of another mod in it to protect.
fn is_fableext_loader(path: &Path) -> Result<bool, String> {
    let len = fs::File::open(path)
        .and_then(|f| f.metadata())
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?
        .len();
    Ok(len == 0 || is_fablex_proxy(path))
}

/// The folder with the game's `.exe`, also when the app was pointed at `FableExtMods` itself.
#[must_use]
pub fn game_root(game_dir: &Path) -> Option<PathBuf> {
    let is_mods_dir = game_dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("FableExtMods"));
    let root = if is_mods_dir {
        game_dir.parent()?
    } else {
        game_dir
    };
    bootstrap::has_game_executable(root).then(|| root.to_path_buf())
}

/// Size and date of each file [`read_status`] looks at.
pub(crate) type StatusFingerprint = Vec<Option<(u64, SystemTime)>>;

/// Files whose size or date changes whenever [`read_status`] could give another answer.
pub(crate) fn status_fingerprint(root: &Path) -> StatusFingerprint {
    [
        LOADER,
        LOADER_PARKED,
        "winhttp.dll",
        CORE_DLL,
        SUMS_FILE,
        INSTALL_NOTES,
        RECORD_FILE,
        "FableExtMods/_fableext/pending.json",
        "FableExtMods/_runtime/fmm-vanilla-restore.json",
    ]
    .iter()
    .map(|rel| {
        let meta = fs::metadata(root.join(rel)).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    })
    .collect()
}

/// Works out what is installed in `root` from the files on disk.
#[must_use]
pub fn read_status(root: &Path) -> FableExtStatus {
    let loaders = Loaders::read(root).ok();
    let has_core = root.join(CORE_DLL).is_file();
    let has_loader = loaders
        .is_some_and(|l| l.active == Slot::FableExt || l.parked == Slot::FableExt)
        || has_fallback_loader(root);
    let state = if swap::has_pending(root) {
        InstalledState::Interrupted
    } else {
        match (has_core, has_loader) {
            (true, true) => InstalledState::Installed,
            (false, false) => InstalledState::NotInstalled,
            _ => InstalledState::Incomplete,
        }
    };
    FableExtStatus {
        state,
        version: has_core.then(|| installed_version(root)).flatten(),
        bypassed: has_core && loaders.is_some_and(Loaders::bypassed),
        update_available: None,
        other_mod_loader: loaders.is_some_and(|l| l.active == Slot::OtherMod),
    }
}

fn has_fallback_loader(root: &Path) -> bool {
    let path = root.join("winhttp.dll");
    path.is_file() && is_fablex_proxy(&path)
}

/// The app's own record counts while it still describes the core file on disk. For an install made
/// by hand, `INSTALL.txt` counts while the core file matches the checksums shipped with it.
fn installed_version(root: &Path) -> Option<ReleaseVersion> {
    let core = sha256_file_hex(&root.join(CORE_DLL)).ok()?;
    let record = fs::read(root.join(RECORD_FILE))
        .ok()
        .and_then(|raw| serde_json::from_slice::<InstallRecord>(&raw).ok());
    if let Some(record) = record.filter(|r| r.core_sha256 == core) {
        return ReleaseVersion::parse_tag(&record.version);
    }
    let sums = parse_sums(&fs::read_to_string(root.join(SUMS_FILE)).ok()?).ok()?;
    (sums.get(CORE_DLL) == Some(&core))
        .then(|| notes_version(&root.join(INSTALL_NOTES)))
        .flatten()
}

/// Whether the game (or a file FableExt has to replace) is in use. See the module's known gap.
fn check_game_closed(root: &Path) -> Result<(), String> {
    let in_use = |rel: &str| {
        // Opened, never written. Windows refuses this while the file is loaded.
        OpenOptions::new()
            .write(true)
            .open(root.join(rel))
            .is_err_and(|e| swap::is_in_use(&e))
    };
    if is_game_running(&root.join("FableExtMods"))
        || in_use(LOADER)
        || GAME_EXES.iter().any(|exe| in_use(exe))
    {
        return Err("Fable is running. Close the game, then try again. Nothing was changed.".to_owned());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// What the confirmation shows.

/// What to do with a `version.dll` that belongs to another mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherModChoice {
    /// Rename it to `version_chain.dll`, which FableExt loads as well.
    KeepWorking,
    /// Take it out of use. A copy is kept.
    Replace,
}

/// What an install would touch in the game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPreview {
    /// Existing files that would be replaced.
    pub replaces: Vec<String>,
    /// `version.dll` files that belong to another mod.
    pub other_mod_files: Vec<String>,
    /// Whether [`OtherModChoice::KeepWorking`] is possible.
    pub can_keep_other_mod: bool,
    /// FableExt is switched off now and stays off.
    pub bypassed: bool,
}

fn checked_root(root: &Path) -> Result<(), String> {
    if !bootstrap::has_game_executable(root) {
        return Err("Choose the folder that contains Fable.exe first.".to_owned());
    }
    swap::require_plain_dir(root)?;
    if has_fallback_loader(root) {
        return Err("This game folder uses FableExt's fallback file winhttp.dll. Together with version.dll it would start FableExt twice. Move winhttp.dll out of the game folder, then try again.".to_owned());
    }
    Ok(())
}

/// Looks at the game folder without changing it. `files` is the zip's file list when it is known.
pub fn preview_install(root: &Path, files: Option<&[String]>) -> Result<InstallPreview, String> {
    checked_root(root)?;
    let loaders = Loaders::read(root)?;
    let other_mod_files: Vec<String> = loaders
        .other_mod_slots()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut candidates: Vec<String> = match files {
        Some(files) => files.to_vec(),
        None => files_on_disk(root),
    };
    candidates.push(LOADER_PARKED.to_owned());
    candidates.sort();
    candidates.dedup();
    let mut replaces = Vec::new();
    for rel in candidates {
        if (rel == LOADER_PARKED || is_replaceable(root, &rel))
            && swap::plain_file_exists(&root.join(&rel))?
        {
            replaces.push(rel);
        }
    }
    Ok(InstallPreview {
        replaces,
        can_keep_other_mod: other_mod_files.len() == 1 && !root.join(CHAIN_DLL).exists(),
        other_mod_files,
        bypassed: loaders.bypassed(),
    })
}

/// FableExt's own files already in the game folder.
fn files_on_disk(root: &Path) -> Vec<String> {
    let mut found = vec![LOADER.to_owned(), INSTALL_NOTES.to_owned()];
    for dir in ["FableExtMods", "FableExtMods/_bin", "FableExtMods/licenses"] {
        let Ok(entries) = fs::read_dir(root.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let rel = format!("{dir}/{}", entry.file_name().to_string_lossy());
            if is_runtime_target(&rel) {
                found.push(rel);
            }
        }
    }
    found
}

/// Leaves alone what belongs to the player: anything in `_config`, and an `INSTALL.txt` that is
/// not FableExt's. The fallback loader is never put in place.
fn is_replaceable(root: &Path, rel: &str) -> bool {
    match rel {
        FALLBACK_LOADER | EXAMPLE_CONFIG => false,
        INSTALL_NOTES => notes_version(&root.join(rel)).is_some(),
        _ => is_runtime_target(rel),
    }
}

// ---------------------------------------------------------------------------------------
// Installing.

/// Which file to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallSource {
    /// Download this release.
    GitHub(FableExtRelease),
    /// Use a zip the player already has.
    LocalZip(LocalZip),
}

/// How a local zip compares with the file published on GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubCheck {
    /// Nobody compared it.
    NotChecked,
    /// It is the published file.
    Matches,
    /// It is a different file. It is not installed.
    Differs,
}

/// A zip picked by the player that passed the checks that work without GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalZip {
    /// Where the zip is.
    pub path: PathBuf,
    /// Version it says it is.
    pub version: ReleaseVersion,
    /// Its SHA-256, compared again right before installing.
    pub sha256: String,
    /// Its size in bytes.
    pub size: u64,
    /// Files in it.
    pub files: Vec<String>,
    /// Result of the comparison with GitHub, if the player asked for one.
    pub github: GitHubCheck,
}

/// What an install or "go back" did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupOutcome {
    /// Version now in the game folder, when known.
    pub version: Option<ReleaseVersion>,
    /// FableExt is still switched off (Play Vanilla or Clean Vanilla Restore).
    pub bypassed: bool,
    /// Where the copy of another mod's `version.dll` went.
    pub other_mod_copies: Vec<PathBuf>,
}

/// Progress reported from the worker thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Reading the published checksum.
    ReadingChecksum,
    /// Downloading the zip.
    Downloading,
    /// Unpacking and checking.
    Checking,
    /// Replacing files. This part is short and cannot be cancelled.
    Replacing,
}

impl Progress {
    /// Text shown to the player.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadingChecksum => "Reading the published checksum…",
            Self::Downloading => "Downloading FableExt…",
            Self::Checking => "Unpacking and checking the files…",
            Self::Replacing => "Putting the files in place…",
        }
    }
}

/// How a job talks to the window.
pub struct JobControl<'a> {
    /// Set when the player cancels.
    pub cancel: &'a CancelFlag,
    /// Called when the job enters another phase.
    pub progress: &'a dyn Fn(Progress),
}

impl fmt::Debug for JobControl<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobControl").finish_non_exhaustive()
    }
}

/// A private folder in the user's temp directory, removed on drop.
struct TempFolder(PathBuf);

impl TempFolder {
    fn create() -> Result<Self, String> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "fmm-fableext-{}-{nanos:x}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).map_err(|e| format!("Could not create a temporary folder: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Asks GitHub which release to offer. `None` means nothing is published yet.
pub fn find_release(
    backend: &dyn FableExtBackend,
    installed: Option<&ReleaseVersion>,
    cancel: &CancelFlag,
) -> Result<Option<FableExtRelease>, String> {
    let releases = parse_releases(&backend.releases_json(cancel)?)?;
    cancel.check()?;
    Ok(pick_release(&releases, installed).cloned())
}

/// Checks a zip the player picked. The game folder is not touched.
pub fn inspect_local_zip(path: &Path, cancel: &CancelFlag) -> Result<LocalZip, String> {
    let size = fs::metadata(path)
        .map_err(|e| format!("Could not open {}: {e}", path.display()))?
        .len();
    if size > MAX_RUNTIME_ZIP_BYTES {
        return Err("This file is far larger than a FableExt runtime zip.".to_owned());
    }
    let sha256 = sha256_file_hex(path).map_err(|e| format!("Could not read the zip: {e}"))?;
    cancel.check()?;
    let temp = TempFolder::create()?;
    let bundle = unpack_bundle(path, temp.0.join("files"))?;
    cancel.check()?;
    Ok(LocalZip {
        path: path.to_path_buf(),
        version: bundle.version,
        sha256,
        size,
        files: bundle.files,
        github: GitHubCheck::NotChecked,
    })
}

/// Compares a local zip with the checksum published for its version.
pub fn compare_with_github(
    backend: &dyn FableExtBackend,
    zip: &LocalZip,
    cancel: &CancelFlag,
) -> Result<LocalZip, String> {
    let releases = parse_releases(&backend.releases_json(cancel)?)?;
    let release = releases
        .iter()
        .find(|r| r.version == zip.version)
        .ok_or_else(|| {
            format!(
                "GitHub has no published FableExt {}, so this zip could not be compared.",
                zip.version
            )
        })?;
    let expected = published_hash(backend, release, cancel)?;
    Ok(LocalZip {
        github: if expected == zip.sha256 {
            GitHubCheck::Matches
        } else {
            GitHubCheck::Differs
        },
        ..zip.clone()
    })
}

/// Test seams for the file swap.
struct Hooks<'a> {
    step: &'a mut dyn FnMut(&str) -> Result<(), String>,
    crash_on_error: bool,
}

/// Installs `source` into the game folder `root`, or changes nothing and says why.
///
/// `other_mod` answers what happens to another mod's `version.dll`; without an answer the install
/// stops when it finds one.
pub fn install(
    backend: Option<&dyn FableExtBackend>,
    root: &Path,
    source: &InstallSource,
    other_mod: Option<OtherModChoice>,
    job: &JobControl<'_>,
) -> Result<SetupOutcome, String> {
    install_with_hooks(
        backend,
        root,
        source,
        other_mod,
        job,
        Hooks {
            step: &mut |_| Ok(()),
            crash_on_error: false,
        },
    )
}

fn install_with_hooks(
    backend: Option<&dyn FableExtBackend>,
    root: &Path,
    source: &InstallSource,
    other_mod: Option<OtherModChoice>,
    job: &JobControl<'_>,
    hooks: Hooks<'_>,
) -> Result<SetupOutcome, String> {
    checked_root(root)?;
    check_game_closed(root)?;

    let temp = TempFolder::create()?;
    let (zip, sha256, version, checked) = match source {
        InstallSource::GitHub(release) => {
            let backend = backend.ok_or("Downloads are not available in this build.")?;
            // The checksum comes first: without one there is no point in downloading.
            (job.progress)(Progress::ReadingChecksum);
            let expected = published_hash(backend, release, job.cancel)?;
            job.cancel.check()?;
            (job.progress)(Progress::Downloading);
            let zip = temp.0.join("runtime.zip");
            backend.download(&release.asset_url, release.asset_size, &zip, job.cancel)?;
            (zip, expected, &release.version, true)
        }
        InstallSource::LocalZip(local) if local.github == GitHubCheck::Differs => {
            return Err("This zip is not the file published on GitHub, so it was not installed.".to_owned());
        }
        InstallSource::LocalZip(local) => (
            local.path.clone(),
            local.sha256.clone(),
            &local.version,
            local.github == GitHubCheck::Matches,
        ),
    };
    job.cancel.check()?;
    (job.progress)(Progress::Checking);
    let actual = sha256_file_hex(&zip).map_err(|e| format!("Could not read the zip: {e}"))?;
    if actual != sha256 {
        return Err(match source {
            InstallSource::GitHub(_) => "The download does not match the checksum published on GitHub. It may be damaged or tampered with. Nothing was installed.",
            InstallSource::LocalZip(_) => "The zip changed since it was checked. Choose it again.",
        }
        .to_owned());
    }

    let mut lock = OperationLock::take(root)?;
    swap::recover(root, &mut lock)?;
    swap::remove_stale_runs(root);
    let run_dir = RunDir::create(root)?;
    let bundle = unpack_bundle(&zip, run_dir.new_dir())?;
    if &bundle.version != version {
        return Err(format!(
            "The zip says it is FableExt {}, not {version}. Nothing was installed.",
            bundle.version
        ));
    }

    let from = installed_version(root);
    let mut journal = Journal::new(&run_dir.name);
    journal.from_version = from.as_ref().map(ToString::to_string);
    journal.to_version = Some(version.to_string());
    let mut expected = BTreeMap::new();
    let mut add = |rel: &str| {
        if let Some(hash) = bundle.sums.get(rel) {
            expected.insert(rel.to_owned(), hash.clone());
        }
        journal.moves.push(Move {
            target: rel.to_owned(),
            source: Some(run_dir.staged_rel(rel)),
            had_old: false,
        });
    };
    for rel in bundle.files.iter().filter(|f| *f != LOADER) {
        let missing_optional = matches!(rel.as_str(), EXAMPLE_CONFIG | INSTALL_NOTES)
            && !swap::plain_file_exists(&root.join(rel))?;
        if missing_optional || is_replaceable(root, rel) {
            add(rel);
        }
    }
    let record = InstallRecord {
        schema: 1,
        version: version.to_string(),
        archive_sha256: sha256,
        checked_against_github: checked,
        core_sha256: bundle.sums[CORE_DLL].clone(),
        installed_unix_secs: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    };
    let staged_record = bundle.dir.join(RECORD_FILE);
    serde_json::to_vec_pretty(&record)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            fs::create_dir_all(bundle.dir.join(STATE_DIR))?;
            fs::write(&staged_record, bytes)
        })
        .map_err(|e| format!("Could not write the install record: {e}"))?;
    add(RECORD_FILE);

    let loaders = Loaders::read(root)?;
    let others = loaders.other_mod_slots();
    if !others.is_empty() {
        let choice = other_mod.ok_or_else(|| {
            format!(
                "{} in the game folder belongs to another mod. Choose what to do with it first.",
                others.join(" and ")
            )
        })?;
        if choice == OtherModChoice::KeepWorking {
            if others.len() != 1 || swap::plain_file_exists(&root.join(CHAIN_DLL))? {
                return Err("The other mod's version.dll cannot be kept working automatically, because version_chain.dll is already taken.".to_owned());
            }
            fs::copy(root.join(others[0]), bundle.dir.join(CHAIN_DLL))
                .map_err(|e| format!("Could not copy the other mod's file: {e}"))?;
            add(CHAIN_DLL);
        }
        for slot in &others {
            journal.set_aside.push((
                (*slot).to_owned(),
                format!("{STATE_DIR}/other-mods/{}-{slot}", run_dir.name),
            ));
        }
    }
    expected.insert(loaders.target().to_owned(), bundle.sums[LOADER].clone());
    journal
        .moves
        .extend(loaders.moves(run_dir.staged_rel(LOADER)));

    // Reinstalling the same version must not push the older version out of "go back".
    let keep_previous = from.as_ref() == Some(version) && previous_version(root).is_some();
    let copies = journal
        .set_aside
        .iter()
        .map(|(_, copy)| root.join(copy))
        .collect();
    finish(root, &lock, run_dir, journal, &expected, keep_previous, job, hooks)?;
    Ok(SetupOutcome {
        version: Some(version.clone()),
        bypassed: loaders.bypassed(),
        other_mod_copies: copies,
    })
}

#[allow(clippy::too_many_arguments)]
fn finish(
    root: &Path,
    lock: &OperationLock,
    run_dir: RunDir,
    journal: Journal,
    expected: &BTreeMap<String, String>,
    keep_previous: bool,
    job: &JobControl<'_>,
    hooks: Hooks<'_>,
) -> Result<(), String> {
    swap::run(
        root,
        lock,
        run_dir,
        journal,
        SwapOptions {
            expected,
            keep_previous,
            before_swap: &mut || {
                job.cancel.check()?;
                (job.progress)(Progress::Replacing);
                check_game_closed(root)
            },
            hook: hooks.step,
            crash_on_error: hooks.crash_on_error,
        },
    )?;
    // FableExt is installed at this point; missing empty folders are created again on demand.
    let _ = bootstrap::bootstrap_layout(root);
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Going back.

/// The version kept for "Go back to the previous FableExt version".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviousVersion {
    /// Its version, when it was known.
    pub version: Option<ReleaseVersion>,
}

/// Whether there is a complete earlier version to go back to.
#[must_use]
pub fn previous_version(root: &Path) -> Option<PreviousVersion> {
    let journal = swap::previous(root)?;
    let complete = journal.moves.iter().any(|m| m.had_old && m.target == CORE_DLL)
        && journal
            .moves
            .iter()
            .filter(|m| m.had_old)
            .all(|m| root.join(journal.backup_rel(&m.target)).is_file())
        && swap::kept_loader(root, &journal).is_some();
    complete.then(|| PreviousVersion {
        version: journal
            .from_version
            .as_deref()
            .and_then(ReleaseVersion::parse_tag),
    })
}

/// Swaps the kept version back in. The current one is kept in turn.
pub fn go_back(root: &Path, job: &JobControl<'_>) -> Result<SetupOutcome, String> {
    go_back_with_hooks(
        root,
        job,
        Hooks {
            step: &mut |_| Ok(()),
            crash_on_error: false,
        },
    )
}

fn go_back_with_hooks(
    root: &Path,
    job: &JobControl<'_>,
    hooks: Hooks<'_>,
) -> Result<SetupOutcome, String> {
    checked_root(root)?;
    check_game_closed(root)?;
    (job.progress)(Progress::Checking);
    let mut lock = OperationLock::take(root)?;
    swap::recover(root, &mut lock)?;
    swap::remove_stale_runs(root);
    let gone = || "There is no complete earlier FableExt version to go back to.".to_owned();
    let version = previous_version(root).ok_or_else(gone)?.version;
    let kept = swap::previous(root).ok_or_else(gone)?;
    let loader = swap::kept_loader(root, &kept).ok_or_else(gone)?;
    let loaders = Loaders::read(root)?;
    if !loaders.other_mod_slots().is_empty() {
        return Err("version.dll in the game folder now belongs to another mod, so it was left alone. Install FableExt again to choose what to do with it.".to_owned());
    }

    let run_dir = RunDir::create(root)?;
    let mut journal = Journal::new(&run_dir.name);
    journal.from_version = installed_version(root).map(|v| v.to_string());
    journal.to_version = version.as_ref().map(ToString::to_string);
    let mut expected = BTreeMap::new();
    let mut expect = |target: &str, source: &str| -> Result<(), String> {
        let hash = sha256_file_hex(&root.join(source))
            .map_err(|e| format!("Could not read the kept copy of {target}: {e}"))?;
        expected.insert(target.to_owned(), hash);
        Ok(())
    };
    for m in &kept.moves {
        // Another mod's file and the player's settings are not part of a FableExt version.
        if is_loader_slot(&m.target) || m.target == CHAIN_DLL || m.target == EXAMPLE_CONFIG {
            continue;
        }
        let source = m.had_old.then(|| kept.backup_rel(&m.target));
        if let Some(source) = &source {
            expect(&m.target, source)?;
        }
        journal.moves.push(Move {
            target: m.target.clone(),
            source,
            had_old: false,
        });
    }
    expect(loaders.target(), &loader)?;
    journal.moves.extend(loaders.moves(loader));
    finish(root, &lock, run_dir, journal, &expected, false, job, hooks)?;
    Ok(SetupOutcome {
        version,
        bypassed: loaders.bypassed(),
        other_mod_copies: Vec::new(),
    })
}

/// Puts the previous files back after an install was interrupted by a crash or power cut.
pub fn repair_interrupted(root: &Path) -> Result<(), String> {
    check_game_closed(root)?;
    let mut lock = OperationLock::take(root)?;
    swap::recover(root, &mut lock).map(|_| ())
}

#[cfg(test)]
mod tests;
