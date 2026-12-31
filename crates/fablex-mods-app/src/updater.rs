//! Verified updater primitives: semver comparison, pure-Rust SHA-256 checking,
//! GitHub Releases metadata parsing, and atomic Windows replace-with-backup staging.
//!
//! This module contains zero HTTP/TLS dependencies so `fablex-mods-app` stays strictly
//! network-free; desktop shells inject a concrete [`UpdateBackend`] (e.g. GitHub Releases over
//! Windows HTTPS) while tests inject deterministic mock backends.

use std::cmp::Ordering;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

/// Default GitHub `owner/repo` slug checked for official Fable Mod Manager releases.
pub const DEFAULT_GITHUB_REPO: &str = "fallenclocks/fable-mod-manager";

/// Metadata for a verified GitHub Release asset candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRelease {
    /// Git tag name (e.g. `"v0.2.0"`).
    pub tag_name: String,
    /// Parsed semantic version.
    pub version: Version,
    /// A build for testers: marked as a pre-release on GitHub, or by its version (`-alpha.1`).
    pub test_build: bool,
    /// Release title from GitHub (falls back to `tag_name`).
    pub title: String,
    /// Markdown release notes body.
    pub body: String,
    /// Browser URL to the release page on GitHub.
    pub html_url: String,
    /// Matched Windows archive filename (e.g. `"fable-mod-manager-v0.2.0-win64.zip"`).
    pub asset_name: String,
    /// HTTPS download URL for the release `.zip` archive.
    pub asset_download_url: String,
    /// Archive byte size reported by GitHub.
    pub asset_size_bytes: u64,
    /// HTTPS download URL for the companion `.sha256` manifest (required for verified auto-install).
    pub sha256_download_url: Option<String>,
    /// Optional RFC-3339 publication timestamp.
    pub published_at: Option<String>,
}

/// Outcome of checking the configured release feed against the running app version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    /// Running version is equal to or newer than the latest published release.
    UpToDate {
        /// Currently running version.
        current: Version,
    },
    /// A strictly newer release is available for download and verification.
    UpdateAvailable {
        /// The newest finished version. The newest test build only when there is no newer finished
        /// version and the player already uses a test build.
        release: Box<RemoteRelease>,
        /// A test build that is newer still, for a player who already uses one.
        test_build: Option<Box<RemoteRelease>>,
    },
}

/// Result of verifying, extracting, and atomically installing a self-update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledUpdate {
    /// Newly installed version.
    pub version: Version,
    /// Path to the updated executable on disk.
    pub exe_path: PathBuf,
    /// Path to the renamed previous executable (`*.old`), cleaned up on next startup.
    pub backup_path: Option<PathBuf>,
}

/// Pluggable transport backend injected by the desktop shell so `fablex-mods-app` stays
/// 100% free of HTTP/TLS crates.
pub trait UpdateBackend: Send + Sync {
    /// Configured `owner/repo` slug displayed to the user.
    fn repo_slug(&self) -> &str;

    /// Fetches the latest published release metadata and compares it against `current`.
    fn check_latest(&self, current: Version) -> Result<UpdateCheckOutcome, String>;

    /// Downloads `release`'s archive and companion `.sha256` checksum into `staging_dir`,
    /// returning `(archive_path, expected_sha256_hex)`.
    fn download_release(
        &self,
        release: &RemoteRelease,
        staging_dir: &Path,
    ) -> Result<(PathBuf, String), String>;

    /// Launches the newly replaced executable (typically passing `--after-update`).
    fn relaunch_exe(&self, exe_path: &Path) -> Result<(), String>;
}

/// Returns `true` when `url` uses HTTPS and points at an official GitHub release host.
#[must_use]
pub fn is_trusted_github_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    matches!(
        host,
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
            | "codeload.github.com"
    )
}

