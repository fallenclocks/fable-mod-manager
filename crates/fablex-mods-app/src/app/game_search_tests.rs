//! The search for the game against a slow drive and a quick player. Searches are held at a gate,
//! never timed: anything that waited for one on the window's thread would never return.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use tempfile::TempDir;

use super::scan_tests::{make_library, BROKEN};
use super::*;
use crate::discovery::{InstallState, Store};

/// A shell whose search for the game waits at a gate.
struct SlowDrive {
    finder: GameFinder,
}

impl fmt::Debug for SlowDrive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SlowDrive")
    }
}

impl AppPlatform for SlowDrive {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        None
    }
    fn open_local_path(&mut self, _path: &Path) -> Result<(), String> {
        Ok(())
    }
    fn game_finder(&self) -> GameFinder {
        Arc::clone(&self.finder)
    }
}

struct Gate {
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    searches: Arc<AtomicUsize>,
}

impl Gate {
    /// A shell that finds `installs` once it is let through.
    fn new(installs: Vec<DiscoveredInstall>) -> (Self, Box<SlowDrive>) {
        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let held = Mutex::new((entered_tx, release_rx));
        let searches = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&searches);
        let finder: GameFinder = Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            let held = held.lock().unwrap();
            let _ = held.0.send(());
            let _ = held.1.recv();
            installs.clone()
        });
        let gate = Self {
            entered,
            release,
            searches,
        };
        (gate, Box::new(SlowDrive { finder }))
    }

    fn wait_until_searching(&self) {
        self.entered.recv_timeout(BROKEN).unwrap();
    }

    fn searches(&self) -> usize {
        self.searches.load(Ordering::SeqCst)
    }
}

fn copy_of_game(path: &Path) -> DiscoveredInstall {
    DiscoveredInstall {
        path: path.to_path_buf(),
        store: Store::Steam,
        state: InstallState::Modded,
    }
}

fn window(app: ModsApp) -> Harness<'static, ModsApp> {
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(crate::install_windows_fonts)
        .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
    // The first frame starts the search.
    harness.step();
    harness
}

fn draw_until(harness: &mut Harness<'static, ModsApp>, done: impl Fn(&ModsApp) -> bool) {
    let start = Instant::now();
    while !done(harness.state()) {
        assert!(start.elapsed() < BROKEN);
        harness.step();
        std::thread::yield_now();
    }
    harness.step();
}

fn click(harness: &mut Harness<'static, ModsApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.step();
    harness.step();
}

#[test]
fn window_is_usable_while_a_slow_drive_is_searched_once() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let (gate, shell) = Gate::new(vec![copy_of_game(tmp.path())]);
    let mut h = window(ModsApp::start(|| None, Vec::new(), shell));
    gate.wait_until_searching();

    h.get_by_label("Looking for Fable…");
    assert!(h.query_all_by_label_contains("Set up mods").next().is_none());
    click(&mut h, "Settings");
    assert_eq!(h.state().active_page, ActivePage::Preferences);
    click(&mut h, "Home");
    h.get_by_label("Looking for Fable…");

    gate.release.send(()).unwrap();
    draw_until(&mut h, |app| !app.is_searching_for_game());
    assert_eq!(h.state().game_dir(), Some(tmp.path()));
    assert_eq!(h.state().report().unwrap().mods.len(), 1);
    assert_eq!(h.state().active_page, ActivePage::Mods);
    assert!(h.query_by_label("Looking for Fable…").is_none());
    draw_until(&mut h, |app| !app.is_scanning());
    assert_eq!(gate.searches(), 1, "one search per start");
}

#[test]
fn a_known_folder_on_a_slow_drive_is_waited_for_off_the_window_and_no_store_is_searched() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let (gate, shell) = Gate::new(Vec::new());
    let (answer, drive) = mpsc::channel::<PathBuf>();
    let mut h = window(ModsApp::start(move || drive.recv().ok(), Vec::new(), shell));
    h.run_steps(5);
    h.get_by_label("Looking for Fable…");

    answer.send(tmp.path().to_path_buf()).unwrap();
    draw_until(&mut h, |app| !app.is_searching_for_game());
    assert_eq!(h.state().game_dir(), Some(tmp.path()));
    assert_eq!(gate.searches(), 0);
}

