//! Save backups section of the Save Guard tab: choosing the game saves folder, creating and
//! listing snapshots, and the restore dialog. Copies run on a worker thread.

use crate::theme::Weight as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use egui::{Color32, Margin, RichText, ScrollArea, Ui};
use fablex_install::save_backups::{
    check_save_folder, create_save_snapshot, list_save_snapshots, load_save_folder,
    restore_save_snapshot, store_save_folder, RestoreOutcome, RestoreRequest, SaveSnapshotInfo,
    SnapshotKind, SnapshotProblem, SnapshotState,
};
use fablex_install::save_recovery::{
    has_interrupted_restore, recover_interrupted_restores, RecoveredRestore,
};

use crate::app::{ActivePage, ModsApp};
use crate::cosave_guard;
use crate::history::{self, HistoryKind};
use crate::mod_insights::format_bytes;
use crate::theme::{self, Palette};
use crate::ui_panels::ToolsTab;
use crate::wording::count as plural;

const SAVE_FOLDER_PICKER_TITLE: &str = "Choose the folder that holds your Fable saves";
const PROBLEMS_SHOWN: usize = 5;

/// Result sent back by the snapshot worker thread.
#[derive(Debug)]
enum SaveJobResult {
    Created(Result<SaveSnapshotInfo, String>),
    Restored(Result<RestoreOutcome, String>),
    Recovered(Vec<Result<RecoveredRestore, String>>),
}

/// A snapshot or restore running on a worker thread.
#[derive(Debug)]
struct SaveJob {
    mods_dir: PathBuf,
    restoring: bool,
    rx: mpsc::Receiver<SaveJobResult>,
}

/// Choices in the open restore dialog.
#[derive(Debug)]
struct RestoreDialog {
    mods_dir: PathBuf,
    snapshot: SaveSnapshotInfo,
    mod_data: bool,
    game_saves: bool,
    destination: Option<PathBuf>,
    /// Why the last chosen folder was refused. Toasts are hidden behind dialogs.
    folder_error: Option<String>,
}

/// State of the save backups section.
#[derive(Debug, Default)]
pub(crate) struct SaveBackupsState {
    /// Library that `folder` and `message` belong to.
    library: Option<PathBuf>,
    folder: Option<PathBuf>,
    /// Outcome of the last job (`true` for an error), kept on screen after its toast is gone.
    message: Option<(bool, String)>,
    dialog: Option<RestoreDialog>,
    job: Option<SaveJob>,
    /// Library that was checked for interrupted restores since it was opened or the game closed.
    checked: Option<(PathBuf, bool)>,
    /// How interrupted restores ended (`true` for a problem), until the player closes the notice.
    recovered: Vec<(bool, String)>,
    /// The dialog with all of them is on screen.
    pub(crate) recovered_open: bool,
}

impl SaveBackupsState {
    #[cfg(test)]
    pub(crate) fn set_recovered_for_test(&mut self, recovered: Vec<(bool, String)>) {
        self.recovered = recovered;
    }

    pub(crate) const fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn close_dialog(&mut self) {
        self.dialog = None;
    }

    /// `true` while a restore is replacing files, when the game must not be started.
    pub(crate) fn is_restoring(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.restoring)
    }

    /// The most important line about interrupted restores (`true` for a problem).
    pub(crate) fn recovered_summary(&self) -> Option<(bool, String)> {
        let problem = self.recovered.iter().find(|(is_error, _)| *is_error);
        problem.or(self.recovered.first()).cloned()
    }

    /// Looks for an interrupted restore again on the next frame.
    pub(crate) fn check_again(&mut self) {
        self.checked = None;
        self.recovered.clear();
    }

    fn sync_library(&mut self, mods_dir: &Path) {
        if self.library.as_deref() != Some(mods_dir) {
            self.library = Some(mods_dir.to_path_buf());
            self.folder = load_save_folder(mods_dir);
            self.message = None;
        }
    }
}



