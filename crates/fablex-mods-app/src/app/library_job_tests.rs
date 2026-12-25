//! Slow work on the library while the player goes on clicking. The work is held at a gate: a
//! window that waited for it would never draw again.

use std::fs;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use tempfile::TempDir;

use super::scan_tests::{make_library, open_app, BROKEN};
use super::slow_job_tests::{click, draw_until, is_disabled, window, Gate};
use super::*;

type Window = Harness<'static, ModsApp>;

struct Fixture {
    h: Window,
    gate: Gate,
    mods: PathBuf,
    tmp: TempDir,
}

fn fixture(ids: &[&str]) -> Fixture {
    let tmp = TempDir::new().unwrap();
    let game = tmp.path().join("Fable");
    make_library(&game, ids);
    fs::write(game.join("Fable.exe"), b"stand-in").unwrap();
    let mut app = open_app(&game);
    let (gate, pass) = Gate::new();
    app.jobs.before_work = Some(Arc::new(pass));
    let mut h = window(app);
    draw_until(&mut h, |app| !app.is_scanning());
    Fixture { h, gate, mods: game.join("FableExtMods"), tmp }
}

impl Fixture {
    /// Draws until the work is held at the gate.
    fn until_working(&mut self) {
        let start = Instant::now();
        while self.gate.visits() == 0 {
            assert!(start.elapsed() < BROKEN);
            self.h.step();
        }
        self.gate.wait_until_working();
    }

    fn zip(&self, ids: &[&str]) -> PathBuf {
        let path = self.tmp.path().join("new.zip");
        let entry = |id: &&str| {
            let text = format!(
                r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0"}}"#
            );
            (format!("{id}/manifest.json"), text.into_bytes())
        };
        let entries: Vec<_> = ids.iter().map(entry).collect();
        fablex_install::write_zip_entries(&path, &entries).unwrap();
        path
    }

    /// Opens the install question for a new mod, with the work let through.
    fn ask_to_install(&mut self, ids: &[&str]) {
        let zip = self.zip(ids);
        self.h.state_mut().queue_install_path(zip);
        self.gate.release();
        draw_until(&mut self.h, |app| app.active_install_plan.is_some());
        self.gate.wait_until_working();
    }

    fn installed(&self) -> Vec<String> {
        let mods = self.h.state().ordered_mod_entries();
        mods.into_iter().map(|m| m.mod_id).collect()
    }
}

fn wait_for_progress(h: &mut Window, label: &str) {
    let start = Instant::now();
    while h.query_by_label(label).is_none() {
        assert!(start.elapsed() < BROKEN, "{label}");
        h.step();
    }
}

fn close_requested(h: &mut Window) {
    let id = h.ctx.viewport_id();
    let info = h.input_mut().viewports.entry(id).or_default();
    info.events.push(egui::ViewportEvent::Close);
    h.step();
    let info = h.input_mut().viewports.entry(id).or_default();
    info.events.clear();
}

fn sent(h: &Window, wanted: &egui::ViewportCommand) -> bool {
    let out = h.output().viewport_output.values();
    out.flat_map(|v| &v.commands).any(|c| c == wanted)
}

#[test]
fn an_install_shows_progress_and_takes_no_other_clicks() {
    let mut f = fixture(&["mod_a", "mod_b"]);
    f.ask_to_install(&["new_mod"]);
    let before = f.gate.visits();
    click(&mut f.h, "Install");
    let start = Instant::now();
    while f.gate.visits() == before {
        assert!(start.elapsed() < BROKEN);
        f.h.step();
    }
    f.gate.wait_until_working();
    wait_for_progress(&mut f.h, "Installing new_mod…");
    assert!(is_disabled(&f.h, "Settings"));

    // None of these may do anything now.
    f.h.key_press(egui::Key::Escape);
    f.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    f.h.key_press(egui::Key::Space);
    f.h.step();
    let second = f.zip(&["second_mod"]);
    f.h.state_mut().queue_install_path(second);
    f.h.state_mut().execute_clean_vanilla_restore();
    f.h.run_steps(3);
    assert!(f.h.state().is_changing_library() && !f.h.state().command_palette_open);
    assert_eq!(f.installed(), ["mod_a", "mod_b"]);
    assert!(!f.mods.join("new_mod").exists());

    f.gate.release();
    draw_until(&mut f.h, |app| app.report().unwrap().mods.len() == 3);
    f.h.get_by_label_contains("new_mod v1.0.0 installed");
    // The zip that arrived meanwhile has its turn now.
    f.gate.release();
    draw_until(&mut f.h, |app| app.active_install_plan.is_some());
    assert!(!f.h.state().vanilla_unmounted);
}

