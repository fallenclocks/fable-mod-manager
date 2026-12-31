//! Background scans against player edits. Worker threads are held at a gate, never timed.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use tempfile::TempDir;

use super::*;
use crate::conflicts;
use crate::hash_cache::HashMode;
use crate::scan::{scan_library, ScanFn};

/// Only reached when a test is broken; no test waits this long to pass.
pub(crate) const BROKEN: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct NoShell;

impl AppPlatform for NoShell {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        None
    }
    fn open_local_path(&mut self, _path: &Path) -> Result<(), String> {
        Ok(())
    }
}

pub(crate) fn make_library(game_dir: &Path, ids: &[&str]) {
    for id in ids {
        let dir = game_dir.join("FableExtMods").join(id);
        fs::create_dir_all(dir.join("plugins")).unwrap();
        fs::write(dir.join("plugins/native.dll"), id.as_bytes()).unwrap();
        fs::write(dir.join("config.defaults.toml"), "speed = 1\n").unwrap();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0", "abi_version": "0.3", "tiers": {{"plugins": ["plugins/native.dll"]}}}}"#
            ),
        )
        .unwrap();
    }
}

pub(crate) fn open_app(game_dir: &Path) -> ModsApp {
    ModsApp::new(Some(game_dir.to_path_buf()), Vec::new(), Box::new(NoShell))
}

/// Runs the scan parts of one frame. The receiver hears when a worker asks for a repaint.
pub(crate) fn frame(app: &mut ModsApp) -> mpsc::Receiver<()> {
    // A new context each time: egui reports a repaint request only once per drawn frame.
    let ctx = egui::Context::default();
    let (tx, woken) = mpsc::channel();
    ctx.set_request_repaint_callback(move |info| {
        if info.delay.is_zero() {
            let _ = tx.send(());
        }
    });
    app.collect_background_scan();
    app.start_background_scan(&ctx);
    woken
}

/// Holds every scan after it has read the library and before it reports.
pub(crate) struct Gate {
    has_read: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    pub(crate) scans: Arc<AtomicUsize>,
    most_at_once: Arc<AtomicUsize>,
}

impl Gate {
    pub(crate) fn install(app: &mut ModsApp) -> Self {
        let (read_tx, has_read) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let (read_tx, release_rx) = (Mutex::new(read_tx), Mutex::new(release_rx));
        let scans = Arc::new(AtomicUsize::new(0));
        let most_at_once = Arc::new(AtomicUsize::new(0));
        let running = AtomicUsize::new(0);
        let (count, most) = (Arc::clone(&scans), Arc::clone(&most_at_once));
        let scan: ScanFn = Arc::new(move |inputs, hashes, cancel| {
            count.fetch_add(1, Ordering::SeqCst);
            most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            let result = scan_library(inputs, hashes, cancel);
            let _ = read_tx.lock().unwrap().send(());
            let _ = release_rx.lock().unwrap().recv();
            running.fetch_sub(1, Ordering::SeqCst);
            result
        });
        app.scanner.set_scan_fn(scan);
        Self {
            has_read,
            release,
            scans,
            most_at_once,
        }
    }

    pub(crate) fn wait_until_read(&self) {
        self.has_read.recv_timeout(BROKEN).unwrap();
    }

    /// Lets the held scan report and waits for its repaint request.
    pub(crate) fn finish(&self, woken: &mpsc::Receiver<()>) {
        self.release.send(()).unwrap();
        woken.recv_timeout(BROKEN).unwrap();
    }
}

fn is_off(app: &ModsApp, id: &str) -> bool {
    let mods = &app.report.as_ref().unwrap().mods;
    mods.iter().find(|m| m.mod_id == id).unwrap().player_off
}

#[test]
fn result_read_before_an_edit_is_dropped_and_read_again() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a", "mod_b"]);
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);

    let woken = frame(&mut app);
    gate.wait_until_read();
    app.commit_single_mod_toggle("mod_a".to_owned(), false);
    app.move_mod_by("mod_a", 1);
    assert!(is_off(&app, "mod_a"), "the edit must show without a scan");
    gate.finish(&woken);

    let woken = frame(&mut app);
    assert!(is_off(&app, "mod_a"), "an older result must not undo the edit");
    assert_eq!(app.ordered_mod_entries()[1].mod_id, "mod_a");
    assert!(app.tools.security_audits.is_empty(), "nothing of it is used");

    gate.wait_until_read();
    gate.finish(&woken);
    frame(&mut app);
    assert!(is_off(&app, "mod_a"));
    assert_eq!(app.ordered_mod_entries()[1].mod_id, "mod_a");
    assert_eq!(app.tools.security_audits.len(), 2);
    assert!(!app.is_scanning());
}

