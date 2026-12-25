//! The "Install or update FableExt" window. The work itself is in [`crate::fableext_setup`] and
//! runs on a worker thread.

use crate::wording::count;
use super::*;
use crate::fableext_setup::{
    self as setup, CancelFlag, FableExtBackend, FableExtRelease, FableExtStatus, GitHubCheck, InstallPreview,
    InstallSource, InstalledState, JobControl, LocalZip, OtherModChoice, PreviousVersion, Progress,
    SetupOutcome,
};

/// Everything the window remembers.
#[derive(Default)]
pub(super) struct FableExtUi {
    backend: Option<Arc<dyn FableExtBackend>>,
    pub(super) open: bool,
    /// Game folder the window was opened for.
    root: Option<PathBuf>,
    screen: Screen,
    error: Option<String>,
    other_mod: Option<OtherModChoice>,
    previous: Option<PreviousVersion>,
    job: Option<Job>,
    status: FableExtStatus,
    /// Newest release seen the last time the player checked.
    latest: Option<FableExtRelease>,
}

#[derive(Default)]
enum Screen {
    #[default]
    Overview,
    Review(InstallSource, InstallPreview),
    ReviewGoBack,
    Done(String),
}

struct Job {
    events: mpsc::Receiver<JobEvent>,
    cancel: CancelFlag,
    label: &'static str,
    can_cancel: bool,
    /// Whether this job replaces files, rather than only looking.
    writes: bool,
}

enum JobEvent {
    Progress(Progress),
    Found(Result<Option<FableExtRelease>, String>),
    Zip(Result<LocalZip, String>),
    Changed(Result<SetupOutcome, String>),
    Repaired(Result<(), String>),
}

/// What a click in the window asks for.
enum Action {
    CheckGitHub,
    PickZip,
    CompareZip(LocalZip),
    Install,
    AskGoBack,
    GoBack,
    Repair,
    Back,
    Cancel,
    Close,
}

impl ModsApp {
    /// Attaches the network access used to look for FableExt releases. It is only used after the
    /// player clicks a button that says so.
    pub fn set_fableext_backend(&mut self, backend: Arc<dyn FableExtBackend>) {
        self.fableext.backend = Some(backend);
    }

    /// Opens the window that installs, updates or goes back to an earlier FableExt. This alone
    /// changes nothing and contacts nobody.
    pub fn open_fableext_setup(&mut self) {
        self.fableext.open = true;
        if self.fableext.job.is_some() {
            return;
        }
        self.fableext.screen = Screen::Overview;
        self.fableext.error = None;
        self.fableext.other_mod = None;
        self.check_fableext_status();
        self.fableext.root = self.fableext_root();
        self.fableext.previous = self
            .fableext
            .root
            .as_deref()
            .and_then(setup::previous_version);
    }

    /// Whether FableExt is installed here, which version, whether it is switched off, and whether
    /// the last check found something newer.
    #[must_use]
    pub fn fableext_status(&self) -> FableExtStatus {
        let mut status = self.fableext.status.clone();
        status.update_available = match (&self.fableext.latest, &status.version) {
            (Some(latest), Some(current)) if latest.version > *current => {
                Some(latest.version.clone())
            }
            _ => None,
        };
        status
    }

