//! **Check my setup** and opening a chosen folder against slow drives and a quick player. The work
//! is held at a gate, never timed: anything that waited for it on the window's thread would never
//! return.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use tempfile::TempDir;

use super::scan_tests::{make_library, BROKEN};
use super::*;
use crate::scan::read_folder;

/// A folder picker that answers with the next folder in line.
#[derive(Debug, Default)]
struct Picker(VecDeque<PathBuf>);

impl AppPlatform for Picker {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        None
    }
    fn open_local_path(&mut self, _path: &Path) -> Result<(), String> {
        Ok(())
    }
    fn pick_game_folder(&mut self) -> Option<PathBuf> {
        self.0.pop_front()
    }
}

/// Where a worker stops until the test lets it go on.
pub(super) struct Gate {
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    visits: Arc<AtomicUsize>,
}

impl Gate {
    pub(super) fn new() -> (Self, impl Fn() + Send + Sync + 'static) {
        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let held = Mutex::new((entered_tx, release_rx));
        let visits = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&visits);
        let pass = move || {
            count.fetch_add(1, Ordering::SeqCst);
            let held = held.lock().unwrap();
            let _ = held.0.send(());
            let _ = held.1.recv();
        };
        let gate = Self {
            entered,
            release,
            visits,
        };
        (gate, pass)
    }

    pub(super) fn wait_until_working(&self) {
        self.entered.recv_timeout(BROKEN).unwrap();
    }

    pub(super) fn release(&self) {
        self.release.send(()).unwrap();
    }

    pub(super) fn visits(&self) -> usize {
        self.visits.load(Ordering::SeqCst)
    }
}

fn app(open: Option<&Path>, picks: &[&Path]) -> ModsApp {
    let picker = Picker(picks.iter().map(|p| p.to_path_buf()).collect());
    ModsApp::new(open.map(Path::to_path_buf), Vec::new(), Box::new(picker))
}

/// Holds every check. The report has its number and the name of the folder it looked at.
fn hold_checks(app: &mut ModsApp) -> Gate {
    let (gate, pass) = Gate::new();
    let number = AtomicUsize::new(0);
    app.setup_check.check = Arc::new(move |options| {
        let number = number.fetch_add(1, Ordering::SeqCst) + 1;
        pass();
        let dir = options.game_dir.as_ref().unwrap().file_name().unwrap();
        let mut report = fablex_cli::commands::doctor::inspect_install(options);
        report.checks.truncate(1);
        report.checks[0].id = "test".to_owned();
        report.checks[0].title = format!("report {number} of {}", dir.to_string_lossy());
        report
    });
    gate
}

fn hold_reads(app: &mut ModsApp) -> Gate {
    let (gate, pass) = Gate::new();
    app.folder_opening.read = Arc::new(move |inputs, hashes| {
        pass();
        read_folder(inputs, hashes)
    });
    gate
}

pub(crate) fn window(app: ModsApp) -> Harness<'static, ModsApp> {
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(crate::install_windows_fonts)
        .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
    harness.step();
    harness
}

pub(crate) fn draw_until(harness: &mut Harness<'static, ModsApp>, done: impl Fn(&ModsApp) -> bool) {
    let start = Instant::now();
    while !done(harness.state()) {
        assert!(start.elapsed() < BROKEN);
        harness.step();
        std::thread::yield_now();
    }
    harness.step();
}

pub(super) fn click(harness: &mut Harness<'static, ModsApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.step();
    harness.step();
}

pub(super) fn is_disabled(harness: &Harness<'static, ModsApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().is_disabled()
}

fn first_mod(harness: &Harness<'static, ModsApp>) -> String {
    harness.state().report().unwrap().mods[0].mod_id.clone()
}

/// Two game folders with a (stand-in) game and one mod each.
fn two_games(tmp: &TempDir) -> (PathBuf, PathBuf) {
    let games = (tmp.path().join("First"), tmp.path().join("Second"));
    make_library(&games.0, &["mod_a"]);
    make_library(&games.1, &["mod_b"]);
    for game in [&games.0, &games.1] {
        std::fs::write(game.join("Fable.exe"), b"stand-in").unwrap();
    }
    games
}

#[test]
fn setup_check_shows_progress_and_ignores_repeat_clicks() {
    let tmp = TempDir::new().unwrap();
    let (first, _) = two_games(&tmp);
    let mut app = app(Some(&first), &[]);
    let gate = hold_checks(&mut app);
    let mut h = window(app);

    h.state_mut().navigate_to_page(ActivePage::Doctor);
    h.step();
    gate.wait_until_working();
    h.run_steps(3);
    h.get_by_label("Checking your setup…");
    assert!(is_disabled(&h, "Check again") && is_disabled(&h, "Copy report"));
    for _ in 0..3 {
        h.state_mut().request_setup_check();
        h.step();
    }
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_setup());
    h.get_by_label("report 1 of First");
    assert!(h.query_by_label("Checking your setup…").is_none());
    assert_eq!(gate.visits(), 1);

    click(&mut h, "Check again");
    gate.wait_until_working();
    assert!(h.query_by_label("report 1 of First").is_none());
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_setup());
    h.get_by_label("report 2 of First");
}