fn save_link(app: &mut ModsApp, id: &str, url: Option<&str>) {
    let mods = &app.report.as_ref().unwrap().mods;
    let entry = mods.iter().find(|m| m.mod_id == id).unwrap().clone();
    let url = url.map(|url| SourceUrl::parse(url).unwrap());
    app.apply_inspector_link_action(
        &egui::Context::default(),
        &entry,
        crate::source_links_ui::LinkAction::Save(url),
    );
}

#[test]
fn mods_are_numbered_as_they_load_and_marked_only_when_that_is_wrong() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["alpha", "bravo", "mid", "zeta"]);
    let mods_dir = tmp.path().join("FableExtMods");
    for (id, needs) in [("alpha", "zeta"), ("bravo", "zeta")] {
        let manifest = serde_json::json!({
            "schema_version": 1, "mod_id": id, "name": id, "version": "1.0.0",
            "dependencies": { needs: "*" },
        });
        fs::write(mods_dir.join(id).join("manifest.json"), manifest.to_string()).unwrap();
    }
    let mut app = open_app(tmp.path());
    let order = |app: &ModsApp| -> Vec<String> {
        app.ordered_mod_entries().into_iter().map(|m| m.mod_id).collect()
    };
    let marked = |app: &ModsApp| app.out_of_order_mods.keys().cloned().collect::<Vec<_>>();
    let automatic = ["mid", "zeta", "alpha", "bravo"];
    assert_eq!(order(&app), automatic, "FableExt loads zeta before the mods that need it");
    assert!(marked(&app).is_empty());

    // Moving one keeps the others as they loaded, so nothing else goes wrong.
    app.move_mod_by("mid", 3);
    assert_eq!(order(&app), ["zeta", "alpha", "bravo", "mid"]);
    assert!(marked(&app).is_empty());
    app.move_mod_by("alpha", -1);
    assert_eq!(marked(&app), ["alpha"], "now it does load too early");

    // A mod that does not load is not in the wrong place.
    app.commit_single_mod_toggle("alpha".to_owned(), false);
    assert!(marked(&app).is_empty());
    app.commit_single_mod_toggle("alpha".to_owned(), true);
    assert_eq!(marked(&app), ["alpha"]);

    fablex_install::clear_load_order(&mods_dir).unwrap();
    app.refresh_switches();
    assert_eq!(order(&app), automatic, "also right after a reset");
    assert!(marked(&app).is_empty());
    let reopened = scan::read_library_state(&mods_dir).unwrap();
    assert_eq!(app.report.as_ref().unwrap().mods, reopened.report.mods);
    assert!(reopened.out_of_order_mods.is_empty());
}

