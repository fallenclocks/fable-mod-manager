//! Slow work on the mod library, away from the window.
//!
//! * A **write** ([`ModsApp::write_library`]) moves mod folders: installing, removing, turning all
//!   mods off or on. There is one at a time. It waits until nothing reads the library, and until it
//!   ends the window shows its progress and takes no other input, so nothing can change the library
//!   under it. The app does not close before it is done.
//! * A **read** ([`LibraryRead`]) makes something from the library, such as the support report. The
//!   window stays usable. When the library was edited meanwhile, the work is done again.

use super::background::Job;
use super::*;
use crate::mod_insights::format_bytes;
use crate::power_tools::IntegrityReport;
use fablex_install::UnpackProgress;
use crate::scan::FolderRead;
use crate::{benchmark, support_bundle};

/// What to do on the window's thread with what a worker found.
pub(crate) type Finish = Box<dyn FnOnce(&mut ModsApp) + Send>;
pub(super) type Work = Box<dyn FnOnce() -> Finish + Send>;

/// Shorter work than this ends without showing the progress window.
const SHOW_PROGRESS_AFTER: Duration = Duration::from_millis(150);

enum WriteState {
    /// Something still reads the library.
    Waiting(Work),
    Running(Job<Finish>),
}

/// A write that is due or running.
struct LibraryWrite {
    label: String,
    /// For work that can be stopped without leaving anything half done.
    progress: Option<Arc<UnpackProgress>>,
    asked_at: Instant,
    /// `None` only while it is being started or dropped.
    state: Option<WriteState>,
}

impl LibraryWrite {
    /// Stops the work if it can be stopped.
    fn cancel(&self) {
        if let Some(progress) = &self.progress {
            progress.cancel();
        }
    }
}

impl Drop for LibraryWrite {
    fn drop(&mut self) {
        // The process may be about to end. Folders must not be left half moved.
        self.cancel();
        if let Some(WriteState::Running(job)) = self.state.take() {
            let _ = job.wait();
        }
    }
}

/// Something made from the library on a worker thread. One of each kind at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LibraryRead {
    SupportReport,
    LoadTimes { announce: bool },
    RememberFiles,
    CompareFiles,
    /// A private backup of the whole setup.
    SetupBackup,
    /// The mods in the downloads folder.
    FindDownloads,
    /// How the mods fit the game's files.
    GameFit,
}

impl LibraryRead {
    fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Whether ending the app now would leave a broken file.
    const fn writes_a_file(&self) -> bool {
        matches!(self, Self::RememberFiles | Self::SetupBackup)
    }

    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::SupportReport => "Creating the report…",
            Self::LoadTimes { .. } => "Measuring load times…",
            Self::RememberFiles => "Reading your mod files…",
            Self::CompareFiles => "Checking your mod files…",
            Self::SetupBackup => "Backing up your whole setup…",
            Self::FindDownloads => "Looking for mods…",
            Self::GameFit => "Comparing your mods with the game…",
        }
    }
}

struct RunningRead {
    read: LibraryRead,
    generation: u64,
    mods_dir: PathBuf,
    job: Job<Finish>,
}

/// All slow work on the library.
#[derive(Default)]
pub(super) struct LibraryJobs {
    write: Option<LibraryWrite>,
    queued: Vec<LibraryRead>,
    running: Vec<RunningRead>,
    /// The player closed the window while files were being written.
    close_when_done: bool,
    /// Runs on the worker before each piece of work. Tests hold it here.
    #[cfg(test)]
    pub(super) before_work: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl LibraryJobs {
    fn hold(&self) -> impl FnOnce() + Send + 'static {
        #[cfg(test)]
        let before = self.before_work.clone();
        move || {
            #[cfg(test)]
            if let Some(before) = before {
                before();
            }
        }
    }

    /// Forgets reads that have not started: another folder is open now.
    pub(super) fn forget_queued_reads(&mut self) {
        self.queued.clear();
    }
}

impl ModsApp {
    /// Whether mod folders are being changed, or are about to be.
    #[must_use]
    pub fn is_changing_library(&self) -> bool {
        self.jobs.write.is_some()
    }

    /// Whether some worker is replacing files, so that no other may open or change them.
    pub(super) fn files_are_in_use(&self) -> bool {
        self.is_changing_library()
            || self.fableext_is_writing()
            || self.tools.save_backups.is_restoring()
    }

    /// Runs `work`, which changes mod folders, on a worker thread. What it returns runs on the
    /// window's thread afterwards. Ignored while an earlier one has not ended.
    pub(crate) fn write_library(
        &mut self,
        label: String,
        work: impl FnOnce() -> Finish + Send + 'static,
    ) {
        self.start_library_write(label, None, work);
    }