#[test]
fn a_folder_picked_during_the_search_is_kept() {
    let tmp = TempDir::new().unwrap();
    let (found, picked) = (tmp.path().join("Found"), tmp.path().join("Picked"));
    make_library(&found, &["mod_a", "mod_b"]);
    make_library(&picked, &["mod_c"]);
    let (gate, shell) = Gate::new(vec![copy_of_game(&found)]);
    let mut h = window(ModsApp::start(|| None, Vec::new(), shell));
    gate.wait_until_searching();

    h.state_mut().open_game_dir(picked.clone(), false);
    h.step();
    gate.release.send(()).unwrap();
    draw_until(&mut h, |app| !app.is_scanning());
    h.run_steps(5);
    assert!(!h.state().is_searching_for_game());
    assert_eq!(h.state().game_dir(), Some(picked.as_path()));
    assert_eq!(h.state().report().unwrap().mods[0].mod_id, "mod_c");
    assert!(h.state().discovered_installs.is_empty(), "the old result is not used");
}

#[test]
fn scan_again_shows_progress_and_ignores_repeat_clicks() {
    let (gate, shell) = Gate::new(Vec::new());
    let mut h = window(ModsApp::start(|| None, Vec::new(), shell));
    gate.wait_until_searching();
    gate.release.send(()).unwrap();
    draw_until(&mut h, |app| !app.is_searching_for_game());
    assert!(h.state().toasts.is_empty(), "nobody asked for this search");
    h.get_by_label("Set up mods (0 of 4 done)");

    click(&mut h, "Scan again");
    gate.wait_until_searching();
    h.get_by_label("Looking for Fable…");
    let button = h.get_by_label("Scan again");
    assert!(button.accesskit_node().is_disabled());
    for _ in 0..3 {
        h.state_mut().scan_for_game();
        h.step();
    }
    gate.release.send(()).unwrap();
    draw_until(&mut h, |app| !app.is_searching_for_game());
    assert!(h.query_all_by_label_contains("Fable was not found on this PC.").count() >= 1);
    // It says where the folder is, and never leaves only "choose the folder".
    h.get_by_label_contains("Browse local files");
    h.get_by_label("Choose game folder…");
    assert!(h.query_by_label("Choose the folder that contains Fable.exe.").is_none());
    assert_eq!(gate.searches(), 2, "one at the start and one for the clicks");
}

#[test]
fn a_failed_search_is_reported_and_can_be_repeated() {
    let shell = Box::new(SlowDrive {
        finder: Arc::new(|| panic!("injected failure")),
    });
    let mut h = window(ModsApp::start(|| None, Vec::new(), shell));
    draw_until(&mut h, |app| !app.is_searching_for_game());
    h.get_by_label_contains("Could not look for the game: injected failure");
    assert!(!h.get_by_label("Scan again").accesskit_node().is_disabled());
}

#[test]
fn a_mod_opened_with_the_app_waits_for_the_library() {
    let tmp = TempDir::new().unwrap();
    let game = tmp.path().join("Game");
    make_library(&game, &["mod_a"]);
    let unpacked = tmp.path().join("Unpacked");
    make_library(&unpacked, &["mod_new"]);
    let new_mod = unpacked.join("FableExtMods/mod_new");
    fs::remove_dir_all(new_mod.join("plugins")).unwrap();
    let (gate, shell) = Gate::new(vec![copy_of_game(&game)]);
    let mut h = window(ModsApp::start(|| None, vec![new_mod], shell));
    gate.wait_until_searching();
    assert!(h.state().active_install_plan.is_none());

    gate.release.send(()).unwrap();
    // It is offered now.
    draw_until(&mut h, |app| app.active_install_plan.is_some());
}