#[test]
fn file_check_runs_in_the_background_and_belongs_to_the_shown_file() {
    let tmp = TempDir::new().unwrap();
    let (first, _) = two_games(&tmp);
    let mut app = app(Some(&first), &[]);
    let (gate, pass) = Gate::new();
    app.file_check.hash = Arc::new(move |path, stop| {
        pass();
        crate::updater::sha256_file_hex_until(path, stop)
    });
    let paths = [tmp.path().join("one.zip"), tmp.path().join("two.zip")];
    for path in &paths {
        std::fs::write(path, path.to_string_lossy().as_bytes()).unwrap();
    }
    let sums = paths.each_ref().map(|p| crate::updater::sha256_file_hex(p).unwrap());
    app.updater.package_path = paths[0].display().to_string();
    app.updater.expected_sha256 = format!(" {} ", sums[0].to_uppercase());
    app.active_page = ActivePage::Updates;
    let mut h = window(app);
    let ctx = h.ctx.clone();
    h.get_by_label("Advanced").click();
    h.run_steps(8);

    click(&mut h, "Check file");
    gate.wait_until_working();
    h.get_by_label("Checking the file…");
    assert!(is_disabled(&h, "Check file") && is_disabled(&h, "Replace file"));
    for _ in 0..3 {
        h.state_mut().request_file_check(&ctx);
        h.step();
    }
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_file());
    h.get_by_label("The file matches the checksum.");
    assert_eq!(gate.visits(), 1, "read once, whatever was clicked");

    // Another file is chosen while the first is read: its result must not be shown for it.
    click(&mut h, "Check file");
    gate.wait_until_working();
    assert!(h.state().updater.verification.is_none());
    h.state_mut().updater.package_path = paths[1].display().to_string();
    h.step();
    assert!(!h.state().is_checking_file());
    gate.release();
    click(&mut h, "Check file");
    gate.wait_until_working();
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_file());
    let result = h.state().updater.verification.clone().unwrap();
    assert_eq!((result.verified, result.actual_hex), (false, sums[1].clone()));
    h.get_by_label("The file does not match. Do not use it.");

    // A file that cannot be read is reported, and the check can be repeated.
    std::fs::remove_file(&paths[1]).unwrap();
    click(&mut h, "Check file");
    gate.wait_until_working();
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_file());
    h.get_by_label_contains("Could not check the file:");
    assert!(!is_disabled(&h, "Check file"));
}

#[test]
fn setup_check_from_before_an_edit_is_run_again() {
    let tmp = TempDir::new().unwrap();
    let (first, _) = two_games(&tmp);
    let mut app = app(Some(&first), &[]);
    let gate = hold_checks(&mut app);
    let mut h = window(app);

    h.state_mut().navigate_to_page(ActivePage::Doctor);
    h.step();
    gate.wait_until_working();
    h.state_mut().commit_single_mod_toggle("mod_a".to_owned(), false);
    h.step();
    assert_eq!(gate.visits(), 1, "never two at once");
    gate.release();
    let start = Instant::now();
    while gate.entered.try_recv().is_err() {
        assert!(start.elapsed() < BROKEN);
        assert!(h.state().setup_report.is_none(), "the old report is not shown");
        h.step();
    }
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_setup());
    h.get_by_label("report 2 of First");
}

#[test]
fn setup_check_is_dropped_when_the_page_or_folder_changes() {
    let tmp = TempDir::new().unwrap();
    let (first, second) = two_games(&tmp);
    let mut app = app(Some(&first), &[&second]);
    let gate = hold_checks(&mut app);
    let mut h = window(app);

    h.state_mut().navigate_to_page(ActivePage::Doctor);
    h.step();
    gate.wait_until_working();
    h.state_mut().pick_and_open_game_folder();
    draw_until(&mut h, |app| !app.is_opening_folder());
    assert!(!h.state().is_checking_setup());

    h.state_mut().navigate_to_page(ActivePage::Doctor);
    h.step();
    gate.release();
    let start = Instant::now();
    while gate.entered.try_recv().is_err() {
        assert!(start.elapsed() < BROKEN);
        h.step();
    }
    gate.release();
    draw_until(&mut h, |app| !app.is_checking_setup());
    h.get_by_label("report 2 of Second");

    click(&mut h, "Check again");
    gate.wait_until_working();
    h.state_mut().navigate_to_page(ActivePage::Mods);
    gate.release();
    h.run_steps(5);
    assert!(h.state().setup_report.is_none());
}