#[test]
fn a_write_waits_for_reads_and_reads_wait_for_a_write() {
    let mut f = fixture(&["mod_a"]);
    f.h.state_mut().request_read(LibraryRead::CompareFiles);
    f.until_working();
    f.h.state_mut().execute_clean_vanilla_restore();
    wait_for_progress(&mut f.h, "Waiting for other work on your mods to end.");
    assert_eq!(f.gate.visits(), 1, "nothing is moved while files are read");
    f.h.state_mut().request_read(LibraryRead::SupportReport);
    f.gate.release();
    let start = Instant::now();
    while f.gate.visits() < 2 {
        assert!(start.elapsed() < BROKEN);
        f.h.step();
    }
    f.h.run_steps(5);
    assert_eq!(f.gate.visits(), 2, "the report waits until the mods are off");
    f.gate.release();
    f.gate.release();
    f.gate.release();
    draw_until(&mut f.h, |app| !app.tools.support_bundle_text.is_empty());
    assert!(f.h.state().vanilla_unmounted);
}

#[test]
fn reads_keep_the_window_usable_and_ignore_repeat_clicks() {
    let mut f = fixture(&["mod_a", "mod_b"]);
    f.h.state_mut().tools.tab = ToolsTab::SupportBundle;
    f.h.state_mut().navigate_to_page(ActivePage::Tools);
    f.h.step();
    click(&mut f.h, "Create report");
    f.until_working();
    f.h.step();
    f.h.get_by_label("Creating the report…");
    assert!(is_disabled(&f.h, "Create report"));
    for _ in 0..3 {
        f.h.state_mut().request_read(LibraryRead::SupportReport);
        f.h.step();
    }
    // An edit goes through at once, and the report is made again to match it.
    f.h.state_mut().commit_single_mod_toggle("mod_a".to_owned(), false);
    f.h.step();
    assert!(f.h.state().ordered_mod_entries()[0].player_off);
    f.gate.release();
    let start = Instant::now();
    while f.gate.visits() < 2 {
        assert!(start.elapsed() < BROKEN);
        assert!(f.h.state().tools.support_bundle_text.is_empty(), "out of date");
        f.h.step();
    }
    f.gate.release();
    draw_until(&mut f.h, |app| !app.tools.support_bundle_text.is_empty());
    let text = &f.h.state().tools.support_bundle_text;
    assert!(text.contains("- mod_a v1.0.0") && text.contains("off (player)"), "{text}");
    assert_eq!(f.gate.visits(), 2);
}

#[test]
fn closing_waits_for_files_being_written_only() {
    let mut f = fixture(&["mod_a"]);
    f.h.state_mut().request_read(LibraryRead::SupportReport);
    f.until_working();
    close_requested(&mut f.h);
    assert!(!sent(&f.h, &egui::ViewportCommand::CancelClose), "a report can be cut off");
    f.gate.release();
    draw_until(&mut f.h, |app| !app.tools.support_bundle_text.is_empty());

    let before = f.gate.visits();
    f.h.state_mut().execute_clean_vanilla_restore();
    let start = Instant::now();
    while f.gate.visits() == before {
        assert!(start.elapsed() < BROKEN);
        f.h.step();
    }
    close_requested(&mut f.h);
    assert!(sent(&f.h, &egui::ViewportCommand::CancelClose));
    f.h.step();
    f.h.get_by_label("The app closes when this is done.");
    f.gate.release();
    let start = Instant::now();
    while !sent(&f.h, &egui::ViewportCommand::Close) {
        assert!(start.elapsed() < BROKEN);
        f.h.step();
    }
    assert!(f.h.state().vanilla_unmounted);
}

#[test]
fn a_window_that_goes_away_during_an_install_leaves_it_complete() {
    let mut f = fixture(&["mod_a"]);
    f.ask_to_install(&["new_mod", "other_mod"]);
    let before = f.gate.visits();
    click(&mut f.h, "Install");
    let start = Instant::now();
    while f.gate.visits() == before {
        assert!(start.elapsed() < BROKEN);
        f.h.step();
    }
    let Fixture { h, gate, mods, tmp } = f;
    gate.release();
    drop(h);
    assert!(mods.join("new_mod/manifest.json").is_file());
    assert!(mods.join("other_mod/manifest.json").is_file());
    drop(tmp);
}