/// What a backup is called: the label the player gave it, from its file name.
pub(crate) fn backup_title(file_name: &str) -> String {
    let stem = file_name.strip_suffix(".zip").unwrap_or(file_name);
    let label = match stem.get(20..) {
        Some(rest) if crate::dates::parse_utc(stem).is_some() => rest.trim_start_matches('-'),
        _ => stem,
    };
    // The names the app gives, also with a number when two were made in the same second.
    for (given, shown) in [("snapshot", "Save backup"), ("before-restore", "Before a restore")] {
        match label.strip_prefix(given).map(|rest| rest.strip_prefix('-').unwrap_or(rest)) {
            Some("") => return shown.to_owned(),
            Some(n) if n.bytes().all(|b| b.is_ascii_digit()) => return format!("{shown} {n}"),
            _ => {}
        }
    }
    match label {
        "" => "Save backup".to_owned(),
        _ => label.replace('-', " "),
    }
}

/// "Before combat, December 25, 2026 at 4:25 PM": tells two backups with the same label apart.
fn backup_name(file_name: &str) -> String {
    match backup_date(file_name) {
        Some(date) => format!("{}, {date}", backup_title(file_name)),
        None => backup_title(file_name),
    }
}

/// When a backup was made, from its file name.
fn backup_date(file_name: &str) -> Option<String> {
    crate::dates::parse_utc(file_name).map(crate::dates::friendly)
}

/// Lists missing files by name, with long lists folded.
fn render_problems(ui: &mut Ui, p: &Palette, id: &str, problems: &[SnapshotProblem]) {
    let line = |ui: &mut Ui, problem: &SnapshotProblem| {
        ui.label(
            RichText::new(format!(
                "Missing from {}: {} ({})",
                problem.area.label(),
                problem.path,
                problem.reason
            ))
            .size(12.0)
            .color(p.coral),
        );
    };
    for problem in problems.iter().take(PROBLEMS_SHOWN) {
        line(ui, problem);
    }
    if problems.len() > PROBLEMS_SHOWN {
        let rest = &problems[PROBLEMS_SHOWN..];
        egui::CollapsingHeader::new(format!("{} more missing", rest.len()))
            .id_salt(("missing_files", id))
            .show(ui, |ui| {
                for problem in rest {
                    line(ui, problem);
                }
            });
    }
}

/// One plain sentence on how far the snapshot can be trusted.
fn describe_state(snap: &SaveSnapshotInfo, p: &Palette) -> (String, Color32) {
    match &snap.state {
        SnapshotState::Complete
            if snap.game_saves_folder.is_none() && snap.kind == SnapshotKind::Manual =>
        {
            (
                "Mod save data is complete. The game's own saves are not in this backup.".to_owned(),
                p.gold,
            )
        }
        SnapshotState::Complete => ("Complete".to_owned(), p.accent_highlight),
        SnapshotState::Incomplete => (
            format!(
                "Incomplete: {} could not be backed up",
                plural(snap.problems.len(), "item", "items")
            ),
            p.coral,
        ),
        SnapshotState::OldFormat => (
            "Made by an older version: files over 32 MB may be missing".to_owned(),
            p.gold,
        ),
        SnapshotState::Damaged(why) => (format!("Can't be used: {why}"), p.coral),
    }
}

fn describe_contents(snap: &SaveSnapshotInfo) -> String {
    let game = if snap.game_save_files > 0 {
        format!("Game saves: {}", plural(snap.game_save_files, "file", "files"))
    } else if snap.game_saves_folder.is_some() {
        "Game saves: no files".to_owned()
    } else {
        "Game saves: not included".to_owned()
    };
    format!(
        "Mod save data: {} · {game} · {}",
        plural(snap.mod_data_files, "file", "files"),
        format_bytes(snap.size_bytes)
    )
}