/// Picks what to offer from GitHub's list of releases (`/repos/<repo>/releases`).
///
/// Test builds are only offered to somebody who already uses one. Entries that cannot be installed
/// (drafts, no Windows zip, an address that is not GitHub's) are left out.
#[cfg(windows)]
pub fn pick_update(releases_json: &str, current: Version) -> Result<UpdateCheckOutcome, String> {
    let raw: serde_json::Value = serde_json::from_str(releases_json)
        .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
    let list = raw.as_array().ok_or_else(|| "GitHub sent an unexpected answer.".to_owned())?;
    let (tests, finished): (Vec<_>, Vec<_>) = list
        .iter()
        .filter_map(|r| parse_github_release(r).ok())
        .filter(|r| r.version.is_newer_than(&current))
        .partition(|r| r.test_build);
    let newest = |of: Vec<RemoteRelease>| {
        of.into_iter().max_by(|a, b| a.version.cmp(&b.version)).map(Box::new)
    };
    let finished = newest(finished);
    let test = if current.is_prerelease() { newest(tests) } else { None };
    Ok(match (finished, test) {
        (Some(release), test) => {
            let test_build = test.filter(|t| t.version.is_newer_than(&release.version));
            UpdateCheckOutcome::UpdateAvailable { release, test_build }
        }
        (None, Some(release)) => UpdateCheckOutcome::UpdateAvailable { release, test_build: None },
        (None, None) => UpdateCheckOutcome::UpToDate { current },
    })
}

/// Reads one entry of GitHub's release list.
#[cfg(windows)]
fn parse_github_release(val: &serde_json::Value) -> Result<RemoteRelease, String> {
    let flag = |name: &str| val.get(name).and_then(serde_json::Value::as_bool).unwrap_or(false);
    if flag("draft") {
        return Err("This release is still a draft.".to_owned());
    }

    let tag_name = val
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Release JSON is missing 'tag_name'.".to_owned())?
        .to_owned();
    let version = Version::parse(&tag_name)
        .ok_or_else(|| format!("Release tag '{tag_name}' is not a valid SemVer version."))?;

    let title = val
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| tag_name.clone(), str::to_owned);
    let body = val
        .get("body")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let html_url = val
        .get("html_url")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let published_at = val
        .get("published_at")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let assets = val
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Release JSON has no downloadable assets.".to_owned())?;

    // Prefer `fable-mod-manager-*-win64.zip`, then any `*-win64.zip`, then any `.zip`.
    let mut best_zip: Option<(u8, String, String, u64)> = None;
    let mut sha_assets: Vec<(String, String)> = Vec::new();
    for asset in assets {
        let Some(name) = asset.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(url) = asset
            .get("browser_download_url")
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let size = asset
            .get("size")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".sha256") {
            sha_assets.push((name.to_owned(), url.to_owned()));
            continue;
        }
        if !lower.ends_with(".zip") {
            continue;
        }
        let rank = if lower.contains("fable-mod-manager") && lower.contains("win64") {
            3
        } else if lower.contains("win64") {
            2
        } else {
            1
        };
        if best_zip.as_ref().is_none_or(|(best_r, _, _, _)| rank > *best_r) {
            best_zip = Some((rank, name.to_owned(), url.to_owned(), size));
        }
    }

    let (_, asset_name, asset_download_url, asset_size_bytes) = best_zip.ok_or_else(|| {
        format!("Release {tag_name} does not attach a Windows .zip archive yet.")
    })?;

    if !is_trusted_github_url(&asset_download_url) {
        return Err(format!(
            "Refusing untrusted archive download URL: {asset_download_url}"
        ));
    }

    let expected_sha_name = format!("{asset_name}.sha256");
    let sha256_download_url = sha_assets
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(&expected_sha_name))
        .or_else(|| sha_assets.first())
        .map(|(_, url)| url.clone());

    if let Some(ref sha_url) = sha256_download_url {
        if !is_trusted_github_url(sha_url) {
            return Err(format!(
                "Refusing untrusted checksum download URL: {sha_url}"
            ));
        }
    }

    Ok(RemoteRelease {
        tag_name,
        test_build: flag("prerelease") || version.is_prerelease(),
        version,
        title,
        body,
        html_url,
        asset_name,
        asset_download_url,
        asset_size_bytes,
        sha256_download_url,
        published_at,
    })
}

/// Removes any leftover `<exe>.old` binary renamed during a previous live self-update.
///
/// Safe and silent no-op if no `.old` file exists or if it is still locked.
pub fn cleanup_old_exe_backup(current_exe: &Path) {
    let old_path = old_backup_path(current_exe);
    if old_path.is_file() {
        let _ = fs::remove_file(&old_path);
    }
}

fn old_backup_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

