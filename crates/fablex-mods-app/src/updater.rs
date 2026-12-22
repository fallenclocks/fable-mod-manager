//! Verified updater primitives: semver comparison, pure-Rust SHA-256 checking,
//! GitHub Releases metadata parsing, and atomic Windows replace-with-backup staging.
//!
//! This module contains zero HTTP/TLS dependencies so `fablex-mods-app` stays strictly
//! network-free; desktop shells inject a concrete [`UpdateBackend`] (e.g. GitHub Releases over
//! Windows HTTPS) while tests inject deterministic mock backends.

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
        /// Latest version published upstream.
        latest: Version,
    },
    /// A strictly newer release is available for download and verification.
    UpdateAvailable(RemoteRelease),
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

/// Parses a GitHub Releases `/releases/latest` JSON payload into a validated [`RemoteRelease`].
///
/// Rejects draft/prerelease entries, missing Windows `.zip` assets, or non-HTTPS / untrusted
/// download URLs.
#[cfg(windows)]
pub fn parse_github_release_json(raw: &str) -> Result<RemoteRelease, String> {
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
    if val
        .get("draft")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return Err("Latest GitHub release is still a draft.".to_owned());
    }
    if val
        .get("prerelease")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
    {
        return Err("Latest GitHub release is marked as a prerelease.".to_owned());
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

    // Best-effort refresh of companion portable files shipped alongside the executable.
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
            if src.is_file() {
                let _ = fs::copy(&src, exe_dir.join(companion));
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

/// Parsed `major.minor.patch` version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    /// Major version component.
    pub major: u32,
    /// Minor version component.
    pub minor: u32,
    /// Patch version component.
    pub patch: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Version {
    /// Parse `"0.1.0"` or `"v0.1.0"`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let clean = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        let mut parts = clean.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch_raw = parts.next()?;
        let patch = patch_raw
            .split(['-', '+'])
            .next()
            .unwrap_or(patch_raw)
            .parse()
            .ok()?;
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// Returns true if `self` is strictly newer than `current`.
    #[must_use]
    pub fn is_newer_than(self, current: Self) -> bool {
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

/// Atomically replace `target` with `staged`, preserving a `.bak` rollback copy.
pub fn apply_with_backup(staged: &Path, target: &Path) -> io::Result<Option<PathBuf>> {
    if !staged.is_file() {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            "Staged update file does not exist.",
        ));
    }
    let backup = if target.is_file() {
        let bak = target.with_extension("bak");
        let _ = fs::remove_file(&bak);
        fs::rename(target, &bak)?;
        Some(bak)
    } else {
        None
    };
    if let Err(err) = fs::rename(staged, target) {
        if let Some(ref bak) = backup {
            let _ = fs::rename(bak, target);
        }
        return Err(err);
    }
    Ok(backup)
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
        assert!(next.is_newer_than(cur));
        assert!(!cur.is_newer_than(next));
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
    fn verifies_file_and_applies_update_with_backup() {
        let scratch = Scratch::new();
        let target = scratch.0.join("fable-mod-manager.exe");
        let staged = scratch.0.join("update.tmp");
        fs::write(&target, b"old").unwrap();
        fs::write(&staged, b"abc").unwrap();

        let manifest =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  fable-mod-manager.zip\n";
        let expected = parse_sha256_manifest(manifest, "fable-mod-manager.zip").unwrap();
        assert!(verify_sha256(&staged, &expected).unwrap());

        let bak = apply_with_backup(&staged, &target).unwrap().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"abc");
        assert_eq!(fs::read(&bak).unwrap(), b"old");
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
        let rel = parse_github_release_json(payload).unwrap();
        assert_eq!(rel.version, Version::parse("0.2.0").unwrap());
        assert_eq!(rel.asset_name, "fable-mod-manager-v0.2.0-win64.zip");
        assert!(rel.sha256_download_url.is_some());

        // Reject untrusted / HTTP URLs
        let evil = payload.replace("https://github.com/", "http://evil.example/");
        assert!(parse_github_release_json(&evil).is_err());

        // Reject prereleases
        let pre = payload.replace("\"prerelease\": false", "\"prerelease\": true");
        assert!(parse_github_release_json(&pre).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn stages_verifies_and_swaps_zip_update_atomically() {
        let scratch = Scratch::new();
        let install_dir = scratch.0.join("app");
        fs::create_dir_all(&install_dir).unwrap();
        let current_exe = install_dir.join("fable-mod-manager.exe");
        fs::write(&current_exe, b"OLD_EXE_V1").unwrap();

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
    }
}
