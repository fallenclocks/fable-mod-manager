//! **Check my setup**: the FableExt doctor, away from the window.
//!
//! The doctor reads the whole game file the first time, so a worker thread runs it, one check at a
//! time. A result is only shown when nothing was edited since the check began; otherwise it is
//! thrown away and the check runs again.

use fablex_cli::commands::doctor::DoctorReport;

use super::background::Job;
use super::*;
use crate::setup_report::SetupFacts;

/// Runs the check and returns the report. Tests replace it to hold or fail a check.
pub(super) type CheckFn = Arc<dyn Fn(&DoctorOptions) -> DoctorReport + Send + Sync>;

/// The check that is due or running, if any.
pub(super) struct SetupCheck {
    /// The player is waiting for a report.
    wanted: bool,
    active: Option<(u64, Job<DoctorReport>)>,
    pub(super) check: CheckFn,
}

impl Default for SetupCheck {
    fn default() -> Self {
        Self {
            wanted: false,
            active: None,
            check: Arc::new(run_doctor),
        }
    }
}

impl SetupCheck {
    /// Whether a worker may have files of the library open.
    pub(super) fn is_running(&self) -> bool {
        self.active.is_some()
    }
}

impl ModsApp {
    /// Whether the player is waiting for the report.
    #[must_use]
    pub fn is_checking_setup(&self) -> bool {
        self.setup_check.wanted
    }

    /// Asks for a fresh report. Does nothing while one is on its way.
    pub(crate) fn request_setup_check(&mut self) {
        if self.setup_check.wanted {
            return;
        }
        self.setup_report = None;
        self.setup_check.wanted = true;
        if !self.auto_refresh_enabled {
            self.finish_setup_check();
        }
    }

    /// Forgets the report: the player left the page or opened another folder.
    pub(crate) fn drop_setup_check(&mut self) {
        self.setup_check.wanted = false;
        self.setup_report = None;
    }

    /// Ends the check on the calling thread, for when background work is switched off.
    pub(super) fn finish_setup_check(&mut self) {
        self.setup_check.active = None;
        if self.setup_check.wanted {
            let report = (self.setup_check.check)(&self.setup_check_options());
            self.show_setup_check(Ok(report));
        }
    }

    /// Lets a running check finish with the library's files, for at most `timeout`.
    pub(super) fn wait_for_setup_check(&mut self, timeout: Duration) {
        if let Some((generation, job)) = self.setup_check.active.take() {
            // Its report is thrown away, as the files are about to change.
            self.setup_check.active = job.wait_at_most(timeout).err().map(|job| (generation, job));
        }
    }

    /// Start of a frame: shows the report of a check that has ended.
    pub(super) fn collect_setup_check(&mut self) {
        let Some((generation, result)) = self
            .setup_check
            .active
            .as_ref()
            .and_then(|(generation, job)| Some((*generation, job.poll()?)))
        else {
            return;
        };
        self.setup_check.active = None;
        if self.setup_check.wanted && generation == self.scanner.generation() {
            self.show_setup_check(result);
        }
    }

    /// End of a frame: starts the check that is due, unless an older one still runs.
    pub(super) fn start_setup_check(&mut self, ctx: &egui::Context) {
        if !self.setup_check.wanted || self.setup_check.active.is_some() {
            return;
        }
        if self.files_are_in_use() {
            return;
        }
        let (check, options) = (Arc::clone(&self.setup_check.check), self.setup_check_options());
        match Job::start("setup-check", ctx, move || check(&options)) {
            Ok(job) => self.setup_check.active = Some((self.scanner.generation(), job)),
            Err(err) => self.show_setup_check(Err(err)),
        }
    }

    fn show_setup_check(&mut self, result: Result<DoctorReport, String>) {
        self.setup_check.wanted = false;
        match result {
            Ok(report) => self.setup_report = Some(report),
            Err(err) => {
                self.push_toast(true, format!("Could not check your setup: {err}"), None);
            }
        }
    }

    /// The whole report as the doctor writes it, for a helper.
    pub(crate) fn setup_report_text(&self) -> Option<String> {
        self.setup_report.as_ref().map(format_report_text)
    }

    /// What the app knows about FableExt that the report does not.
    pub(crate) fn setup_facts(&self) -> SetupFacts<'_> {
        let missing = self.game_files.can_install.then(|| self.fableext_status());
        SetupFacts {
            practice: self.in_sample_mode,
            fableext_problem: missing.as_ref().and_then(crate::mod_insights::problem_with_fableext),
            fableext_button: self.fableext_button_label(),
            mods_off: self.vanilla_unmounted
                || self.game_files.bypassed
                || missing.is_some_and(|f| f.bypassed),
        }
    }

    fn setup_check_options(&self) -> DoctorOptions {
        DoctorOptions {
            game_dir: self.game_dir.clone(),
            mods_dir: self.mods_dir.clone(),
            exe: None,
            mod_manager: Some(ModManager::Auto),
            no_hash: false,
            reset_asset_strikes: false,
        }
    }
}