/// Verifies `zip_path` against `expected_sha256`, extracts the new executable safely into a
/// sibling staging folder on the same volume, and atomically swaps `current_exe` using Windows'
/// running-binary rename (`<exe>.old`).
#[cfg(windows)]
pub fn stage_and_apply_zip_update(
    zip_path: &Path,
    expected_sha256: &str,
    current_exe: &Path,
    version: Version,
) -> Result<InstalledUpdate, String> {
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Refusing auto-update without a valid 64-character SHA-256 digest.".to_owned());
    }
    let matched = verify_sha256(zip_path, &expected)
        .map_err(|e| format!("Could not hash downloaded update archive: {e}"))?;
    if !matched {
        return Err("SHA-256 checksum mismatch — downloaded archive may be corrupted or tampered with. Update aborted.".to_owned());
    }

    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "Could not determine installation folder for current executable.".to_owned())?;
    let exe_name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("fable-mod-manager.exe");

    let stage_dir = exe_dir.join(format!(".fmm-update-stage-{}", std::process::id()));
    let _ = fs::remove_dir_all(&stage_dir);
    let extract_res = fablex_install::extract_zip_prefix(zip_path, "", &stage_dir)
        .map_err(|e| format!("Could not extract update archive: {e}"));
    if let Err(err) = extract_res {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    let Some(staged_exe) = find_staged_executable(&stage_dir, exe_name) else {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(format!(
            "Update archive did not contain '{exe_name}' or 'fable-mod-manager.exe'."
        ));
    };

    let backup_path = old_backup_path(current_exe);
    let _ = fs::remove_file(&backup_path);

    let had_existing = current_exe.is_file();
    if had_existing {
        if let Err(err) = fs::rename(current_exe, &backup_path) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(format!(
                "Could not prepare running executable for swap (check folder write permissions): {err}"
            ));
        }
    }

    if let Err(err) = fs::rename(&staged_exe, current_exe) {
        if had_existing {
            let _ = fs::rename(&backup_path, current_exe);
        }
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(format!("Could not install updated executable: {err}"));
    }

    // Best-effort refresh of the files from the zip next to the executable. Only those that are
    // there: the executable may be on its own, in a folder with other things such as Downloads.
    if let Some(staged_root) = staged_exe.parent() {
        for companion in [
            "THIRD-PARTY-NOTICES.html",
            "README.md",
            "LICENSE",
            "LICENSE-MIT",
            "LICENSE-MPL-2.0",
            "THIRD-PARTY.md",
        ] {
            let src = staged_root.join(companion);
            let own = exe_dir.join(companion);
            // Any folder can have a README. Ours came with the notices.
            let came_with_the_zip = exe_dir.join("THIRD-PARTY-NOTICES.html").is_file();
            if came_with_the_zip && own.is_file() && src.is_file() {
                let _ = fs::copy(&src, own);
            }
        }
    }

    let _ = fs::remove_dir_all(&stage_dir);
    Ok(InstalledUpdate {
        version,
        exe_path: current_exe.to_path_buf(),
        backup_path: had_existing.then_some(backup_path),
    })
}

#[cfg(windows)]
fn find_staged_executable(stage_dir: &Path, exe_name: &str) -> Option<PathBuf> {
    let candidates = [exe_name, "fable-mod-manager.exe"];
    for name in candidates {
        let direct = stage_dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
    }
    // Check one directory level deep (in case the zip wraps files in a top folder).
    let entries = fs::read_dir(stage_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            for name in candidates {
                let nested = path.join(name);
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }
    None
}

/// One part of a pre-release suffix, such as `alpha` or `1`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PreId {
    // Numbers sort before text, as semver asks.
    Number(u64),
    Text(String),
}

/// Parsed `major.minor.patch` version with an optional pre-release suffix such as `-alpha.1`.
/// Sorts as semver asks: `0.1.0-alpha.2` < `0.1.0-alpha.10` < `0.1.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Major version component.
    pub major: u32,
    /// Minor version component.
    pub minor: u32,
    /// Patch version component.
    pub patch: u32,
    pre: Vec<PreId>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            // A finished version is newer than its own pre-releases.
            .then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty()))
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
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

