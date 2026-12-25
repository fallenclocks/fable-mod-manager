//! Looking for the game away from the window.
//!
//! Stores, the registry and every drive are searched, and one sleeping or disconnected drive can
//! take half a minute to answer. So a worker thread searches, one search at a time, while the
//! window stays usable. The folder to start with is also read there before it is shown.
//!
//! Opening or closing a folder drops a search that is still running: what the player picked always
//! wins.

use super::background::Job;
use super::*;
use crate::hash_cache::HashCache;
use crate::scan::{read_folder, FolderRead, ScanInputs};

/// Finds the installed copies of the game, best first. Runs on a worker thread.
pub type GameFinder = Arc<dyn Fn() -> Vec<DiscoveredInstall> + Send + Sync>;

/// Works out which folder to open before any store is searched. Runs on a worker thread.
pub type KnownFolder = Box<dyn FnOnce() -> Option<PathBuf> + Send>;

/// Why the game is looked for, which decides what happens with the result.
pub(super) enum SearchGoal {
    /// The app starts: open the known folder, or else the best copy found.
    Startup(KnownFolder),
    /// Offer the copies found on the welcome screen.
    Offer,
    /// The same, asked for by the player, who also hears about it when nothing is found.
    Asked,
}

impl SearchGoal {
    fn kind(&self) -> SearchKind {
        match self {
            Self::Startup(_) => SearchKind::Startup,
            Self::Offer => SearchKind::Offer,
            Self::Asked => SearchKind::Asked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchKind {
    Startup,
    Offer,
    Asked,
}

/// What a search came up with.
struct Found {
    open: Option<(PathBuf, FolderRead)>,
    installs: Vec<DiscoveredInstall>,
}

/// The search that is due or running, if any.
#[derive(Default)]
pub(super) struct GameSearch {
    queued: Option<SearchGoal>,
    active: Option<(SearchKind, Job<Found>)>,
}

impl GameSearch {
    /// Nothing to do when a folder is open already, otherwise a search for copies to offer.
    pub(super) fn offer_unless(open: bool) -> Self {
        Self {
            queued: (!open).then_some(SearchGoal::Offer),
            active: None,
        }
    }

    fn kind(&self) -> Option<SearchKind> {
        let queued = self.queued.as_ref().map(SearchGoal::kind);
        queued.or(self.active.as_ref().map(|(kind, _)| *kind))
    }
}

fn search(goal: SearchGoal, find: &GameFinder, hashes: &HashCache) -> Found {
    let (startup, known) = match goal {
        SearchGoal::Startup(known) => (true, known()),
        SearchGoal::Offer | SearchGoal::Asked => (false, None),
    };
    let installs = if known.is_some() { Vec::new() } else { find() };
    let best = installs.first().filter(|_| startup).map(|i| i.path.clone());
    let open = known.or(best).map(|dir| {
        let inputs = ScanInputs {
            mods_dir: derive_mods_dir(Some(&dir)),
            game_dir: Some(dir.clone()),
            in_sample_mode: false,
            hash_mode: HashMode::Cached,
        };
        let read = read_folder(&inputs, hashes);
        (dir, read)
    });
    Found { open, installs }
}

impl ModsApp {
    /// Builds the app without waiting for any drive. The window appears at once and says that it
    /// is looking for the game, while a worker thread opens the folder `known` returns or, without
    /// one, the best copy of the game found in the stores.
    #[must_use]
    pub fn start(
        known: impl FnOnce() -> Option<PathBuf> + Send + 'static,
        initial_install_paths: Vec<PathBuf>,
        platform: Box<dyn AppPlatform>,
    ) -> Self {
        let mut app = Self::new(None, Vec::new(), platform);
        app.pending_sources = VecDeque::from(initial_install_paths);
        app.request_game_search(SearchGoal::Startup(Box::new(known)));
        app
    }

    /// Whether the game is being looked for.
    #[must_use]
    pub fn is_searching_for_game(&self) -> bool {
        self.game_search.kind().is_some()
    }

    /// Whether the first search since the app started has not ended yet.
    pub(super) fn is_starting(&self) -> bool {
        self.game_search.kind() == Some(SearchKind::Startup)
    }

    /// Asks for a search, which replaces one that is due or running.
    pub(super) fn request_game_search(&mut self, goal: SearchGoal) {
        self.game_search = GameSearch {
            queued: Some(goal),
            active: None,
        };
        if !self.auto_refresh_enabled {
            self.finish_game_search();
        }
    }

    /// The player's **Scan again**. Does nothing while a search is under way.
    pub(super) fn scan_for_game(&mut self) {
        if !self.is_searching_for_game() {
            self.request_game_search(SearchGoal::Asked);
        }
    }

    /// Forgets a search: the player has chosen, so its result must not be used.
    pub(super) fn drop_game_search(&mut self) {
        self.game_search = GameSearch::default();
    }

    /// Ends the search on the calling thread, for when background work is switched off.
    pub(super) fn finish_game_search(&mut self) {
        let GameSearch { queued, active } = std::mem::take(&mut self.game_search);
        if let Some(goal) = queued {
            let kind = goal.kind();
            let found = search(goal, &self.platform.game_finder(), &self.scanner.hashes());
            self.apply_game_search(kind, Ok(found));
        } else if let Some((kind, job)) = active {
            self.apply_game_search(kind, job.wait());
        }
    }

    /// Start of a frame: shows the result of a search that has ended.
    pub(super) fn collect_game_search(&mut self) {
        if self.is_opening_folder() {
            // The player has chosen. This is only needed if that folder turns out to be wrong.
            return;
        }
        let Some((kind, job)) = &self.game_search.active else {
            return;
        };
        let kind = *kind;
        let Some(found) = job.poll() else {
            return;
        };
        self.game_search.active = None;
        self.apply_game_search(kind, found);
    }

    /// End of a frame: starts the search that is due.
    pub(super) fn start_game_search(&mut self, ctx: &egui::Context) {
        let Some(goal) = self.game_search.queued.take() else {
            return;
        };
        let kind = goal.kind();
        let (find, hashes) = (self.platform.game_finder(), self.scanner.hashes());
        match Job::start("game-search", ctx, move || search(goal, &find, &hashes)) {
            Ok(job) => self.game_search.active = Some((kind, job)),
            Err(err) => self.apply_game_search(kind, Err(err)),
        }
    }

    fn apply_game_search(&mut self, kind: SearchKind, found: Result<Found, String>) {
        match found {
            Ok(Found { open, installs }) => {
                let nothing = open.is_none() && installs.is_empty();
                self.discovered_installs = installs;
                self.game_not_found = nothing;
                if let Some((dir, read)) = open {
                    self.show_found_folder(dir, read);
                } else if nothing && kind == SearchKind::Asked {
                    self.push_toast(
                        true,
                        "Fable was not found on this PC.".to_owned(),
                        None,
                    );
                }
            }
            Err(err) => {
                self.push_toast(true, format!("Could not look for the game: {err}"), None);
            }
        }
        if kind == SearchKind::Startup {
            self.advance_install_queue();
        }
    }

    /// Opens the folder the app starts with. It was already read, so this waits for no drive.
    fn show_found_folder(&mut self, dir: PathBuf, read: FolderRead) {
        self.mods_dir = derive_mods_dir(Some(&dir));
        self.game_dir = Some(dir);
        self.library_edited();
        self.apply_folder(read);
        self.scanner.request(HashMode::Cached);
        if self.active_page == ActivePage::Home {
            self.active_page = self.start_page();
        }
    }
}