#[test]
fn quick_refresh_after_an_edit_matches_a_full_read() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a", "mod_b", "mod_c"]);
    let mods_dir = tmp.path().join("FableExtMods");
    for id in ["mod_a", "mod_b", "mod_c"] {
        fs::create_dir_all(mods_dir.join(id).join("assets")).unwrap();
        fs::write(mods_dir.join(id).join("assets/shared.dds"), id).unwrap();
    }
    fs::write(
        mods_dir.join("mod_a/manifest.json"),
        r#"{"schema_version": 1, "mod_id": "mod_a", "name": "mod_a", "version": "1.0.0", "dependencies": {"mod_b": "*"}}"#,
    )
    .unwrap();
    let mut app = open_app(tmp.path());

    let check = |app: &ModsApp, what: &str| {
        let full = scan::read_library_state(&mods_dir).unwrap();
        let shown = app.report.as_ref().unwrap();
        assert_eq!(shown.mods, full.report.mods, "{what}");
        assert_eq!(app.explicit_load_order, full.explicit_load_order, "{what}");
        assert_eq!(app.conflict_report, full.conflict_report, "{what}");
        assert_eq!(app.mod_disabled_deps, full.disabled_deps, "{what}");
        assert_eq!(app.out_of_order_mods, full.out_of_order_mods, "{what}");
        assert_eq!(app.global_config_index, full.global_config_index, "{what}");
        assert_eq!(app.history_entries, full.history_entries, "{what}");
    };
    app.commit_single_mod_toggle("mod_c".to_owned(), false);
    check(&app, "switched off");
    app.commit_single_mod_toggle("mod_c".to_owned(), true);
    check(&app, "switched on");
    app.move_mod_by("mod_a", 2);
    check(&app, "moved");
    app.execute_undo();
    check(&app, "undone");
    conflicts::hide_mod_file(&mods_dir.join("mod_b"), "assets/shared.dds").unwrap();
    app.refresh_mod_files("mod_b");
    check(&app, "file hidden");
    app.select_mod("mod_b".to_owned(), None);
    let doc = app.selected_mod_config.as_mut().unwrap();
    doc.fields[0].current_value = crate::config_editor::ConfigValue::Int(9);
    crate::config_editor::save_mod_config(doc).unwrap();
    app.refresh_mod_settings("mod_b");
    check(&app, "settings saved");

    let mut loadout = fablex_install::save_loadout(&mods_dir, "Mine").unwrap();
    loadout.off.insert("mod_c".to_owned());
    loadout.configs.insert("mod_a".to_owned(), "speed = 7\n".to_owned());
    let ids = ["mod_a", "mod_b", "mod_c"].map(str::to_owned);
    let before = fablex_install::apply_full_loadout(&mods_dir, &loadout, &ids).unwrap();
    app.refresh_all_settings();
    check(&app, "loadout applied");
    fablex_install::restore_full_snapshot(&mods_dir, &before).unwrap();
    app.refresh_all_settings();
    check(&app, "loadout undone");

    fs::write(
        mods_dir.join("mod_b/.fablex-install.json"),
        r#"{"schema_version": 1, "mod_id": "mod_b", "archive_name": "b.zip", "sha256": "ab12", "installed_unix_secs": 1, "fablex_version": "0.1.0"}"#,
    )
    .unwrap();
    app.refresh_all();
    save_link(&mut app, "mod_b", Some("https://example.com/b"));
    check(&app, "link saved");
    save_link(&mut app, "mod_b", None);
    check(&app, "link removed");
}

#[test]
fn layout_edit_during_a_scan_is_kept() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);

    let woken = frame(&mut app);
    gate.wait_until_read();
    app.toggle_favorite("mod_a");
    gate.finish(&woken);
    frame(&mut app);
    assert!(app.mod_layout.favorites.contains("mod_a"));
}

#[test]
fn folder_opened_during_a_scan_never_shows_the_old_folder() {
    let tmp = TempDir::new().unwrap();
    let (first, second) = (tmp.path().join("First"), tmp.path().join("Second"));
    make_library(&first, &["mod_a", "mod_b"]);
    make_library(&second, &["mod_c"]);
    let mut app = open_app(&first);
    let gate = Gate::install(&mut app);

    let woken = frame(&mut app);
    gate.wait_until_read();
    app.open_game_dir(second.clone(), false);
    gate.finish(&woken);

    let woken = frame(&mut app);
    let shown = |app: &ModsApp| -> Vec<String> {
        let mods = &app.report.as_ref().unwrap().mods;
        mods.iter().map(|m| m.mod_id.clone()).collect()
    };
    assert_eq!(shown(&app), ["mod_c"]);
    assert!(app.tools.security_audits.is_empty());

    gate.wait_until_read();
    gate.finish(&woken);
    frame(&mut app);
    assert_eq!(shown(&app), ["mod_c"]);
    assert_eq!(app.tools.security_audits[0].mod_id, "mod_c");
}

#[test]
fn requests_during_a_scan_become_one_more_scan_and_a_rehash() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);

    let woken = frame(&mut app);
    gate.wait_until_read();
    app.refresh_all();
    app.refresh_and_rehash();
    for _ in 0..5 {
        app.refresh_all();
        frame(&mut app);
    }
    assert_eq!(gate.scans.load(Ordering::SeqCst), 1);
    assert!(app.is_rehashing(), "asking for fresh hashes must not be lost");
    gate.finish(&woken);

    let woken = frame(&mut app);
    assert!(app.is_rehashing());
    gate.wait_until_read();
    gate.finish(&woken);

    // The list is up to date now. The scan that reads every file again comes after it.
    let woken = frame(&mut app);
    assert!(app.is_rehashing());
    gate.wait_until_read();
    gate.finish(&woken);
    frame(&mut app);
    assert!(!app.is_scanning());
    assert!(!app.is_rehashing());
    assert_eq!(gate.scans.load(Ordering::SeqCst), 3);
    assert_eq!(gate.most_at_once.load(Ordering::SeqCst), 1);
}

