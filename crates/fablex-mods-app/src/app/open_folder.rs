//! Opening a game folder the player chose.
//!
//! The folder is checked and read on a worker thread while the window keeps showing what was open
//! before. Only one folder is opened at a time. A search for the game goes on meanwhile, but its
//! result has to wait: a folder that turns out to be wrong must not cost the player the copies
//! that were found.

use super::background::Job;
use super::*;
use crate::hash_cache::HashCache;
use crate::scan::{read_folder, FolderRead, ScanInputs};

/// Reads a folder. Tests replace it to hold or fail a read.
pub(super) type FolderReader = Arc<dyn Fn(&ScanInputs, &HashCache) -> FolderRead + Send + Sync>;

/// A folder to open.
#[derive(Clone)]
struct Choice {
    dir: PathBuf,
    /// Chosen by hand, so it may be any folder.
    unchecked: bool,
}

/// A folder being read. `None` as a result means that it holds no game.
struct Reading {
    choice: Choice,
    generation: u64,
    job: Job<Option<FolderRead>>,
}

/// The folder that is due or being read, if any.
pub(super) struct FolderOpening {
    queued: Option<Choice>,
    active: Option<Reading>,
    pub(super) read: FolderReader,
}

impl Default for FolderOpening {
    fn default() -> Self {
        Self {
            queued: None,
            active: None,
            read: Arc::new(read_folder),
        }
    }
}

impl FolderOpening {
    pub(super) fn dir(&self) -> Option<&Path> {
        let active = self.active.as_ref().map(|a| &a.choice);
        self.queued.as_ref().or(active).map(|c| c.dir.as_path())
    }
}

/// The folder has the game in it, or is a mods folder itself.
fn can_open(dir: &Path) -> bool {
    let is_mods_dir = dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("FableExtMods"))
        && dir.is_dir();
    is_mods_dir || discovery::is_valid_game_or_vanilla(dir)
}

fn check_and_read(
    choice: &Choice,
    read: &FolderReader,
    hashes: &HashCache,
) -> Option<FolderRead> {
    if choice.unchecked && !can_open(&choice.dir) {
        return None;
    }
    let inputs = ScanInputs {
        mods_dir: derive_mods_dir(Some(&choice.dir)),
        game_dir: Some(choice.dir.clone()),
        in_sample_mode: false,
        hash_mode: HashMode::Cached,
    };
    Some(read(&inputs, hashes))
}

impl ModsApp {
    /// Whether a folder the player chose is still being read.
    #[must_use]
    pub fn is_opening_folder(&self) -> bool {
        self.folder_opening.dir().is_some()
    }

    /// Asks the player for the game folder. Does nothing while the last one is being opened.
    pub(crate) fn pick_and_open_game_folder(&mut self) {
        if self.is_opening_folder() {
            return;
        }
        if let Some(dir) = self.platform.pick_game_folder() {
            self.request_folder(Choice {
                dir,
                unchecked: true,
            });
        }
    }

    /// Opens a copy of the game that the search found.
    pub(super) fn open_found_copy(&mut self, dir: PathBuf) {
        if !self.is_opening_folder() {
            self.request_folder(Choice {
                dir,
                unchecked: false,
            });
        }
    }

    fn request_folder(&mut self, choice: Choice) {
        self.folder_opening.queued = Some(choice);
        if !self.auto_refresh_enabled {
            self.finish_folder_opening();
        }
    }

    /// Forgets a folder that is still being read, because something else was opened or closed.
    pub(super) fn drop_folder_opening(&mut self) {
        self.folder_opening.queued = None;
        self.folder_opening.active = None;
    }

    /// Ends the opening on the calling thread, for when background work is switched off.
    pub(super) fn finish_folder_opening(&mut self) {
        let (choice, read) = if let Some(choice) = self.folder_opening.queued.take() {
            let hashes = self.scanner.hashes();
            let read = check_and_read(&choice, &self.folder_opening.read, &hashes);
            (choice, Ok(read))
        } else if let Some(Reading { choice, job, .. }) = self.folder_opening.active.take() {
            (choice, job.wait())
        } else {
            return;
        };
        self.show_chosen_folder(&choice.dir, read);
    }

    /// Start of a frame: shows the chosen folder once it was read.
    pub(super) fn collect_folder_opening(&mut self) {
        if self.files_are_in_use() {
            // Those jobs belong to the folder that is open now.
            return;
        }
        let Some(result) = self.folder_opening.active.as_ref().and_then(|a| a.job.poll()) else {
            return;
        };
        let Some(Reading {
            choice, generation, ..
        }) = self.folder_opening.active.take()
        else {
            return;
        };
        let same_folder = self.game_dir.as_deref() == Some(choice.dir.as_path());
        if same_folder && generation != self.scanner.generation() {
            // The open folder was chosen again and edited meanwhile, so this may be out of date.
            self.folder_opening.queued = Some(choice);
            return;
        }
        self.show_chosen_folder(&choice.dir, result);
    }

    /// End of a frame: starts reading the folder that is due.
    pub(super) fn start_folder_opening(&mut self, ctx: &egui::Context) {
        if self.is_changing_library() {
            return;
        }
        let Some(choice) = self.folder_opening.queued.take() else {
            return;
        };
        let (read, hashes) = (Arc::clone(&self.folder_opening.read), self.scanner.hashes());
        let work = {
            let choice = choice.clone();
            move || check_and_read(&choice, &read, &hashes)
        };
        match Job::start("open-folder", ctx, work) {
            Ok(job) => {
                self.folder_opening.active = Some(Reading {
                    choice,
                    generation: self.scanner.generation(),
                    job,
                });
            }
            Err(err) => self.show_chosen_folder(&choice.dir, Err(err)),
        }
    }

    fn show_chosen_folder(&mut self, dir: &Path, read: Result<Option<FolderRead>, String>) {
        let problem = match read {
            Ok(Some(read)) => {
                self.switch_folder(dir, false);
                self.library_edited();
                self.apply_folder(read);
                if self.auto_refresh_enabled {
                    self.scanner.request(HashMode::Cached);
                } else {
                    self.refresh_all();
                }
                self.active_page = self.start_page();
                None
            }
            Ok(None) => Some(
                "That folder does not contain Fable.exe. Choose the folder the game is installed in."
                    .to_owned(),
            ),
            Err(err) => Some(format!("Could not open that folder: {err}")),
        };
        if let Some(problem) = problem {
            self.push_toast(true, problem, None);
        }
        self.advance_install_queue();
    }

    /// Says which folder is being opened, on every page.
    pub(super) fn render_opening_folder(&self, ui: &mut Ui, p: Palette) {
        let Some(dir) = self.folder_opening.dir() else {
            return;
        };
        egui::Panel::top("opening_folder")
            .frame(
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .inner_margin(Margin::symmetric(14, 7)),
            )
            .show(ui, |ui| {
                theme::working(ui, &p, &format!("Opening {}…", compact_path_label(dir)));
            });
    }
}