impl ModsApp {
    pub(crate) fn render_save_snapshots_section(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods_dir: &Path,
    ) {
        self.tools.save_backups.sync_library(mods_dir);
        let state = &self.tools.save_backups;
        let folder = state.folder.clone();
        let idle = state.job.is_none();
        let restoring = state.is_restoring();
        let mut create = false;
        let mut choose_folder = false;
        let mut forget_folder = false;
        let mut open_restore: Option<SaveSnapshotInfo> = None;

        ui.add_space(10.0);
        theme::card_frame(p, false, 12)
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let small = |text: String, color: Color32| RichText::new(text).size(12.0).color(color);
                ui.label(
                    RichText::new("Save backups")
                        .size(14.5)
                        .semibold()
                        .color(p.text_primary),
                );
                ui.label(small(
                    "What your mods remember about a save is always included. The game's own saves are separate.".to_owned(),
                    p.text_secondary,
                ));
                ui.add_space(4.0);
                match &folder {
                    Some(folder) => ui.label(small(
                        format!("Game saves folder you chose: {}", folder.display()),
                        p.text_primary,
                    )),
                    None => ui.label(small(
                        "Game saves are not included. To include them, choose the folder where Fable keeps its saves. This app does not know where that is.".to_owned(),
                        p.gold,
                    )),
                };
                ui.horizontal_wrapped(|ui| {
                    let label = if folder.is_some() {
                        "Change game saves folder…"
                    } else {
                        "Choose game saves folder…"
                    };
                    choose_folder = ui.add_enabled(idle, egui::Button::new(label)).clicked();
                    if folder.is_some() {
                        forget_folder = ui
                            .add_enabled(idle, egui::Button::new("Stop including game saves"))
                            .clicked();
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Name for the backup");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tools.save_snapshot_name)
                            .desired_width(210.0)
                            .hint_text("e.g. Before Combat Overhaul"),
                    )
                    .labelled_by(lbl.id);
                    create = theme::primary_button(
                        ui,
                        p,
                        None,
                        "Back up saves now",
                        idle,
                        "Wait until the current copy is finished.",
                    )
                    .clicked();
                });
                if !idle {
                    let text = if restoring {
                        "Restoring saves… Keep the app open and don't start Fable."
                    } else {
                        "Backing up… Keep the app open until it finishes."
                    };
                    ui.label(small(text.to_owned(), p.gold));
                } else if let Some((is_error, text)) = &self.tools.save_backups.message {
                    let color = if *is_error { p.coral } else { p.text_primary };
                    ui.label(small(text.clone(), color));
                }

                if self.tools.save_snapshots.is_empty() {
                    return;
                }
                ui.add_space(8.0);
                ui.separator();
                for snap in &self.tools.save_snapshots {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(backup_title(&snap.file_name))
                                .semibold()
                                .color(p.text_primary),
                        )
                        .on_hover_text(&snap.file_name);
                        if let Some(date) = backup_date(&snap.file_name) {
                            ui.label(small(date, p.text_secondary));
                        }
                        let usable = !matches!(snap.state, SnapshotState::Damaged(_));
                        let restore = ui.add_enabled(idle && usable, egui::Button::new("Restore…"));
                        let name = format!("Restore {}", backup_name(&snap.file_name));
                        restore.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, idle && usable, &name)
                        });
                        if restore.clicked() {
                            open_restore = Some(snap.clone());
                        }
                    });
                    if snap.kind == SnapshotKind::BeforeRestore {
                        ui.label(small(
                            "Safety copy of the files a restore replaced".to_owned(),
                            p.text_secondary,
                        ));
                    }
                    if !matches!(snap.state, SnapshotState::Damaged(_)) {
                        ui.label(small(describe_contents(snap), p.text_secondary));
                    }
                    let (text, color) = describe_state(snap, p);
                    ui.label(small(text, color));
                    render_problems(ui, p, &snap.file_name, &snap.problems);
                }
            });

        if choose_folder {
            if let Some(folder) = self.platform.pick_save_folder(SAVE_FOLDER_PICKER_TITLE) {
                let saved = check_save_folder(mods_dir, &folder)
                    .and_then(|()| store_save_folder(mods_dir, Some(&folder)));
                match saved {
                    Ok(()) => self.tools.save_backups.folder = Some(folder),
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
        if forget_folder {
            match store_save_folder(mods_dir, None) {
                Ok(()) => self.tools.save_backups.folder = None,
                Err(err) => self.push_toast(true, err, None),
            }
        }
        if create {
            let label = std::mem::take(&mut self.tools.save_snapshot_name);
            let dir = mods_dir.to_path_buf();
            self.start_save_job(ui.ctx(), mods_dir, false, move || {
                SaveJobResult::Created(create_save_snapshot(&dir, &label, folder.as_deref()))
            });
        } else if let Some(snapshot) = open_restore {
            self.tools.save_backups.dialog = Some(RestoreDialog {
                mods_dir: mods_dir.to_path_buf(),
                mod_data: snapshot.mod_data_files > 0,
                game_saves: snapshot.game_save_files > 0,
                destination: self.tools.save_backups.folder.clone(),
                folder_error: None,
                snapshot,
            });
        }
    }

    fn start_save_job(
        &mut self,
        ctx: &egui::Context,
        mods_dir: &Path,
        restoring: bool,
        work: impl FnOnce() -> SaveJobResult + Send + 'static,
    ) {
        if self.tools.save_backups.job.is_some() {
            return;
        }
        if restoring {
            self.release_library_files();
        }
        let (tx, rx) = mpsc::channel();
        self.tools.save_backups.message = None;
        self.tools.save_backups.job = Some(SaveJob {
            mods_dir: mods_dir.to_path_buf(),
            restoring,
            rx,
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    /// Finishes or undoes a restore that a crash or shutdown cut short, as soon as its library is
    /// open. While the game is running, that waits until it is closed.
    pub(crate) fn recover_saves(&mut self, ctx: &egui::Context, game_running: bool) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            return;
        };
        let state = &self.tools.save_backups;
        if state.job.is_some()
            || state.checked.as_ref() == Some(&(mods_dir.clone(), game_running))
            || self.is_changing_library()
        {
            return;
        }
        let state = &mut self.tools.save_backups;
        state.checked = Some((mods_dir.clone(), game_running));
        state.recovered.retain(|(is_error, _)| !is_error);
        if !has_interrupted_restore(&mods_dir) {
            return;
        }
        let library = mods_dir.clone();
        self.start_save_job(ctx, &library, true, move || {
            SaveJobResult::Recovered(recover_interrupted_restores(&mods_dir))
        });
    }

    fn show_recovered(&mut self, library: &Path, ended: Vec<Result<RecoveredRestore, String>>) {
        self.tools.save_backups.recovered = ended
            .into_iter()
            .map(|restore| match restore {
                Ok(done) => {
                    let text = done.message();
                    history::record_event(library, HistoryKind::Rollback, text.clone());
                    (false, text)
                }
                Err(err) => (true, err),
            })
            .collect();
    }

    /// How interrupted restores ended. The status bar opens it.
    pub(crate) fn render_recovered_saves(&mut self, ctx: &egui::Context, p: &Palette) {
        let state = &self.tools.save_backups;
        if !state.recovered_open {
            return;
        }
        let failed = state.recovered.iter().any(|(is_error, _)| *is_error);
        let (mut close, mut open, mut retry) = (state.recovered.is_empty(), false, false);
        theme::dialog("Your saves", 460.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                for (is_error, text) in &state.recovered {
                    let color = if *is_error { p.coral } else { p.text_primary };
                    ui.label(RichText::new(text).color(color));
                }
            });
            theme::dialog_footer(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    retry = failed && ui.button("Try again").clicked();
                    close |= ui.button("OK").clicked();
                    open = ui.button("Show save backups").clicked();
                });
            });
        });
        if retry {
            self.tools.save_backups.check_again();
        } else if close || open {
            self.tools.save_backups.recovered.clear();
        }
        if retry || close || open {
            self.tools.save_backups.recovered_open = false;
        }
        if open {
            self.tools.tab = ToolsTab::SaveGuard;
            self.navigate_to_page(ActivePage::Tools);
        }
    }

    /// Picks up a finished snapshot or restore.
    pub(crate) fn poll_save_jobs(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.tools.save_backups.job else {
            return;
        };
        let received = match job.rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(120));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        let library = job.mods_dir.clone();
        self.tools.save_backups.job = None;

        let (is_error, message) = match received {
            Some(SaveJobResult::Created(Ok(snap))) => {
                let name = backup_title(&snap.file_name);
                let incomplete = snap.state != SnapshotState::Complete;
                let mut text = if incomplete {
                    format!(
                        "The backup \"{name}\" is incomplete: {} could not be backed up. See the list below.",
                        plural(snap.problems.len(), "item", "items")
                    )
                } else {
                    format!("Made the backup \"{name}\".")
                };
                if snap.game_saves_folder.is_none() {
                    text.push_str(" Game saves are not included.");
                }
                (incomplete, text)
            }
            Some(SaveJobResult::Restored(Ok(done))) => {
                let mut text = format!(
                    "Restored {} of mod save data and {}.",
                    plural(done.mod_data_files, "file", "files"),
                    plural(done.game_save_files, "game save file", "game save files")
                );
                match done.safety_snapshot.as_deref().and_then(Path::file_name) {
                    Some(_) => text.push_str(" The replaced files are in a new backup, \"Before a restore\"."),
                    None => text.push_str(" No existing files were replaced."),
                }
                (false, text)
            }
            Some(SaveJobResult::Recovered(ended)) => {
                self.library_edited();
                if self.mods_dir.as_deref() == Some(library.as_path()) {
                    self.tools.save_snapshots = list_save_snapshots(&library);
                    self.tools.cosaves = cosave_guard::scan_cosave_vault(&library);
                    self.show_recovered(&library, ended);
                }
                return;
            }
            Some(SaveJobResult::Created(Err(err)) | SaveJobResult::Restored(Err(err))) => {
                (true, err)
            }
            None => (
                true,
                "The save backup stopped unexpectedly. Check your saves before playing.".to_owned(),
            ),
        };
        self.library_edited();
        if self.mods_dir.as_deref() == Some(library.as_path()) {
            self.tools.save_snapshots = list_save_snapshots(&library);
            self.tools.cosaves = cosave_guard::scan_cosave_vault(&library);
            self.tools.save_backups.sync_library(&library);
            self.tools.save_backups.message = Some((is_error, message.clone()));
        }
        self.push_toast(is_error, message, None);
    }

    pub(crate) fn render_save_restore_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let game_running = self.is_game_running();
        let Some(dialog) = &mut self.tools.save_backups.dialog else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let mut choose = false;

        theme::dialog("Restore these saves?", 500.0)
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    let snap = &dialog.snapshot;
                    ui.label(
                        RichText::new(backup_name(&snap.file_name))
                            .semibold()
                            .color(p.text_primary),
                    )
                    .on_hover_text(&snap.file_name);
                    if snap.state != SnapshotState::Complete {
                        let (text, color) = describe_state(snap, p);
                        ui.colored_label(color, text);
                        ScrollArea::vertical()
                            .id_salt("restore_missing_files")
                            .max_height(110.0)
                            .show(ui, |ui| {
                                render_problems(ui, p, "restore_dialog", &snap.problems);
                            });
                    }
                    ui.add_space(6.0);
                    if snap.mod_data_files > 0 {
                        theme::checkbox(
                            ui,
                            p,
                            &mut dialog.mod_data,
                            format!(
                                "Restore mod save data ({})",
                                plural(snap.mod_data_files, "file", "files")
                            ),
                        );
                    }
                    if snap.game_save_files > 0 {
                        theme::checkbox(
                            ui,
                            p,
                            &mut dialog.game_saves,
                            format!(
                                "Restore game saves ({})",
                                plural(snap.game_save_files, "file", "files")
                            ),
                        );
                        if dialog.game_saves {
                            if let Some(from) = &snap.game_saves_folder {
                                ui.label(format!("They were backed up from: {from}"));
                            }
                            choose = ui.button("Choose restore folder…").clicked();
                            if let Some(err) = &dialog.folder_error {
                                ui.colored_label(p.coral, err);
                            }
                        }
                    } else {
                        ui.label("This backup has no game saves. Your game saves will not change.");
                    }
                    ui.add_space(8.0);
                    ui.label("Files being replaced are first copied to a new backup. If that fails, nothing is changed.");
                    ui.label("Files that exist now but are not in this backup are kept, not deleted.");
                });
                theme::dialog_footer(ui, |ui| {
                    let snap = &dialog.snapshot;
                    if snap.game_save_files > 0 && dialog.game_saves {
                        match &dialog.destination {
                            Some(to) => {
                                theme::stressed(ui, format!("They will be restored to: {}", to.display()));
                                let differs = snap.game_saves_folder.as_ref().is_some_and(|from| {
                                    !from.eq_ignore_ascii_case(&to.display().to_string())
                                });
                                if differs {
                                    ui.colored_label(
                                        p.gold,
                                        "This is not the folder they were backed up from.",
                                    );
                                }
                            }
                            None => {
                                ui.colored_label(p.gold, "Choose the folder to restore them to.");
                            }
                        }
                    }
                    if game_running {
                        ui.colored_label(p.coral, "Close Fable before restoring saves.");
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let ready = !game_running
                            && (dialog.mod_data || dialog.game_saves)
                            && (!dialog.game_saves || dialog.destination.is_some());
                        confirm = theme::primary_button(
                            ui,
                            p,
                            None,
                            "Restore these files",
                            ready,
                            "Choose what to restore and where, and close the game.",
                        )
                        .clicked();
                        cancel = ui.button("Cancel restore").clicked();
                    });
                });
            });

        if choose {
            if let Some(folder) = self.platform.pick_save_folder(SAVE_FOLDER_PICKER_TITLE) {
                match check_save_folder(&dialog.mods_dir, &folder) {
                    Ok(()) => {
                        dialog.destination = Some(folder);
                        dialog.folder_error = None;
                    }
                    Err(err) => dialog.folder_error = Some(err),
                }
            }
        }
        if cancel {
            self.tools.save_backups.dialog = None;
        } else if confirm {
            let Some(dialog) = self.tools.save_backups.dialog.take() else {
                return;
            };
            let library = dialog.mods_dir;
            let request = RestoreRequest {
                mods_dir: library.clone(),
                snapshot: dialog.snapshot.path,
                mod_data: dialog.mod_data,
                game_saves: dialog.destination.filter(|_| dialog.game_saves),
            };
            self.start_save_job(ctx, &library, true, move || {
                SaveJobResult::Restored(restore_save_snapshot(&request))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::app::scan_tests::{frame, make_library, open_app, Gate};
    use crate::app::slow_job_tests::{draw_until, window};
    use egui_kittest::kittest::Queryable;

    #[test]
    fn snapshot_made_during_a_scan_stays_listed() {
        let tmp = TempDir::new().unwrap();
        make_library(tmp.path(), &["mod_a"]);
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(mods_dir.join("_cosave_vault")).unwrap();
        fs::write(mods_dir.join("_cosave_vault/slot.fxcs"), b"save").unwrap();
        let mut app = open_app(tmp.path());
        let gate = Gate::install(&mut app);

        let woken = frame(&mut app);
        gate.wait_until_read();
        let ctx = egui::Context::default();
        let dir = mods_dir.clone();
        app.start_save_job(&ctx, &mods_dir, false, move || {
            SaveJobResult::Created(create_save_snapshot(&dir, "Before boss", None))
        });
        while app.tools.save_backups.job.is_some() {
            app.poll_save_jobs(&ctx);
            std::thread::yield_now();
        }
        assert_eq!(app.tools.save_snapshots.len(), 1);

        gate.finish(&woken);
        frame(&mut app);
        assert_eq!(app.tools.save_snapshots.len(), 1, "the older scan saw none");
    }

    /// Leaves the disk as it is when a restore dies between moving the old save away and moving
    /// the restored one in.
    fn interrupt_a_restore(root: &Path) -> PathBuf {
        let mods_dir = root.join("FableExtMods");
        let vault = mods_dir.join("_cosave_vault");
        let work = mods_dir.join("_fmm_restore-1");
        for dir in [&vault, &work.join("old"), &work.join("new"), &mods_dir.join("_save_backups")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(work.join("old/slot.fxcs"), b"mine").unwrap();
        fs::write(work.join("new/slot.fxcs"), b"backup").unwrap();
        let record = concat!(
            r#"{"step":"start","schema_version":1,"mod_data":true,"game_saves":null}"#,
            "\n",
            r#"{"step":"swap","safety":null,"files":[{"area":"mod_data","path":"slot.fxcs","replaces":true,"size_bytes":6,"modified_ms":null}],"new_dirs":[]}"#,
            "\n",
        );
        fs::write(mods_dir.join("_save_backups/.fmm-restore-1.jsonl"), record).unwrap();
        vault.join("slot.fxcs")
    }

    #[test]
    fn an_interrupted_restore_is_undone_at_the_next_start_and_said_until_closed() {
        let tmp = TempDir::new().unwrap();
        make_library(tmp.path(), &["mod_a"]);
        let save = interrupt_a_restore(tmp.path());
        let mut h = window(open_app(tmp.path()));
        let shown = |app: &ModsApp| !app.tools.save_backups.recovered.is_empty();
        draw_until(&mut h, shown);
        assert_eq!(fs::read(&save).unwrap(), b"mine");
        h.get_by_label_contains("the saves you had before it were put back");

        for page in [ActivePage::Home, ActivePage::Logs] {
            h.state_mut().active_page = page;
            h.step();
            h.get_by_label_contains("were put back");
        }
        h.get_by_label("Details…").click();
        h.run_steps(3);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("were put back").is_none());
        drop(h);

        let mut h = window(open_app(tmp.path()));
        h.run_steps(5);
        assert!(!shown(h.state()), "said only once");
    }

    #[cfg(windows)]
    #[test]
    fn an_interrupted_restore_waits_for_the_game_to_close() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = TempDir::new().unwrap();
        make_library(tmp.path(), &["mod_a"]);
        let save = interrupt_a_restore(tmp.path());
        let exe = tmp.path().join("Fable.exe");
        fs::write(&exe, b"MZ").unwrap();
        let game = fs::File::options().read(true).share_mode(1).open(exe).unwrap();
        let mut h = window(open_app(tmp.path()));
        draw_until(&mut h, |app| !app.tools.save_backups.recovered.is_empty());
        h.get_by_label_contains("Close Fable, and the app will put things right");
        assert!(!save.exists());
        drop(game);
        draw_until(&mut h, |app| {
            app.tools.save_backups.recovered.iter().any(|(is_error, _)| !is_error)
        });
        assert_eq!(fs::read(&save).unwrap(), b"mine");
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn backups_are_shown_by_name_and_date() {
        let name = backup_name("2020-12-25T12-25-17Z-Before-combat.zip");
        assert!(name.starts_with("Before combat, December 2"), "{name}");
        assert!(!name.contains('Z') && !name.contains(".zip"), "{name}");
        assert_eq!(backup_title("2020-12-25T12-25-17Z.zip"), "Save backup");
        assert_eq!(backup_title("2020-12-25T12-25-17Z-snapshot.zip"), "Save backup");
        assert_eq!(backup_title("2020-12-25T12-25-17Z-snapshot-2.zip"), "Save backup 2");
        assert_eq!(backup_title("2020-12-25T12-25-17Z-snapshots.zip"), "snapshots");
        assert_eq!(backup_title("2020-12-25T12-25-17Z-before-restore.zip"), "Before a restore");
        // A file the player renamed keeps the name they gave it.
        assert_eq!(backup_name("my old saves.zip"), "my old saves");
    }
}