    /// Button text that fits the current state, for every place that opens the window.
    pub(crate) fn fableext_button_label(&self) -> &'static str {
        match self.fableext.status.state {
            InstalledState::NotInstalled => "Install FableExt…",
            InstalledState::Interrupted | InstalledState::Incomplete => "Repair FableExt…",
            InstalledState::Installed => "Update FableExt…",
        }
    }

    pub(super) fn fableext_is_busy(&self) -> bool {
        self.fableext.job.is_some()
    }

    /// The folder with the game's `.exe`, or `None` when there is none to install into.
    pub(super) fn fableext_root(&self) -> Option<PathBuf> {
        if self.in_sample_mode {
            return None;
        }
        setup::game_root(self.game_dir.as_deref()?)
    }

    /// Whether FableExt's files are being replaced right now, so nothing else may open them.
    pub(super) fn fableext_is_writing(&self) -> bool {
        self.fableext.job.as_ref().is_some_and(|job| job.writes)
    }

    /// Reads and hashes the installed files for real, never from remembered hashes.
    fn check_fableext_status(&mut self) {
        self.fableext.status = self
            .fableext_root()
            .map(|root| setup::read_status(&root))
            .unwrap_or_default();
    }

    /// Takes over what a library scan found.
    pub(super) fn apply_fableext_status(&mut self, status: FableExtStatus) {
        self.fableext.status = status;
    }

    /// Call when a job may have replaced FableExt's files, whether or not it succeeded.
    fn fableext_files_changed(&mut self) {
        self.refresh_all();
        self.check_fableext_status();
    }

    fn start_fableext_job(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        writes: bool,
        work: impl FnOnce(&CancelFlag, &dyn Fn(Progress)) -> JobEvent + Send + 'static,
    ) {
        if writes {
            self.release_library_files();
        }
        let (tx, events) = mpsc::channel();
        let cancel = CancelFlag::default();
        self.fableext.error = None;
        self.fableext.job = Some(Job {
            events,
            cancel: cancel.clone(),
            label,
            can_cancel: true,
            writes,
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let event = work(&cancel, &|p| {
                let _ = tx.send(JobEvent::Progress(p));
                ctx.request_repaint();
            });
            let _ = tx.send(event);
            ctx.request_repaint();
        });
    }

    /// Takes results from the worker thread. Called every frame.
    pub(super) fn poll_fableext_job(&mut self, ctx: &egui::Context) {
        loop {
            let Some(job) = self.fableext.job.as_mut() else {
                return;
            };
            match job.events.try_recv() {
                Ok(JobEvent::Progress(p)) => {
                    job.label = p.label();
                    job.can_cancel = p != Progress::Replacing;
                }
                Ok(event) => {
                    self.fableext.job = None;
                    self.finish_fableext_job(event);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(120));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.fableext.job = None;
                    self.fableext.error = Some(
                        "The work stopped unexpectedly. Reopen this window to see the current state."
                            .to_owned(),
                    );
                    self.fableext_files_changed();
                    return;
                }
            }
        }
    }

    fn finish_fableext_job(&mut self, event: JobEvent) {
        match event {
            JobEvent::Progress(_) => {}
            JobEvent::Found(Ok(Some(release))) => {
                self.fableext.latest = Some(release.clone());
                self.review_fableext(InstallSource::GitHub(release));
            }
            JobEvent::Found(Ok(None)) => {
                self.fableext.error =
                    Some("No FableExt release is available on GitHub yet.".to_owned());
            }
            JobEvent::Zip(Ok(zip)) => self.review_fableext(InstallSource::LocalZip(zip)),
            JobEvent::Changed(Ok(done)) => {
                let name = done
                    .version
                    .map_or_else(|| "FableExt".to_owned(), |v| format!("FableExt {v}"));
                let mut text = format!("{name} is in place.");
                if done.bypassed {
                    text.push_str(" It is still switched off, as before. Play with mods, or Turn mods back on, switches it on.");
                }
                for copy in done.other_mod_copies {
                    text.push_str(&format!(
                        "\n\nThe other mod's file was kept here: {}",
                        copy.display()
                    ));
                }
                // The remaining folders a mod may need. If that fails, the app offers it again.
                if let Some(root) = &self.fableext.root {
                    let _ = bootstrap::bootstrap_layout(root);
                }
                self.fableext.screen = Screen::Done(text);
                self.fableext_files_changed();
                self.advance_install_queue();
            }
            JobEvent::Repaired(Ok(())) => {
                self.fableext.screen =
                    Screen::Done("The previous files are back in place.".to_owned());
                self.fableext_files_changed();
            }
            JobEvent::Found(Err(err))
            | JobEvent::Zip(Err(err))
            | JobEvent::Changed(Err(err))
            | JobEvent::Repaired(Err(err)) => {
                self.fableext.error = Some(err);
                self.fableext_files_changed();
            }
        }
    }

    fn review_fableext(&mut self, source: InstallSource) {
        let Some(root) = &self.fableext.root else {
            return;
        };
        let files = match &source {
            InstallSource::GitHub(_) => None,
            InstallSource::LocalZip(zip) => Some(zip.files.as_slice()),
        };
        self.fableext.other_mod = None;
        match setup::preview_install(root, files) {
            Ok(preview) => self.fableext.screen = Screen::Review(source, preview),
            Err(err) => {
                self.fableext.screen = Screen::Overview;
                self.fableext.error = Some(err);
            }
        }
    }

    pub(super) fn render_fableext_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.fableext.open {
            return;
        }
        let mut action = None;
        let size = ctx.content_rect().size();
        // A real modal, so nothing behind it can be clicked while files are being replaced.
        egui::Modal::new(egui::Id::unique("fableext_setup"))
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                ui.set_width((size.x - 60.0).clamp(280.0, 560.0));
                ui.label(
                    RichText::new("FableExt setup")
                        .size(18.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(6.0);
                let body_height = (size.y - 170.0).max(120.0);
                let screen_id = match self.fableext.screen {
                    Screen::Overview => "overview",
                    Screen::Review(..) => "review",
                    Screen::ReviewGoBack => "go_back",
                    Screen::Done(_) => "done",
                };
                ScrollArea::vertical()
                    // Each screen starts at its top.
                    .id_salt(("fableext_setup_scroll", screen_id))
                    .max_height(body_height)
                    // Without this the window grows a little every frame until it fits.
                    .min_scrolled_height(body_height)
                    .show(ui, |ui| {
                        // Room for the scroll bar.
                        ui.set_width(ui.available_width() - 14.0);
                        self.fableext_body(ui, p, &mut action);
                    });
                if let Some(err) = &self.fableext.error {
                    ui.add_space(6.0);
                    ui.colored_label(p.coral, err);
                }
                ui.add_space(10.0);
                self.fableext_buttons(ui, p, &mut action);
            });
        if self.fableext.job.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            action = Some(Action::Close);
        }
        if let Some(action) = action {
            self.run_fableext_action(ctx, action);
        }
    }

    fn fableext_body(&mut self, ui: &mut Ui, p: &Palette, action: &mut Option<Action>) {
        if let Some(job) = &self.fableext.job {
            ui.label(job.label);
            if !job.can_cancel {
                ui.colored_label(p.text_secondary, "This takes a moment. Do not start the game.");
            }
            return;
        }
        let Some(root) = self.fableext.root.clone() else {
            ui.label(if self.in_sample_mode {
                "The practice library has no game to install FableExt into. Choose your Fable folder first."
            } else {
                "Choose the folder that contains Fable.exe first."
            });
            return;
        };
        match &self.fableext.screen {
            Screen::Overview => self.fableext_overview(ui, p, &root, action),
            Screen::Done(text) => {
                ui.label(text);
            }
            Screen::ReviewGoBack => {
                let name = previous_label(self.fableext.previous.as_ref());
                ui.strong(format!("Go back to {name}?"));
                fact(ui, p, "Game folder", &root.display().to_string());
                ui.label("The current FableExt files are swapped for the ones kept from before. The current ones are kept in turn, so you can switch again. Your mods, settings, saves and loadouts stay as they are.");
                ui.label("Close Fable before you continue.");
            }
            Screen::Review(source, preview) => {
                review_text(ui, p, &root, source, preview, &self.fableext.status, action);
                if !preview.other_mod_files.is_empty() {
                    other_mod_choice(ui, p, preview, &mut self.fableext.other_mod);
                }
            }
        }
    }

    fn fableext_overview(
        &self,
        ui: &mut Ui,
        p: &Palette,
        root: &Path,
        action: &mut Option<Action>,
    ) {
        let status = self.fableext_status();
        let version = status
            .version
            .as_ref()
            .map_or_else(|| "(unknown version)".to_owned(), ToString::to_string);
        ui.strong(match status.state {
            InstalledState::NotInstalled => "FableExt is not installed.".to_owned(),
            InstalledState::Incomplete => "Some FableExt files are missing.".to_owned(),
            InstalledState::Interrupted => "The last FableExt install was interrupted.".to_owned(),
            InstalledState::Installed => format!("FableExt {version} is installed."),
        });
        if status.bypassed {
            ui.label("It is switched off right now. Installing or updating leaves it switched off.");
        }
        if let Some(new) = &status.update_available {
            ui.colored_label(p.accent_highlight, format!("FableExt {new} is available."));
        }
        fact(ui, p, "Game folder", &root.display().to_string());
        if status.state == InstalledState::Interrupted {
            ui.label("Close Fable, then put the previous files back. You can install again after that.");
            if ui.button("Put the previous files back").clicked() {
                *action = Some(Action::Repair);
            }
            return;
        }
        ui.label("FableExt loads your mods into the game.");
        ui.add_space(8.0);
        let online = self.fableext.backend.is_some();
        if theme::primary_button(
            ui,
            p,
            None,
            "Check GitHub for FableExt",
            online,
            "Downloads are not available in this build.",
        )
        .clicked()
        {
            *action = Some(Action::CheckGitHub);
        }
        ui.label(
            RichText::new(format!(
                "Contacts github.com/{}. Nothing is installed until you confirm.",
                setup::FABLEEXT_REPO
            ))
            .size(12.0)
            .color(p.text_secondary),
        );
        ui.add_space(6.0);
        if ui.button("Install from a zip I already have…").clicked() {
            *action = Some(Action::PickZip);
        }
        if self.fableext.previous.is_some() {
            ui.add_space(6.0);
            if ui
                .button("Go back to the previous FableExt version…")
                .on_hover_text(previous_label(self.fableext.previous.as_ref()))
                .clicked()
            {
                *action = Some(Action::AskGoBack);
            }
        }
    }

    fn fableext_buttons(&self, ui: &mut Ui, p: &Palette, action: &mut Option<Action>) {
        ui.horizontal_wrapped(|ui| {
            if let Some(job) = &self.fableext.job {
                let label = if job.cancel.is_cancelled() {
                    "Cancelling…"
                } else {
                    "Cancel"
                };
                let enabled = job.can_cancel && !job.cancel.is_cancelled();
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    *action = Some(Action::Cancel);
                }
                return;
            }
            match &self.fableext.screen {
                Screen::Review(source, preview) => {
                    let (label, blocked) = match source {
                        InstallSource::GitHub(r) => (
                            format!("Download and install {}", r.version),
                            r.checksums_url.is_none(),
                        ),
                        InstallSource::LocalZip(z) => (
                            format!("Install {}", z.version),
                            z.github == GitHubCheck::Differs,
                        ),
                    };
                    let needs_choice =
                        !preview.other_mod_files.is_empty() && self.fableext.other_mod.is_none();
                    let hint = if blocked {
                        "This file could not be verified. The reason is above."
                    } else {
                        "Choose what to do with the other mod's version.dll first."
                    };
                    if theme::primary_button(ui, p, None, &label, !blocked && !needs_choice, hint)
                        .clicked()
                    {
                        *action = Some(Action::Install);
                    }
                    if ui.button("Back").clicked() {
                        *action = Some(Action::Back);
                    }
                }
                Screen::ReviewGoBack => {
                    if theme::primary_button(ui, p, None, "Go back to this version", true, "")
                        .clicked()
                    {
                        *action = Some(Action::GoBack);
                    }
                    if ui.button("Back").clicked() {
                        *action = Some(Action::Back);
                    }
                }
                Screen::Overview | Screen::Done(_) => {
                    if ui.button("Close FableExt setup").clicked() {
                        *action = Some(Action::Close);
                    }
                }
            }
        });
    }

    fn run_fableext_action(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Close => {
                self.fableext.open = false;
                return;
            }
            Action::Cancel => {
                if let Some(job) = &self.fableext.job {
                    job.cancel.cancel();
                }
                return;
            }
            Action::Back => {
                self.open_fableext_setup();
                return;
            }
            Action::AskGoBack => {
                self.fableext.error = None;
                self.fableext.screen = Screen::ReviewGoBack;
                return;
            }
            _ => {}
        }
        let Some(root) = self.fableext.root.clone() else {
            return;
        };
        let backend = self.fableext.backend.clone();
        match action {
            Action::CheckGitHub => {
                let Some(backend) = backend else { return };
                let installed = self.fableext.status.version.clone();
                self.start_fableext_job(ctx, "Asking GitHub for releases…", false, move |cancel, _| {
                    JobEvent::Found(setup::find_release(&*backend, installed.as_ref(), cancel))
                });
            }
            Action::PickZip => {
                let Some(path) = self.platform.pick_any_file("Choose a FableExt runtime zip")
                else {
                    return;
                };
                self.start_fableext_job(ctx, "Checking the zip…", false, move |cancel, _| {
                    JobEvent::Zip(setup::inspect_local_zip(&path, cancel))
                });
            }
            Action::CompareZip(zip) => {
                let Some(backend) = backend else { return };
                self.start_fableext_job(ctx, "Comparing with GitHub…", false, move |cancel, _| {
                    JobEvent::Zip(setup::compare_with_github(&*backend, &zip, cancel))
                });
            }
            Action::Install => {
                let Screen::Review(source, _) = &self.fableext.screen else {
                    return;
                };
                let (source, choice) = (source.clone(), self.fableext.other_mod);
                self.start_fableext_job(ctx, "Starting…", true, move |cancel, progress| {
                    let job = JobControl { cancel, progress };
                    JobEvent::Changed(setup::install(
                        backend.as_deref(),
                        &root,
                        &source,
                        choice,
                        &job,
                    ))
                });
            }
            Action::GoBack => {
                self.start_fableext_job(ctx, "Starting…", true, move |cancel, progress| {
                    JobEvent::Changed(setup::go_back(&root, &JobControl { cancel, progress }))
                });
            }
            Action::Repair => {
                self.start_fableext_job(ctx, "Putting the previous files back…", true, move |_, progress| {
                    progress(Progress::Replacing);
                    JobEvent::Repaired(setup::repair_interrupted(&root))
                });
            }
            Action::Close | Action::Cancel | Action::Back | Action::AskGoBack => {}
        }
    }
}