impl Version {
    /// The version of this app.
    #[must_use]
    pub fn running() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("Cargo only accepts semver versions")
    }

    /// Parse `"0.1.0"`, `"v0.1.0"` or `"0.1.0-alpha.1"`. Build details after a `+` are ignored.
    /// Mods use this too, so an unusual suffix is taken as it is.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let clean = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        let clean = clean.split('+').next().unwrap_or(clean);
        let (core, pre) = clean.split_once('-').unwrap_or((clean, ""));
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        let pre = pre.split('.').filter(|id| !id.is_empty()).map(|id| match id.parse() {
            Ok(n) if id.bytes().all(|b| b.is_ascii_digit()) => PreId::Number(n),
            _ => PreId::Text(id.to_owned()),
        });
        Some(Self { major, minor, patch, pre: pre.collect() })
    }

    /// Whether this is a pre-release (`-alpha.1`, `-rc.2`, ...).
    #[must_use]
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }

    /// This version for players and support reports, such as `0.1.0-alpha.1 (pre-alpha)`. The word
    /// comes from `release-stage.txt`, which the release workflow reads too.
    #[must_use]
    pub fn label(&self) -> String {
        let stage = include_str!("../../../release-stage.txt").trim();
        if self.is_prerelease() { format!("{self} ({stage})") } else { self.to_string() }
    }

    /// Returns true if `self` is strictly newer than `current`.
    #[must_use]
    pub fn is_newer_than(&self, current: &Self) -> bool {
        self > current
    }
}

/// Compute lowercase hex SHA-256 digest of a file using streaming 64 KiB reads.
pub fn sha256_file_hex(path: &Path) -> io::Result<String> {
    sha256_file_hex_until(path, &|| false)
}

/// Like [`sha256_file_hex`], but gives up with [`ErrorKind::Interrupted`] once `stop` says so.
pub(crate) fn sha256_file_hex_until(path: &Path, stop: &dyn Fn() -> bool) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if stop() {
            return Err(ErrorKind::Interrupted.into());
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

/// The SHA-256 digest of `bytes`.
#[cfg(windows)]
pub(crate) fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let hex = hasher.finalize_hex();
    std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap_or_default())
}

/// Verify that `path` matches `expected_hex` (case-insensitive).
pub fn verify_sha256(path: &Path, expected_hex: &str) -> io::Result<bool> {
    let actual = sha256_file_hex(path)?;
    let expected = expected_hex.trim().to_ascii_lowercase();
    Ok(actual == expected)
}