    /// [`Self::write_library`] for unpacking a file, which shows how far it is and can be cancelled.
    pub(crate) fn unpack_in_library(
        &mut self,
        label: String,
        work: impl FnOnce(&UnpackProgress) -> Finish + Send + 'static,
    ) {
        let progress = Arc::new(UnpackProgress::default());
        self.start_library_write(label, Some(Arc::clone(&progress)), move || work(&progress));
    }

    fn start_library_write(
        &mut self,
        label: String,
        progress: Option<Arc<UnpackProgress>>,
        work: impl FnOnce() -> Finish + Send + 'static,
    ) {
        if self.is_changing_library() {
            return;
        }
        if !self.auto_refresh_enabled {
            self.release_library_files();
            work()(self);
            return;
        }
        self.library_edited();
        self.jobs.write = Some(LibraryWrite {
            label,
            progress,
            asked_at: Instant::now(),
            state: Some(WriteState::Waiting(Box::new(work))),
        });
    }

    /// For the end of the work of a write: what the library looks like now.
    pub(crate) fn library_reader(&self) -> impl FnOnce() -> FolderRead + Send + 'static {
        let inputs = self.scan_inputs(HashMode::Cached);
        let hashes = self.scanner.hashes();
        move || scan::read_folder(&inputs, &hashes)
    }

    /// Shows a library that a write has just changed and read again.
    pub(crate) fn show_changed_library(&mut self, read: FolderRead) {
        self.library_edited();
        self.apply_folder(read);
        if self.auto_refresh_enabled {
            self.scanner.request(HashMode::Cached);
        } else {
            self.refresh_all();
        }
    }

    /// Makes `read` in the background. Ignored while one of its kind is on its way.
    pub(crate) fn request_read(&mut self, read: LibraryRead) {
        if self.mods_dir.is_none() || self.is_reading(&read) {
            return;
        }
        if self.auto_refresh_enabled {
            self.jobs.queued.push(read);
        } else if let Some(work) = self.read_work(&read) {
            work()(self);
        }
    }

    /// Whether something of the same kind as `read` is on its way.
    pub(crate) fn is_reading(&self, read: &LibraryRead) -> bool {
        self.jobs.queued.iter().any(|r| r.same_kind(read))
            || self.jobs.running.iter().any(|r| r.read.same_kind(read))
    }

    /// Says that `read` is on its way, if it is.
    pub(crate) fn show_read_progress(&self, ui: &mut Ui, p: &Palette, read: &LibraryRead) {
        if self.is_reading(read) {
            theme::working(ui, p, read.label());
        }
    }

    fn read_work(&self, read: &LibraryRead) -> Option<Work> {
        let mods_dir = self.mods_dir.clone()?;
        Some(match read.clone() {
            LibraryRead::SupportReport => {
                let game_dir = self.game_dir.clone();
                let id_table = self.id_table_status.clone();
                let update = self.game_update_status.clone();
                let conflicts = self.conflict_report.all_conflicts.len();
                Box::new(move || {
                    let text = support_bundle::generate_support_bundle(
                        game_dir.as_deref(),
                        Some(&mods_dir),
                        &id_table,
                        &update,
                        conflicts,
                    );
                    Box::new(move |app| app.tools.support_bundle_text = text)
                })
            }
            LibraryRead::LoadTimes { announce } => {
                let mods = self.ordered_mod_entries();
                let conflicts = self.conflict_report.clone();
                Box::new(move || {
                    // Read here, so that the newest warnings count.
                    let logs = log_viewer::read_recent_entries(&mods_dir, 500);
                    let report = benchmark::run_self_benchmark(&mods_dir, &mods, &conflicts, &logs);
                    Box::new(move |app| {
                        app.tools.benchmark_report = Some(report);
                        if announce {
                            app.push_toast(false, "Load times measured.".to_owned(), None);
                        }
                    })
                })
            }
            LibraryRead::RememberFiles => {
                let mods = self.ordered_mod_entries();
                Box::new(move || {
                    let saved = power_tools::record_integrity_baseline(&mods_dir, &mods);
                    Box::new(move |app| match saved {
                        Ok(baseline) => {
                            app.tools.integrity_report = None;
                            let count = baseline.files.len();
                            app.push_toast(false, format!("Remembered {}.", crate::wording::count(count, "file", "files")), None);
                        }
                        Err(err) => app.push_toast(true, err, None),
                    })
                })
            }
            LibraryRead::CompareFiles => {
                let mods = self.ordered_mod_entries();
                Box::new(move || {
                    let result = power_tools::verify_integrity_baseline(&mods_dir, &mods);
                    Box::new(move |app| app.show_file_comparison(result))
                })
            }
            LibraryRead::FindDownloads => {
                let (folder, installed) = self.downloads_to_scan()?;
                Box::new(move || {
                    let found = power_tools::scan_downloads_dir(&folder, &installed);
                    Box::new(move |app| app.tools.scanned_downloads = found)
                })
            }
            LibraryRead::GameFit => return self.game_fit_work(mods_dir),
            LibraryRead::SetupBackup => Box::new(move || {
                let saved = fablex_install::export_setup_backup(&mods_dir);
                Box::new(move |app| match saved {
                    Ok(saved) => {
                        let size = std::fs::metadata(&saved.path).map_or(0, |m| m.len());
                        let (path, size) = (saved.path.display(), format_bytes(size));
                        let mut text = format!("Private backup saved to {path} ({size}).");
                        if !saved.left_out.is_empty() {
                            let folders = crate::wording::names(&saved.left_out);
                            text = format!("Not in the backup, because they can't be read as mods: {folders}. {text}");
                        }
                        app.push_toast(!saved.left_out.is_empty(), text, None);
                    }
                    Err(err) => app.push_toast(true, format!("Backup failed: {err}"), None),
                })
            }),
        })
    }

    fn show_file_comparison(&mut self, result: Result<IntegrityReport, String>) {
        match result {
            Ok(report) => {
                let clean = report.is_clean();
                self.tools.integrity_report = Some(report);
                let text = if clean {
                    "No mod files changed."
                } else {
                    "Some mod files changed. See the list on this page."
                };
                self.push_toast(!clean, text.to_owned(), None);
            }
            Err(err) => self.push_toast(true, err, None),
        }
    }

    /// Start of a frame: takes over what has ended.
    pub(super) fn collect_library_jobs(&mut self) {
        let written = self.jobs.write.as_ref().and_then(|w| match &w.state {
            Some(WriteState::Running(job)) => job.poll(),
            _ => None,
        });
        if let Some(result) = written {
            if let Some(mut write) = self.jobs.write.take() {
                write.state = None;
            }
            self.finish_write(result);
        }

        let mut idx = 0;
        while idx < self.jobs.running.len() {
            let Some(result) = self.jobs.running[idx].job.poll() else {
                idx += 1;
                continue;
            };
            let ended = self.jobs.running.remove(idx);
            let same_folder = self.mods_dir.as_ref() == Some(&ended.mods_dir);
            let is_backup = ended.read == LibraryRead::SetupBackup;
            if !is_backup && !same_folder {
                continue;
            }
            // A backup is a file of its own and stays as it was when it was asked for.
            if !is_backup && ended.generation != self.scanner.generation() {
                self.jobs.queued.push(ended.read);
                continue;
            }
            match result {
                Ok(finish) => finish(self),
                Err(err) => self.push_toast(true, format!("That did not work: {err}"), None),
            }
        }
    }

    fn finish_write(&mut self, result: Result<Finish, String>) {
        match result {
            Ok(finish) => finish(self),
            Err(err) => {
                self.push_toast(true, format!("That did not work: {err}"), None);
                self.refresh_all();
            }
        }
        self.advance_install_queue();
    }

    /// End of a frame: starts what is due once the files are free.
    pub(super) fn start_library_jobs(&mut self, ctx: &egui::Context) {
        let elsewhere = self.fableext_is_writing() || self.tools.save_backups.is_restoring();
        if self.is_changing_library() {
            let reading = self.scanner.is_running()
                || self.setup_check.is_running()
                || !self.jobs.running.is_empty();
            if !elsewhere && !reading {
                self.start_write(ctx);
            }
            // For the progress window, which comes a moment later.
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        if elsewhere {
            return;
        }
        for read in std::mem::take(&mut self.jobs.queued) {
            let (Some(mods_dir), Some(work)) = (self.mods_dir.clone(), self.read_work(&read)) else {
                continue;
            };
            let hold = self.jobs.hold();
            let started = Job::start("library-read", ctx, move || {
                hold();
                work()
            });
            match started {
                Ok(job) => self.jobs.running.push(RunningRead {
                    read,
                    generation: self.scanner.generation(),
                    mods_dir,
                    job,
                }),
                Err(err) => self.push_toast(true, format!("That did not work: {err}"), None),
            }
        }
    }

    fn start_write(&mut self, ctx: &egui::Context) {
        let hold = self.jobs.hold();
        let Some(write) = self.jobs.write.as_mut() else {
            return;
        };
        match write.state.take() {
            Some(WriteState::Waiting(work)) => {
                let started = Job::start("library-write", ctx, move || {
                    hold();
                    work()
                });
                match started {
                    Ok(job) => write.state = Some(WriteState::Running(job)),
                    Err(err) => {
                        self.jobs.write = None;
                        self.finish_write(Err(err));
                    }
                }
            }
            other => write.state = other,
        }
    }

    /// Ends all work on the calling thread, for when background work is switched off.
    pub(super) fn finish_library_jobs(&mut self) {
        if let Some(mut write) = self.jobs.write.take() {
            let result = match write.state.take() {
                Some(WriteState::Waiting(work)) => Ok(work()),
                Some(WriteState::Running(job)) => job.wait(),
                None => return,
            };
            self.finish_write(result);
        }
        for ended in std::mem::take(&mut self.jobs.running) {
            if let Ok(finish) = ended.job.wait() {
                finish(self);
            }
        }
        for read in std::mem::take(&mut self.jobs.queued) {
            self.request_read(read);
        }
    }

    /// Lets running reads finish with the library's files, for at most `timeout` each.
    pub(super) fn wait_for_library_reads(&mut self, timeout: Duration) {
        for RunningRead { read, generation, mods_dir, job } in std::mem::take(&mut self.jobs.running)
        {
            match job.wait_at_most(timeout) {
                Err(job) => self.jobs.running.push(RunningRead { read, generation, mods_dir, job }),
                Ok(Ok(finish)) if read == LibraryRead::SetupBackup => finish(self),
                // It would be out of date, so it is asked for again.
                Ok(_) => self.jobs.queued.push(read),
            }
        }
    }

    /// Whether ending the app now could leave files half written.
    fn must_stay_open(&self) -> bool {
        self.files_are_in_use() || self.jobs.running.iter().any(|r| r.read.writes_a_file())
    }

    /// Keeps the window open until files are written, then closes it if that was asked for.
    pub(super) fn guard_closing(&mut self, ctx: &egui::Context) {
        let asked = ctx.input(|i| i.viewport().close_requested());
        if asked {
            self.write_unsaved_settings();
        }
        if self.must_stay_open() {
            if asked {
                self.jobs.close_when_done = true;
                if let Some(write) = &self.jobs.write {
                    write.cancel();
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        } else if std::mem::take(&mut self.jobs.close_when_done) && !asked {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Whether the window takes no input until some work ends.
    pub(super) fn is_waiting_for_jobs(&self) -> bool {
        self.is_changing_library() || self.jobs.close_when_done
    }

    /// Says what is being done while the rest of the window takes no input.
    pub(super) fn render_job_progress(&self, ctx: &egui::Context, p: &Palette) {
        if !self.is_waiting_for_jobs() {
            return;
        }
        let closing = self.jobs.close_when_done;
        let write = self.jobs.write.as_ref();
        if !closing && write.is_some_and(|w| w.asked_at.elapsed() < SHOW_PROGRESS_AFTER) {
            return;
        }
        let label = match write {
            Some(write) => write.label.as_str(),
            None => self
                .jobs
                .running
                .iter()
                .find(|r| r.read.writes_a_file())
                .map_or("Finishing…", |r| r.read.label()),
        };
        theme::dialog("One moment", 360.0)
            .show(ctx, |ui| {
                theme::keep_input_here(ui);
                theme::working(ui, p, label);
                let waiting = write.is_some_and(|w| matches!(w.state, Some(WriteState::Waiting(_))));
                let note = if closing {
                    "The app closes when this is done."
                } else if waiting {
                    "Waiting for other work on your mods to end."
                } else {
                    ""
                };
                if !note.is_empty() {
                    ui.label(RichText::new(note).size(12.0).color(p.text_secondary));
                }
                let Some(progress) = write.and_then(|w| w.progress.as_ref()).filter(|_| !closing)
                else {
                    return;
                };
                ui.add_space(6.0);
                let bar = egui::ProgressBar::new(progress.fraction().unwrap_or(0.0));
                ui.add(bar.desired_height(8.0).fill(p.accent));
                ui.add_space(6.0);
                let stopping = progress.is_cancelled();
                let text = if stopping { "Cancelling…" } else { "Cancel" };
                if ui.add_enabled(!stopping, egui::Button::new(text)).clicked() {
                    progress.cancel();
                }
            });
    }
}