fn previous_label(previous: Option<&PreviousVersion>) -> String {
    previous
        .and_then(|p| p.version.as_ref())
        .map_or_else(|| "the previous FableExt".to_owned(), |v| format!("FableExt {v}"))
}

fn fact(ui: &mut Ui, p: &Palette, name: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(p.text_secondary, format!("{name}:"));
        ui.label(value);
    });
}

fn review_text(
    ui: &mut Ui,
    p: &Palette,
    root: &Path,
    source: &InstallSource,
    preview: &InstallPreview,
    status: &FableExtStatus,
    action: &mut Option<Action>,
) {
    let (version, prerelease, from, size) = match source {
        InstallSource::GitHub(r) => (&r.version, r.prerelease, r.asset_url.clone(), r.asset_size),
        InstallSource::LocalZip(z) => (
            &z.version,
            z.version.is_prerelease(),
            z.path.display().to_string(),
            z.size,
        ),
    };
    ui.strong(format!("Install FableExt {version}?"));
    if prerelease {
        ui.colored_label(
            p.gold,
            "This is a pre-release: an early version that may have bugs.",
        );
    }
    match &status.version {
        Some(current) if current == version => {
            ui.label("You already have this version. Installing it again repairs its files.");
        }
        Some(current) if current > version => {
            ui.colored_label(p.gold, format!("This is older than your {current}."));
        }
        Some(current) => {
            ui.label(format!("You have {current} now."));
        }
        None => {}
    }
    fact(ui, p, "From", &from);
    fact(ui, p, "Size", &format_bytes(size));
    fact(ui, p, "Installs into", &root.display().to_string());
    match source {
        InstallSource::GitHub(r) if r.checksums_url.is_none() => {
            ui.colored_label(p.coral, "This release has no published checksum, so the download cannot be checked and will not be installed.");
        }
        InstallSource::GitHub(_) => {
            ui.label("The download is checked against the checksum published on GitHub before anything is installed.");
        }
        InstallSource::LocalZip(z) if z.github == GitHubCheck::Differs => {
            ui.colored_label(p.coral, format!("This zip is not the file published on GitHub as FableExt {version}, so it will not be installed. Delete it and download a new one."));
        }
        InstallSource::LocalZip(z) if z.github == GitHubCheck::Matches => {
            ui.colored_label(
                p.accent_highlight,
                "This zip matches the checksum published on GitHub.",
            );
        }
        InstallSource::LocalZip(z) => {
            ui.colored_label(p.gold, "This zip was not checked against GitHub. Its files match the list inside the zip, which only shows that it is not damaged. Continue only if you trust where it came from.");
            if ui.button("Compare with GitHub").clicked() {
                *action = Some(Action::CompareZip(z.clone()));
            }
        }
    }
    ui.colored_label(
        p.gold,
        "FableExt runs inside the game, with the same access to your PC as the game itself.",
    );
    ui.add_space(4.0);
    if preview.replaces.is_empty() {
        ui.label("No existing files are replaced.");
    } else {
        ui.label(format!(
            "Replaces {}. The old ones are kept, so you can go back:",
            count(preview.replaces.len(), "existing file", "existing files")
        ));
        for rel in &preview.replaces {
            ui.label(
                RichText::new(format!("• {rel}"))
                    .size(12.0)
                    .color(p.text_secondary),
            );
        }
    }
    ui.label("Your mods, settings, saves and loadouts are not touched.");
    if preview.bypassed {
        ui.label("FableExt is switched off right now and stays switched off.");
    }
    ui.label("Close Fable before you continue. The app can't always tell that it is running.");
}