/// Parse a standard `<sha256>  <filename>` `.sha256` manifest file.
#[must_use]
pub fn parse_sha256_manifest(content: &str, filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && name.eq_ignore_ascii_case(filename)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Minimal FIPS 180-4 SHA-256 implementation (zero external dependencies).
#[derive(Debug, Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    /// Creates a new SHA-256 streaming hasher.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    /// Feeds additional bytes into the hash state.
    pub fn update(&mut self, mut input: &[u8]) {
        self.total_len += input.len() as u64;
        while !input.is_empty() {
            let take = (64 - self.buf_len).min(input.len());
            self.buffer[self.buf_len..self.buf_len + take].copy_from_slice(&input[..take]);
            self.buf_len += take;
            input = &input[take..];
            if self.buf_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
    }

    /// Finalizes the digest and returns a 64-character lowercase hex string.
    #[must_use]
    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len * 8;
        self.buffer[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buffer[self.buf_len..].fill(0);
            let block = self.buffer;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buffer[self.buf_len..56].fill(0);
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            out.push_str(&format!("{word:08x}"));
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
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
                "fmm-upd-{}-{}",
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
    fn compares_semver_versions() {
        let cur = Version::parse("v0.1.0").unwrap();
        let next = Version::parse("0.2.0").unwrap();
        assert!(next.is_newer_than(&cur));
        assert!(!cur.is_newer_than(&next));
    }

    #[test]
    fn versions_with_a_suffix_sort_before_the_finished_one() {
        let sorted = [
            "0.0.9", "0.1.0-1", "0.1.0-alpha", "0.1.0-alpha.1", "0.1.0-alpha.2", "0.1.0-alpha.10",
            "0.1.0-alpha.beta", "0.1.0-beta.1", "0.1.0-rc.1", "0.1.0", "0.1.1-alpha.1", "0.1.1",
            "0.10.0", "1.0.0",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                let (a, b) = (Version::parse(a).unwrap(), Version::parse(b).unwrap());
                assert_eq!(a.cmp(&b), i.cmp(&j), "{a} {b}");
            }
            assert_eq!(Version::parse(a).unwrap().to_string(), *a);
        }
        let of = |v: &str| Version::parse(v).unwrap();
        assert_eq!(of("v1.2.3+build-7"), of("1.2.3"), "build details do not count");
        assert_eq!(of("1.2.3-"), of("1.2.3"));
        assert_eq!(of("1.2.3.4"), of("1.2.3"));
        assert_eq!(of("1.2.3-hot_fix").to_string(), "1.2.3-hot_fix");
        assert!(["", "1.2", "1.2-rc.1", "x.1.2", "1.2.3x"].iter().all(|v| Version::parse(v).is_none()));
    }

    #[test]
    fn only_a_test_build_is_called_one() {
        assert_eq!(Version::parse("0.1.0-alpha.1").unwrap().label(), "0.1.0-alpha.1 (pre-alpha)");
        assert_eq!(Version::parse("0.1.0").unwrap().label(), "0.1.0");
        assert_eq!(Version::running().to_string(), env!("CARGO_PKG_VERSION"));
    }

    /// GitHub's entry for a version with its zip and checksum.
    #[cfg(windows)]
    fn entry(version: &str, draft: bool, prerelease: bool) -> serde_json::Value {
        let zip = format!("fable-mod-manager-v{version}-win64.zip");
        let base = format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases/download/v{version}");
        serde_json::json!({
            "tag_name": format!("v{version}"), "draft": draft, "prerelease": prerelease,
            "assets": [
                { "name": zip, "size": 9, "browser_download_url": format!("{base}/{zip}") },
                { "name": format!("{zip}.sha256"), "size": 9,
                  "browser_download_url": format!("{base}/{zip}.sha256") },
            ],
        })
    }

    /// The versions offered to somebody who uses `current`: the main one and the test build.
    #[cfg(windows)]
    fn offered(list: &[serde_json::Value], current: &str) -> (Option<String>, Option<String>) {
        let list = serde_json::Value::from(list.to_vec()).to_string();
        match pick_update(&list, Version::parse(current).unwrap()).unwrap() {
            UpdateCheckOutcome::UpToDate { .. } => (None, None),
            UpdateCheckOutcome::UpdateAvailable { release, test_build } => {
                (Some(release.version.to_string()), test_build.map(|t| t.version.to_string()))
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn test_builds_and_drafts_are_never_offered_with_a_finished_version() {
        let list = [
            entry("0.4.0", true, false),
            entry("0.3.0-alpha.1", false, true),
            // Somebody forgot to mark these two on GitHub, or marked a plain number.
            entry("0.3.0-alpha.2", false, false),
            entry("0.2.5", false, true),
        ];
        assert_eq!(offered(&list, "0.1.0"), (None, None));
        assert_eq!(offered(&[], "0.1.0"), (None, None));
        let mut list = list.to_vec();
        list.extend([entry("0.1.1", false, false), entry("0.2.0", false, false)]);
        assert_eq!(offered(&list, "0.1.0"), (Some("0.2.0".into()), None));
        assert_eq!(offered(&list, "0.2.0"), (None, None));
    }

    #[cfg(windows)]
    #[test]
    fn a_test_build_is_offered_the_finished_version_and_newer_test_builds() {
        let some = |v: &str| Some(v.to_owned());
        let mut list = vec![
            entry("0.1.0-alpha.10", false, true),
            entry("0.1.0-alpha.2", false, true),
            entry("0.1.0-alpha.11", true, true),
        ];
        assert_eq!(offered(&list, "0.1.0-alpha.1"), (some("0.1.0-alpha.10"), None));
        assert_eq!(offered(&list, "0.1.0-alpha.10"), (None, None));
        list.push(entry("0.1.0", false, false));
        assert_eq!(offered(&list, "0.1.0-alpha.1"), (some("0.1.0"), None));
        list.push(entry("0.2.0-alpha.1", false, true));
        assert_eq!(offered(&list, "0.1.0-alpha.1"), (some("0.1.0"), some("0.2.0-alpha.1")));
        assert_eq!(offered(&list, "0.2.0-alpha.1"), (None, None));
    }

    #[test]
    fn sha256_matches_fips_vectors() {
        let h_empty = Sha256::new().finalize_hex();
        assert_eq!(
            h_empty,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut h_abc = Sha256::new();
        h_abc.update(b"abc");
        assert_eq!(
            h_abc.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn finds_the_checksum_of_a_file_and_compares_it() {
        let scratch = Scratch::new();
        let staged = scratch.0.join("update.tmp");
        fs::write(&staged, b"abc").unwrap();

        let manifest =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  fable-mod-manager.zip\n";
        let expected = parse_sha256_manifest(manifest, "fable-mod-manager.zip").unwrap();
        assert!(verify_sha256(&staged, &expected).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn parses_github_release_and_rejects_untrusted_hosts() {
        let payload = r###"{
            "tag_name": "v0.2.0",
            "name": "Fable Mod Manager 0.2.0",
            "body": "## Highlights\n- Performance Benchmark\n- Official FM Logo",
            "html_url": "https://github.com/fallenclocks/fable-mod-manager/releases/tag/v0.2.0",
            "published_at": "2026-12-20T18:00:00Z",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "fable-mod-manager-v0.2.0-win64.zip",
                    "size": 14500000,
                    "browser_download_url": "https://github.com/fallenclocks/fable-mod-manager/releases/download/v0.2.0/fable-mod-manager-v0.2.0-win64.zip"
                },
                {
                    "name": "fable-mod-manager-v0.2.0-win64.zip.sha256",
                    "size": 105,
                    "browser_download_url": "https://github.com/fallenclocks/fable-mod-manager/releases/download/v0.2.0/fable-mod-manager-v0.2.0-win64.zip.sha256"
                }
            ]
        }"###;
        let parse = |raw: &str| parse_github_release(&serde_json::from_str(raw).unwrap());
        let rel = parse(payload).unwrap();
        assert!(!rel.test_build);
        assert_eq!(rel.version, Version::parse("0.2.0").unwrap());
        assert_eq!(rel.asset_name, "fable-mod-manager-v0.2.0-win64.zip");
        assert!(rel.sha256_download_url.is_some());

        // Reject untrusted / HTTP URLs
        let evil = payload.replace("https://github.com/", "http://evil.example/");
        assert!(parse(&evil).is_err());

        let pre = payload.replace("\"prerelease\": false", "\"prerelease\": true");
        assert!(parse(&pre).unwrap().test_build);
    }

    #[cfg(windows)]
    #[test]
    fn stages_verifies_and_swaps_zip_update_atomically() {
        let scratch = Scratch::new();
        let install_dir = scratch.0.join("app");
        fs::create_dir_all(&install_dir).unwrap();
        let current_exe = install_dir.join("fable-mod-manager.exe");
        fs::write(&current_exe, b"OLD_EXE_V1").unwrap();
        for file in ["THIRD-PARTY-NOTICES.html", "README.md"] {
            fs::write(install_dir.join(file), b"old").unwrap();
        }

        let zip_path = scratch.0.join("fable-mod-manager-v0.2.0-win64.zip");
        fablex_install::write_zip_entries(
            &zip_path,
            &[
                ("fable-mod-manager.exe".to_owned(), b"NEW_EXE_V2".to_vec()),
                ("README.md".to_owned(), b"# Updated Readme".to_vec()),
            ],
        )
        .unwrap();
        let good_sha = sha256_file_hex(&zip_path).unwrap();

        // Wrong checksum must be rejected without touching current_exe!
        let bad_sha = "0".repeat(64);
        assert!(stage_and_apply_zip_update(
            &zip_path,
            &bad_sha,
            &current_exe,
            Version::parse("0.2.0").unwrap()
        )
        .is_err());
        assert_eq!(fs::read(&current_exe).unwrap(), b"OLD_EXE_V1");

        // Valid checksum atomically swaps executable & updates README
        let installed = stage_and_apply_zip_update(
            &zip_path,
            &good_sha,
            &current_exe,
            Version::parse("0.2.0").unwrap(),
        )
        .unwrap();
        assert_eq!(fs::read(&current_exe).unwrap(), b"NEW_EXE_V2");
        assert_eq!(fs::read(install_dir.join("README.md")).unwrap(), b"# Updated Readme");
        let backup = installed.backup_path.unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"OLD_EXE_V1");

        // Startup cleanup removes the .old backup cleanly
        cleanup_old_exe_backup(&current_exe);
        assert!(!backup.exists());

        // On its own among other files, the program is all that changes.
        fs::remove_file(install_dir.join("THIRD-PARTY-NOTICES.html")).unwrap();
        fs::write(install_dir.join("README.md"), b"somebody else's").unwrap();
        let version = Version::parse("0.2.0").unwrap();
        stage_and_apply_zip_update(&zip_path, &good_sha, &current_exe, version).unwrap();
        assert_eq!(fs::read(install_dir.join("README.md")).unwrap(), b"somebody else's");
        let mut left: Vec<_> =
            fs::read_dir(&install_dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["README.md", "fable-mod-manager.exe", "fable-mod-manager.exe.old"]);
    }
}
