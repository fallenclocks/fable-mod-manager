//! **Check file** on the Updates page: the checksum of a downloaded file, away from the window.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use super::background::Job;
use super::*;
use crate::ui_panels::VerificationResult;
use crate::updater;

/// Reads a file and returns its SHA-256, or gives up once told to. Tests replace it.
pub(super) type HashFn = Arc<dyn Fn(&Path, &dyn Fn() -> bool) -> io::Result<String> + Send + Sync>;

struct Running {
    package: String,
    expected: String,
    job: Job<io::Result<String>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The check that is running, if any.
pub(super) struct FileCheck {
    running: Option<Running>,
    pub(super) hash: HashFn,
}

impl Default for FileCheck {
    fn default() -> Self {
        Self {
            running: None,
            hash: Arc::new(|path, stop| updater::sha256_file_hex_until(path, stop)),
        }
    }
}

impl ModsApp {
    pub(crate) fn is_checking_file(&self) -> bool {
        self.file_check.running.is_some()
    }

    /// Checks the chosen file against the expected checksum. Does nothing while a check runs.
    pub(crate) fn request_file_check(&mut self, ctx: &egui::Context) {
        if self.is_checking_file() {
            return;
        }
        self.updater.verification = None;
        let package = self.updater.package_path.clone();
        let expected = self.updater.expected_sha256.clone();
        if package.trim().is_empty() {
            self.push_toast(true, "Choose the downloaded file first.".to_owned(), None);
            return;
        }
        let path = PathBuf::from(package.trim());
        let hash = Arc::clone(&self.file_check.hash);
        if !self.auto_refresh_enabled {
            let result = hash(&path, &|| false);
            self.show_file_check(&package, &expected, result);
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let work = move || hash(&path, &|| stopped.load(Ordering::Relaxed));
        match Job::start("file-check", ctx, work) {
            Ok(job) => {
                self.file_check.running = Some(Running { package, expected, job, stop });
            }
            Err(err) => self.push_toast(true, format!("Could not check the file: {err}"), None),
        }
    }

    /// Start of a frame: shows the result of a check that has ended. A check of another file, or
    /// against another checksum, than the page shows now is dropped.
    pub(super) fn collect_file_check(&mut self) {
        let Some(running) = &self.file_check.running else {
            return;
        };
        if running.package != self.updater.package_path
            || running.expected != self.updater.expected_sha256
        {
            self.file_check.running = None;
            return;
        }
        let Some(result) = running.job.poll() else {
            return;
        };
        let (package, expected) = (running.package.clone(), running.expected.clone());
        self.file_check.running = None;
        let result = result.unwrap_or_else(|panic| Err(io::Error::other(panic)));
        self.show_file_check(&package, &expected, result);
    }

    fn show_file_check(&mut self, package: &str, expected: &str, result: io::Result<String>) {
        let expected = expected.trim();
        match result {
            Ok(actual_hex) => {
                let verified = actual_hex.eq_ignore_ascii_case(expected);
                let summary = if expected.is_empty() {
                    "This is the file's checksum. Enter the expected one to compare."
                } else if verified {
                    "The file matches the checksum."
                } else {
                    "The file does not match. Do not use it."
                };
                self.updater.verification = Some(VerificationResult {
                    verified,
                    actual_hex,
                    summary: summary.to_owned(),
                    package_path: PathBuf::from(package.trim()),
                });
            }
            Err(err) => self.push_toast(true, format!("Could not check the file: {err}"), None),
        }
    }
}
