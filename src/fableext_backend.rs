//! GitHub transport for installing FableExt, using the same rules as [`crate::auto_update`]:
//! Windows' own `curl.exe`, HTTPS only, GitHub hosts only, with size and time limits.

#![cfg(windows)]

use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use fablex_mods_app::fableext_setup::{
    CancelFlag, FableExtBackend, FABLEEXT_REPO, MAX_RUNTIME_ZIP_BYTES,
};
use fablex_mods_app::updater::is_trusted_github_url;

use crate::auto_update::{GitHubUpdateBackend, CREATE_NO_WINDOW};

const MAX_TEXT_BYTES: u64 = 8 * 1024 * 1024;
const TEXT_TIMEOUT_SECS: u32 = 30;
const DOWNLOAD_TIMEOUT_SECS: u32 = 600;

/// Reads FableExt releases from GitHub.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitHubFableExtBackend;

impl GitHubFableExtBackend {
    /// Fetches `url` into `dest`, stopping when cancelled or when more than `max_bytes` arrive.
    fn fetch(
        url: &str,
        dest: &Path,
        max_bytes: u64,
        timeout_secs: u32,
        cancel: &CancelFlag,
    ) -> Result<(), String> {
        if !is_trusted_github_url(url) {
            return Err(format!("Blocked an address that is not GitHub's: {url}"));
        }
        let mut child = Command::new(GitHubUpdateBackend::curl_binary())
            .creation_flags(CREATE_NO_WINDOW)
            .args(curl_args(max_bytes, timeout_secs))
            .arg("--output")
            .arg(dest)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start Windows' curl.exe: {e}"))?;
        let status = loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|e| format!("Could not follow the download: {e}"))?
            {
                break status;
            }
            let too_big = fs::metadata(dest).is_ok_and(|m| m.len() > max_bytes);
            if cancel.is_cancelled() || too_big {
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(dest);
                return Err(if too_big {
                    "GitHub sent more data than expected. Nothing was changed.".to_owned()
                } else {
                    "Cancelled. Nothing was changed.".to_owned()
                });
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let read = |pipe: Option<&mut dyn Read>| {
            let mut text = String::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(16 * 1024).read_to_string(&mut text);
            }
            text.trim().to_owned()
        };
        let answer = read(child.stdout.as_mut().map(|p| p as &mut dyn Read));
        if !status.success() {
            let detail = read(child.stderr.as_mut().map(|p| p as &mut dyn Read));
            return Err(format!(
                "Could not reach GitHub. Check your connection and try again. {detail}"
            ));
        }
        check_answer(&answer)
    }

    fn fetch_text(url: &str, cancel: &CancelFlag) -> Result<String, String> {
        let dest = temp_file();
        let result = Self::fetch(url, &dest, MAX_TEXT_BYTES, TEXT_TIMEOUT_SECS, cancel).and_then(
            |()| {
                fs::read_to_string(&dest).map_err(|e| format!("Could not read GitHub's answer: {e}"))
            },
        );
        let _ = fs::remove_file(&dest);
        result
    }
}

fn temp_file() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("fmm-github-{}-{nanos:x}.txt", std::process::id()))
}