#[test]
fn failed_worker_is_reported_once_and_the_next_scan_works() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let mut app = open_app(tmp.path());
    let calls = AtomicUsize::new(0);
    app.scanner
        .set_scan_fn(Arc::new(move |inputs, hashes, cancel| {
            assert!(calls.fetch_add(1, Ordering::SeqCst) >= 2, "injected failure");
            scan_library(inputs, hashes, cancel)
        }));

    for attempt in 0..2 {
        app.scanner.request(HashMode::Cached);
        let woken = frame(&mut app);
        woken.recv_timeout(BROKEN).unwrap();
        frame(&mut app);
        assert!(!app.is_scanning(), "a panic must end the scan");
        assert!(app.report.is_some(), "what was shown stays");
        assert_eq!(app.toasts.len(), usize::from(attempt == 0));
        app.toasts.clear();
    }

    app.scanner.request(HashMode::Cached);
    let woken = frame(&mut app);
    woken.recv_timeout(BROKEN).unwrap();
    frame(&mut app);
    assert_eq!(app.tools.security_audits.len(), 1);
    assert_eq!(app.scan_problem, None);
}

#[test]
fn background_result_keeps_selection_search_and_unsaved_settings() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a", "mod_b"]);
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);
    app.select_mod("mod_b".to_owned(), Some(InspectorTab::Settings));
    app.search_query = "mod".to_owned();
    app.selected_mod_config.as_mut().unwrap().fields[0].current_value =
        crate::config_editor::ConfigValue::Int(42);
    app.config_dirty = true;

    let woken = frame(&mut app);
    gate.wait_until_read();
    gate.finish(&woken);
    frame(&mut app);
    assert_eq!(app.tools.security_audits.len(), 2, "the result was applied");
    assert_eq!(app.selected_mod_id.as_deref(), Some("mod_b"));
    assert_eq!(app.search_query, "mod");
    assert!(app.config_dirty);
    assert_eq!(
        app.selected_mod_config.as_ref().unwrap().fields[0].current_value,
        crate::config_editor::ConfigValue::Int(42)
    );
}

#[test]
fn without_auto_refresh_everything_is_read_on_the_calling_thread() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);
    let _woken = frame(&mut app);
    gate.wait_until_read();

    app.set_auto_refresh(false);
    assert_eq!(app.tools.security_audits.len(), 1);
    assert!(!app.is_scanning());

    make_library(tmp.path(), &["mod_b"]);
    app.refresh_all();
    assert_eq!(app.tools.security_audits.len(), 2);
    gate.release.send(()).unwrap();
    frame(&mut app);
    assert_eq!(app.tools.security_audits.len(), 2);
    assert_eq!(gate.scans.load(Ordering::SeqCst), 1);
}

#[test]
fn mod_folder_can_be_moved_once_the_scan_let_go() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let mut app = open_app(tmp.path());
    let folder = tmp.path().join("FableExtMods/mod_a");
    let dll = folder.join("plugins/native.dll");
    let (opened_tx, opened) = mpsc::channel();
    let opened_tx = Mutex::new(opened_tx);
    // A scan that is always in the middle of hashing a DLL until it is told to stop.
    app.scanner.set_scan_fn(Arc::new(move |_, _, cancel| {
        let _file = fs::File::open(&dll).unwrap();
        let _ = opened_tx.lock().unwrap().send(());
        while !cancel.is_cancelled() {
            std::thread::yield_now();
        }
        None
    }));
    let _woken = frame(&mut app);
    opened.recv_timeout(BROKEN).unwrap();
    let moved = tmp.path().join("moved");
    assert!(fs::rename(&folder, &moved).is_err(), "the scan has it open");

    app.release_library_files();
    fs::rename(&folder, &moved).unwrap();
    assert!(app.is_scanning(), "the interrupted scan is due again");
}

#[test]
fn closing_the_app_does_not_wait_for_a_scan() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a"]);
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);
    let woken = frame(&mut app);
    gate.wait_until_read();
    // The worker is still held here, so waiting for it would never end.
    drop(app);
    gate.finish(&woken);
}

/// Draws whole frames, like the real window, until no scan runs and `app` shows its result.
fn draw_until_idle(harness: &mut Harness<'static, ModsApp>) {
    let start = Instant::now();
    while harness.state().is_scanning() {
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

fn window(app: ModsApp) -> Harness<'static, ModsApp> {
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1100.0, 700.0))
        .with_context_setup(crate::install_windows_fonts)
        .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
    // The first frame starts the first scan.
    harness.step();
    harness
}