#[test]
fn failed_setup_check_is_reported_and_can_be_repeated() {
    let tmp = TempDir::new().unwrap();
    let (first, _) = two_games(&tmp);
    let mut app = app(Some(&first), &[]);
    app.setup_check.check = Arc::new(|_| panic!("injected failure"));
    let mut h = window(app);
    h.state_mut().navigate_to_page(ActivePage::Doctor);
    draw_until(&mut h, |app| !app.is_checking_setup());
    h.get_by_label_contains("Could not check your setup: injected failure");
    assert!(!is_disabled(&h, "Check again"));
}

#[test]
fn chosen_folder_is_read_while_the_window_stays_usable() {
    let tmp = TempDir::new().unwrap();
    let (first, second) = two_games(&tmp);
    let mut app = app(Some(&first), &[&second, &first]);
    let saved = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&saved);
    app.set_on_game_dir_changed(move |dir| log.lock().unwrap().push(dir.to_path_buf()));
    let gate = hold_reads(&mut app);
    let mut h = window(app);

    click(&mut h, "Settings");
    click(&mut h, "Change folder…");
    gate.wait_until_working();
    h.get_by_label_contains("Opening ");
    assert!(is_disabled(&h, "Change folder…"));
    for _ in 0..3 {
        h.state_mut().pick_and_open_game_folder();
        h.step();
    }
    click(&mut h, "Mods");
    assert_eq!(first_mod(&h), "mod_a", "the old folder stays until the new one is read");
    assert!(saved.lock().unwrap().is_empty());

    gate.release();
    draw_until(&mut h, |app| !app.is_opening_folder());
    assert_eq!(first_mod(&h), "mod_b");
    assert_eq!(h.state().game_dir(), Some(second.as_path()));
    assert_eq!(h.state().active_page, ActivePage::Mods);
    assert!(h.query_by_label_contains("Opening ").is_none());
    assert_eq!(*saved.lock().unwrap(), [second]);
    assert_eq!(gate.visits(), 1);
}

#[test]
fn folder_opened_meanwhile_wins_over_one_still_being_read() {
    let tmp = TempDir::new().unwrap();
    let (first, second) = two_games(&tmp);
    let mut app = app(None, &[&first]);
    let gate = hold_reads(&mut app);
    let mut h = window(app);
    h.state_mut().pick_and_open_game_folder();
    h.step();
    gate.wait_until_working();
    h.state_mut().open_game_dir(second.clone(), true);
    gate.release();
    h.run_steps(5);
    assert!(!h.state().is_opening_folder());
    assert_eq!(h.state().game_dir(), Some(second.as_path()));
    assert_eq!(first_mod(&h), "mod_b");
}

#[test]
fn choosing_the_open_folder_again_keeps_an_edit_made_meanwhile() {
    let tmp = TempDir::new().unwrap();
    let (first, _) = two_games(&tmp);
    let mut app = app(Some(&first), &[&first]);
    let (gate, pass) = Gate::new();
    // Read first and held afterwards, so what it read is older than the edit.
    app.folder_opening.read = Arc::new(move |inputs, hashes| {
        let read = read_folder(inputs, hashes);
        pass();
        read
    });
    let mut h = window(app);
    h.state_mut().pick_and_open_game_folder();
    h.step();
    gate.wait_until_working();
    h.state_mut().commit_single_mod_toggle("mod_a".to_owned(), false);
    let off = h.state().report().unwrap().mods[0].player_off;
    gate.release();
    let start = Instant::now();
    while gate.entered.try_recv().is_err() {
        assert!(start.elapsed() < BROKEN);
        h.step();
    }
    gate.release();
    draw_until(&mut h, |app| !app.is_opening_folder());
    assert_eq!(h.state().report().unwrap().mods[0].player_off, off);
}

#[test]
fn wrong_or_unreadable_folder_changes_nothing() {
    let tmp = TempDir::new().unwrap();
    let (first, second) = two_games(&tmp);
    let empty = tmp.path().join("Empty");
    std::fs::create_dir(&empty).unwrap();
    let mut app = app(Some(&first), &[&empty, &second]);
    app.folder_opening.read = Arc::new(|_, _| panic!("injected failure"));
    let mut h = window(app);

    h.state_mut().pick_and_open_game_folder();
    draw_until(&mut h, |app| !app.is_opening_folder());
    h.get_by_label_contains("That folder does not contain Fable.exe.");
    h.state_mut().pick_and_open_game_folder();
    draw_until(&mut h, |app| !app.is_opening_folder());
    h.get_by_label_contains("Could not open that folder: injected failure");
    assert_eq!(h.state().game_dir(), Some(first.as_path()));
    assert_eq!(first_mod(&h), "mod_a");
}