fn curl_args(max_bytes: u64, timeout_secs: u32) -> Vec<String> {
    let agent = format!("FableModManager/{}", env!("CARGO_PKG_VERSION"));
    [
        // First, so a personal .curlrc cannot loosen anything below.
        "--disable",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--tlsv1.2",
        "--connect-timeout",
        "20",
        "--max-time",
        &timeout_secs.to_string(),
        "--max-filesize",
        &max_bytes.to_string(),
        "--user-agent",
        &agent,
        "--write-out",
        "%{http_code} %{url_effective}",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

/// Checks the status and the address the answer finally came from.
fn check_answer(answer: &str) -> Result<(), String> {
    let (code, address) = answer.split_once(' ').unwrap_or((answer, ""));
    match code {
        "200" if is_trusted_github_url(address) => Ok(()),
        "200" => Err("GitHub redirected to an unknown address, so the answer was ignored.".to_owned()),
        "403" | "429" => {
            Err("GitHub is limiting requests right now. Try again in a few minutes.".to_owned())
        }
        "404" => Err("GitHub does not have this file (any more).".to_owned()),
        code => Err(format!("GitHub answered with error {code}. Try again later.")),
    }
}

impl FableExtBackend for GitHubFableExtBackend {
    fn releases_json(&self, cancel: &CancelFlag) -> Result<String, String> {
        // `/releases/latest` skips pre-releases, and so far there are only pre-releases.
        let url = format!("https://api.github.com/repos/{FABLEEXT_REPO}/releases?per_page=50");
        Self::fetch_text(&url, cancel)
    }

    fn checksums(&self, url: &str, cancel: &CancelFlag) -> Result<String, String> {
        Self::fetch_text(url, cancel)
    }

    fn download(
        &self,
        url: &str,
        size: u64,
        dest: &Path,
        cancel: &CancelFlag,
    ) -> Result<(), String> {
        let limit = size.min(MAX_RUNTIME_ZIP_BYTES);
        Self::fetch(url, dest, limit, DOWNLOAD_TIMEOUT_SECS, cancel)?;
        let got = fs::metadata(dest).map_or(0, |m| m.len());
        if got != size {
            return Err(format!(
                "The download is incomplete ({got} of {size} bytes). Nothing was changed."
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_github_addresses_are_contacted() {
        let dest = temp_file();
        for url in [
            "http://github.com/a",
            "https://evil.example/a",
            "https://github.com@evil.example/a",
            "file:///C:/a",
        ] {
            let err =
                GitHubFableExtBackend::fetch(url, &dest, 10, 1, &CancelFlag::default()).unwrap_err();
            assert!(err.contains("not GitHub's"), "{url}: {err}");
        }
        assert!(!dest.exists());
    }

    #[test]
    fn curl_is_limited_to_https_with_size_and_time_caps() {
        let args = curl_args(123, 45);
        assert_eq!(args[0], "--disable");
        let value = |flag: &str| {
            let at = args.iter().position(|a| a == flag).unwrap();
            args[at + 1].as_str()
        };
        assert_eq!(value("--proto"), "=https");
        assert_eq!(value("--proto-redir"), "=https");
        assert_eq!(value("--max-filesize"), "123");
        assert_eq!(value("--max-time"), "45");
    }

    #[test]
    fn answers_from_other_hosts_and_error_codes_are_rejected() {
        assert!(check_answer("200 https://release-assets.githubusercontent.com/x?sig=1").is_ok());
        assert!(check_answer("200 https://evil.example/x").is_err());
        assert!(check_answer("200").is_err());
        assert!(check_answer("403 https://api.github.com/x").unwrap_err().contains("limiting"));
        assert!(check_answer("404 https://github.com/x").is_err());
    }

    /// Downloads the release the app would offer today and installs it into a stand-in folder.
    /// Run it after every FableExt release, because the other tests use made-up zips:
    /// `cargo test --locked installs_the_published_release -- --ignored`
    #[test]
    #[ignore = "contacts GitHub"]
    fn installs_the_published_release() {
        use fablex_mods_app::fableext_setup::{
            find_release, install, read_status, InstallSource, InstalledState, JobControl,
        };

        let game = tempfile::TempDir::new().unwrap();
        fs::write(game.path().join("Fable.exe"), b"MZ").unwrap();
        let cancel = CancelFlag::default();
        let release = find_release(&GitHubFableExtBackend, None, &cancel)
            .unwrap()
            .expect("a published release");
        let version = release.version.clone();
        let job = JobControl { cancel: &cancel, progress: &|_| {} };
        install(
            Some(&GitHubFableExtBackend),
            game.path(),
            &InstallSource::GitHub(release),
            None,
            &job,
        )
        .unwrap();
        let status = read_status(game.path());
        assert_eq!(status.state, InstalledState::Installed);
        assert_eq!(status.version, Some(version));
    }
}