fn other_mod_choice(
    ui: &mut Ui,
    p: &Palette,
    preview: &InstallPreview,
    choice: &mut Option<OtherModChoice>,
) {
    ui.add_space(6.0);
    ui.colored_label(
        p.coral,
        format!(
            "{} in your game folder is not from FableExt. Another mod probably put it there, and FableExt needs that file name.",
            preview.other_mod_files.join(" and ")
        ),
    );
    ui.label("What should happen to it? A copy is kept either way.");
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.text_muted);
    ui.add_enabled_ui(preview.can_keep_other_mod, |ui| {
        ui.radio_value(
            choice,
            Some(OtherModChoice::KeepWorking),
            "Keep the other mod working (its file is renamed to version_chain.dll, which FableExt loads too)",
        );
    });
    ui.radio_value(
        choice,
        Some(OtherModChoice::Replace),
        "Take the other mod's file out of use",
    );
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::Ordering;

    use tempfile::TempDir;

    use super::super::scan_tests::{frame, make_library, open_app, Gate, BROKEN};
    use super::*;

    #[test]
    fn replacing_fableext_holds_scans_back_and_drops_older_results() {
        let tmp = TempDir::new().unwrap();
        let game = tmp.path().to_path_buf();
        make_library(&game, &["mod_a"]);
        fs::write(game.join("Fable.exe"), b"game").unwrap();
        let mut app = open_app(&game);
        let gate = Gate::install(&mut app);
        assert_eq!(app.fableext_status().state, InstalledState::NotInstalled);

        // The scan has already seen "not installed" when the job starts.
        let woken = frame(&mut app);
        gate.wait_until_read();
        gate.finish(&woken);
        let ctx = egui::Context::default();
        let (go, wait) = mpsc::channel();
        app.start_fableext_job(&ctx, "Replacing", true, move |_, _| {
            wait.recv_timeout(BROKEN).unwrap();
            let bin = game.join("FableExtMods/_bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("fablex_core.dll"), b"core").unwrap();
            JobEvent::Repaired(Ok(()))
        });
        for _ in 0..3 {
            frame(&mut app);
        }
        assert_eq!(gate.scans.load(Ordering::SeqCst), 1, "no scan beside the job");

        go.send(()).unwrap();
        while app.fableext_is_busy() {
            app.poll_fableext_job(&ctx);
            std::thread::yield_now();
        }
        assert_eq!(app.fableext_status().state, InstalledState::Incomplete);
        let woken = frame(&mut app);
        assert_eq!(app.fableext_status().state, InstalledState::Incomplete);
        gate.wait_until_read();
        gate.finish(&woken);
        frame(&mut app);
        assert_eq!(app.fableext_status().state, InstalledState::Incomplete);
        assert_eq!(gate.scans.load(Ordering::SeqCst), 2);
    }
}