#[test]
fn failed_work_is_reported_and_the_window_comes_back() {
    let mut f = fixture(&["mod_a"]);
    f.h.state_mut().jobs.before_work = Some(Arc::new(|| panic!("injected failure")));
    f.h.state_mut().execute_clean_vanilla_restore();
    draw_until(&mut f.h, |app| !app.is_changing_library());
    f.h.get_by_label_contains("That did not work: injected failure");
    assert!(!is_disabled(&f.h, "Settings"));
    assert_eq!(f.installed(), ["mod_a"]);
    f.h.state_mut().request_read(LibraryRead::LoadTimes { announce: true });
    draw_until(&mut f.h, |app| !app.is_reading(&LibraryRead::LoadTimes { announce: true }));
    assert!(f.h.state().tools.benchmark_report.is_none());
}

#[test]
fn refresh_is_ignored_while_one_is_on_its_way() {
    let mut f = fixture(&["mod_a"]);
    let (gate, pass) = Gate::new();
    let modes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&modes);
    f.h.state_mut().scanner.set_scan_fn(Arc::new(move |inputs, hashes, cancel| {
        log.lock().unwrap().push(inputs.hash_mode);
        pass();
        crate::scan::scan_library(inputs, hashes, cancel)
    }));
    f.h.state_mut().refresh_and_rehash();
    f.h.step();
    gate.wait_until_working();
    let generation = f.h.state().scanner.generation();
    for _ in 0..3 {
        f.h.state_mut().refresh_and_rehash();
        f.h.step();
    }
    assert_eq!(f.h.state().scanner.generation(), generation);
    assert!(f.h.query_by_label("Refresh").is_none(), "a spinner takes its place");
    // The list is shown first, then every file is read again.
    make_library(f.mods.parent().unwrap(), &["mod_b"]);
    gate.release();
    let start = Instant::now();
    while modes.lock().unwrap().len() < 2 {
        assert!(start.elapsed() < BROKEN);
        f.h.step();
    }
    assert_eq!(f.installed(), ["mod_a", "mod_b"]);
    assert!(f.h.state().is_rehashing());
    gate.release();
    draw_until(&mut f.h, |app| !app.is_rehashing());
    f.h.step();
    f.h.get_by_label("Refresh");
    assert_eq!(modes.lock().unwrap()[..2], [HashMode::Cached, HashMode::Rehash]);
}

/// Holds a file that is being read, after `f` has asked for it.
fn read_a_file(f: &mut Fixture) {
    let archive = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fablex-install/tests/fixtures/archives/rar5.rar");
    f.h.state_mut().queue_install_path(archive);
    f.until_working();
    wait_for_progress(&mut f.h, "Reading rar5.rar…");
}

fn nothing_is_staged(f: &Fixture) -> bool {
    fs::read_dir(f.mods.join("_incoming")).map_or(true, |mut left| left.next().is_none())
}

#[test]
fn reading_a_file_can_be_cancelled() {
    let mut f = fixture(&["mod_a"]);
    read_a_file(&mut f);
    click(&mut f.h, "Cancel");
    wait_for_progress(&mut f.h, "Cancelling…");
    f.gate.release();
    draw_until(&mut f.h, |app| !app.is_changing_library());
    assert!(f.h.state().active_install_plan.is_none());
    assert!(nothing_is_staged(&f));
    // The person asked for it, so there is nothing to report.
    assert!(f.h.query_by_label_contains("Cancel").is_none());
}

#[test]
fn closing_the_window_stops_the_reading_of_a_file() {
    let mut f = fixture(&["mod_a"]);
    read_a_file(&mut f);
    close_requested(&mut f.h);
    f.h.get_by_label("The app closes when this is done.");
    f.gate.release();
    draw_until(&mut f.h, |app| !app.is_changing_library());
    assert!(f.h.state().active_install_plan.is_none() && nothing_is_staged(&f));
}

#[test]
fn downloads_of_every_kind_are_found_without_blocking_the_window() {
    let mut f = fixture(&["mod_a"]);
    let downloads = f.mods.join("_downloads");
    fs::create_dir_all(&downloads).unwrap();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fablex-install/tests/fixtures/archives");
    for name in ["rar5.rar", "rar4.rar", "lzma2.7z", "password.7z"] {
        fs::copy(samples.join(name), downloads.join(name)).unwrap();
    }
    fs::rename(f.zip(&["zipped"]), downloads.join("zipped.zip")).unwrap();
    f.h.state_mut().refresh_downloads_shelf();
    f.until_working();
    assert!(f.h.state().tools.scanned_downloads.is_empty());
    assert!(!is_disabled(&f.h, "Settings"));
    f.gate.release();
    draw_until(&mut f.h, |app| !app.is_reading(&LibraryRead::FindDownloads));
    let found = &f.h.state().tools.scanned_downloads;
    let names: Vec<_> = found.iter().map(|d| d.file_name.as_str()).collect();
    assert_eq!(names, ["lzma2.7z", "rar4.rar", "rar5.rar", "zipped.zip"]);
}