#[test]
fn copy_put_back_during_a_scan_stays_installed() {
    let tmp = TempDir::new().unwrap();
    make_library(tmp.path(), &["mod_a", "mod_b"]);
    let mods_dir = tmp.path().join("FableExtMods");
    let kept = mods_dir.join("_kept_mods/2026-01-01T00-00-00Z-1-0");
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join(".fablex-installing.json"),
        r#"{"schema_version":1,"mods":["mod_a"]}"#,
    )
    .unwrap();
    fs::rename(mods_dir.join("mod_a"), kept.join("mod_a")).unwrap();
    let mut app = open_app(tmp.path());
    let gate = Gate::install(&mut app);
    let mut harness = window(app);
    gate.wait_until_read();

    // The held scan has closed its files, so the wait for it only runs into its time limit.
    click(&mut harness, "Fix a problem");
    click(&mut harness, "Get it back…");
    click(&mut harness, "Put it back");
    let shown = |harness: &Harness<'static, ModsApp>| {
        let app = harness.state();
        assert_eq!(app.report.as_ref().unwrap().mods.len(), 2);
        assert!(app.kept_copies_summary().is_none());
    };
    shown(&harness);
    gate.release.send(()).unwrap();
    gate.release.send(()).unwrap();
    draw_until_idle(&mut harness);
    shown(&harness);
    assert!(mods_dir.join("mod_a/manifest.json").is_file());
}

#[test]
fn a_running_scan_never_shows_a_false_state() {
    let tmp = TempDir::new().unwrap();
    let game = tmp.path();
    make_library(game, &["mod_a"]);
    fs::write(game.join("Fable.exe"), b"game").unwrap();
    let mods_dir = game.join("FableExtMods");
    bootstrap::bootstrap_layout(game).unwrap();
    fs::create_dir_all(mods_dir.join("_bin")).unwrap();
    fs::write(mods_dir.join("_bin/fablex_core.dll"), b"core").unwrap();
    // An empty file counts as FableExt's own loader.
    fs::write(game.join("version.dll"), b"").unwrap();
    history::record_event(&mods_dir, HistoryKind::Launch, LAUNCHED_WITH_MODS.to_owned());

    let calm = |harness: &Harness<'static, ModsApp>, when: &str| {
        let app = harness.state();
        assert_eq!(app.report.as_ref().unwrap().mods.len(), 1, "{when}");
        assert!(app.setup_complete(), "{when}");
        for text in ["No mods yet", "Install FableExt", "Set up mods", "were not found"] {
            let found = harness.query_all_by_label_contains(text).next();
            assert!(found.is_none(), "{when}: {text}");
        }
        let running = app.is_game_running();
        let checks = evaluate_launch_readiness(&ReadinessInput {
            has_exe: app.game_files.has_exe,
            bypassed: app.game_files.bypassed,
            install_status: &app.install_status,
            fableext: Some(&app.fableext_status()),
            in_sample_mode: false,
            launch_use_steam: false,
            vanilla_unmounted: app.vanilla_unmounted,
            game_update_status: &app.game_update_status,
            id_table_status: &app.id_table_status,
            disabled_dep_mods: &app.mod_disabled_deps.keys().cloned().collect::<Vec<_>>(),
            out_of_order_mods: &app.out_of_order_mods.keys().cloned().collect::<Vec<_>>(),
            conflict_count: 0,
            recent_log_errors: 0,
        });
        let items = app.attention_items(running, &checks);
        assert!(items.is_empty(), "{when}: {items:?}");
    };

    let mut app = open_app(game);
    let gate = Gate::install(&mut app);
    let mut harness = window(app);
    for page in [ActivePage::Mods, ActivePage::Home, ActivePage::FixProblem] {
        harness.state_mut().navigate_to_page(page);
        harness.step();
        calm(&harness, "first scan running");
    }
    gate.wait_until_read();
    harness.state_mut().library_edited();
    gate.release.send(()).unwrap();
    while gate.scans.load(Ordering::SeqCst) < 2 {
        harness.step();
        std::thread::yield_now();
    }
    gate.wait_until_read();
    calm(&harness, "older result dropped, next scan running");
    gate.release.send(()).unwrap();
    draw_until_idle(&mut harness);
    calm(&harness, "scan finished");
}
