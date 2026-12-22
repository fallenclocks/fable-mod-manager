//! Windows GitHub Releases transport backend for `Fable Mod Manager` auto-updates.
//!
//! Uses Windows' built-in `%SystemRoot%\System32\curl.exe` over strict HTTPS (TLS 1.2+) so
//! `fablex-mods-app` keeps zero HTTP/TLS crate dependencies, `fable-mod-manager` keeps
//! `#![forbid(unsafe_code)]`, and corporate/system proxies & Windows TLS stores work out of the box.

#![cfg(windows)]

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use fablex_mods_app::updater::{
    is_trusted_github_url, parse_github_release_json, parse_sha256_manifest, RemoteRelease,
    UpdateBackend, UpdateCheckOutcome, Version, DEFAULT_GITHUB_REPO,
};

/// Win32 `CREATE_NO_WINDOW` flag so background `curl.exe` never flashes a console window.
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// GitHub Releases auto-update backend (`fallenclocks/fable-mod-manager` by default,
/// overridable via `FMM_UPDATE_REPO=owner/repo` for forks or staging repos).
#[derive(Debug, Clone)]
pub struct GitHubUpdateBackend {
    repo: String,
    user_agent: String,
}

impl GitHubUpdateBackend {
    /// Creates a new backend pointing at `FMM_UPDATE_REPO` (if valid `owner/repo`) or
    /// [`DEFAULT_GITHUB_REPO`] (`fallenclocks/fable-mod-manager`).
    #[must_use]
    pub fn from_env_or_default() -> Self {
        let repo = std::env::var("FMM_UPDATE_REPO")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| is_valid_repo_slug(s))
            .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_owned());
        Self::new(repo)
    }

    /// Creates a backend targeting a specific GitHub `owner/repo` slug.
    #[must_use]
    pub fn new(repo: impl Into<String>) -> Self {
        Self {
            repo: repo.into(),
            user_agent: format!("FableModManager/{}", env!("CARGO_PKG_VERSION")),
        }
    }

    pub(crate) fn curl_binary() -> PathBuf {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let candidate = PathBuf::from(root).join("System32").join("curl.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
        PathBuf::from("curl.exe")
    }

    fn https_get_text(&self, url: &str, timeout_secs: u32) -> Result<(u16, String), String> {
        if !is_trusted_github_url(url) {
            return Err(format!("Blocked untrusted update URL: {url}"));
        }
        let output = Command::new(Self::curl_binary())
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--tlsv1.2",
                "--max-time",
                &timeout_secs.to_string(),
                "--header",
                "Accept: application/vnd.github+json",
                "--header",
                "X-GitHub-Api-Version: 2022-11-28",
                "--user-agent",
                &self.user_agent,
                "--write-out",
                "\n%{http_code}",
                url,
            ])
            .output()
            .map_err(|e| format!("Could not invoke Windows curl.exe for HTTPS check: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                return Err(
                    "Could not reach GitHub (offline or network unavailable). Manual offline SHA-256 verification remains available below."
                        .to_owned(),
                );
            }
            return Err(format!(
                "Could not reach GitHub ({stderr}). Manual offline SHA-256 verification remains available below."
            ));
        }

        let full = String::from_utf8_lossy(&output.stdout);
        let (body, code_str) = full
            .rsplit_once('\n')
            .ok_or_else(|| "Unexpected response format from HTTPS update check.".to_owned())?;
        let status: u16 = code_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid HTTP status code '{code_str}' from GitHub."))?;
        Ok((status, body.to_owned()))
    }

    fn https_download_file(
        &self,
        url: &str,
        dest: &Path,
        timeout_secs: u32,
    ) -> Result<(), String> {
        if !is_trusted_github_url(url) {
            return Err(format!("Blocked untrusted download URL: {url}"));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create download staging folder: {e}"))?;
        }
        let output = Command::new(Self::curl_binary())
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "--silent",
                "--show-error",
                "--fail",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--tlsv1.2",
                "--max-time",
                &timeout_secs.to_string(),
                "--user-agent",
                &self.user_agent,
                "--output",
            ])
            .arg(dest)
            .arg(url)
            .output()
            .map_err(|e| format!("Could not run Windows curl.exe to download update: {e}"))?;

        if !output.status.success() {
            let _ = fs::remove_file(dest);
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(format!("Update download failed: {stderr}"));
        }
        Ok(())
    }
}

impl UpdateBackend for GitHubUpdateBackend {
    fn repo_slug(&self) -> &str {
        &self.repo
    }

    fn check_latest(&self, current: Version) -> Result<UpdateCheckOutcome, String> {
        let api_url = format!("https://api.github.com/repos/{}/releases/latest", self.repo);
        let (status, body) = self.https_get_text(&api_url, 20)?;
        match status {
            200 => {
                let release = parse_github_release_json(&body)?;
                if release.version.is_newer_than(current) {
                    Ok(UpdateCheckOutcome::UpdateAvailable(release))
                } else {
                    Ok(UpdateCheckOutcome::UpToDate {
                        current,
                        latest: release.version,
                    })
                }
            }
            404 => Err(format!(
                "No published releases found yet on github.com/{}. Publish your first GitHub release tag (e.g. v0.2.0) to activate automatic updates.",
                self.repo
            )),
            403 | 429 => Err(
                "GitHub API rate limit reached — please try checking again in a few minutes."
                    .to_owned(),
            ),
            code => Err(format!("GitHub Releases API returned HTTP {code}.")),
        }
    }

    fn download_release(
        &self,
        release: &RemoteRelease,
        staging_dir: &Path,
    ) -> Result<(PathBuf, String), String> {
        let sha_url = release.sha256_download_url.as_deref().ok_or_else(|| {
            format!(
                "Release {} is missing its companion .sha256 checksum file. Auto-install requires a verified SHA-256 manifest.",
                release.tag_name
            )
        })?;

        let (status, manifest_text) = self.https_get_text(sha_url, 20)?;
        if status != 200 {
            return Err(format!(
                "Could not download .sha256 checksum manifest (HTTP {status})."
            ));
        }
        let expected_sha = parse_sha256_manifest(&manifest_text, &release.asset_name)
            .ok_or_else(|| {
                format!(
                    "Downloaded .sha256 manifest did not contain an entry for '{}'.",
                    release.asset_name
                )
            })?;

        let safe_name = Path::new(&release.asset_name)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("fable-mod-manager-update.zip");
        let zip_dest = staging_dir.join(safe_name);
        self.https_download_file(&release.asset_download_url, &zip_dest, 180)?;

        Ok((zip_dest, expected_sha))
    }

    fn relaunch_exe(&self, exe_path: &Path) -> Result<(), String> {
        Command::new(exe_path)
            .arg("--after-update")
            .spawn()
            .map_err(|e| format!("Updated binary installed, but auto-relaunch failed: {e}"))?;
        Ok(())
    }
}

fn is_valid_repo_slug(raw: &str) -> bool {
    let Some((owner, repo)) = raw.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !repo.is_empty()
        && !repo.contains('/')
        && owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_github_repo_slugs() {
        assert!(is_valid_repo_slug("fallenclocks/fable-mod-manager"));
        assert!(!is_valid_repo_slug("fallenclocks"));
        assert!(!is_valid_repo_slug("a/b/c"));
        assert!(!is_valid_repo_slug("bad slug/repo"));
    }
}
