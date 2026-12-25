//! Notices come and go by themselves. Nothing else in the window may move when they do.

use egui::{pos2, PointerButton, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use tempfile::TempDir;

use super::open_folder::FolderOpening;
use super::pointer_tests::{many, window_on, Window};
use super::*;

/// The window sizes in points: 640x400, 1024x680 and 1280x800 at 100% and 150% text.
const SIZES: [[f32; 2]; 6] = [
    [640.0, 400.0],
    [1024.0, 680.0],
    [1280.0, 800.0],
    [427.0, 267.0],
    [683.0, 453.0],
    [853.0, 533.0],
];

fn ready(size: [f32; 2], density: ViewDensity) -> Window {
    let game = TempDir::new().unwrap();
    many(&game, 12);
    // Nothing is wrong in this library, so no notice shows before the test asks for one.
    crate::bootstrap::bootstrap_layout(game.path()).unwrap();
    history::record_event(
        &game.path().join("FableExtMods"),
        HistoryKind::Launch,
        LAUNCHED_WITH_MODS.to_owned(),
    );
    let mut w = window_on(game, density, size);
    w.h.state_mut().select_mod("mod_00".to_owned(), None);
    w.h.run();
    let seen = w.app().attention_items(false, &[]);
    assert!(seen.is_empty(), "{seen:?}");
    w
}

struct NoUpdates;

impl UpdateBackend for NoUpdates {
    fn repo_slug(&self) -> &str {
        "example/app"
    }
    fn check_latest(&self, _: Version) -> Result<UpdateCheckOutcome, String> {
        Err("not in a test".to_owned())
    }
    fn download_release(&self, _: &RemoteRelease, _: &Path) -> Result<(PathBuf, String), String> {
        Err("not in a test".to_owned())
    }
    fn relaunch_exe(&self, _: &Path) -> Result<(), String> {
        Err("not in a test".to_owned())
    }
}

/// Shows a notice.
type Notice = (&'static str, fn(&mut ModsApp, &egui::Context));

const NOTICES: [Notice; 16] = [
    ("crash finder", |app, _| start_finder(app)),
    ("crash finder, game running", |app, _| {
        start_finder(app);
        app.report.as_mut().unwrap().game_running = true;
    }),
    ("game running", |app, _| app.report.as_mut().unwrap().game_running = true),
    ("message", |app, _| app.push_toast(false, "Mod list copied.".to_owned(), None)),
    ("message with undo", |app, _| {
        let undo = UndoEntry::LoadOrder { previous_order: None, label: "a test".to_owned() };
        app.push_toast(false, "Load order changed.".to_owned(), Some(undo));
    }),
    ("long error", |app, _| app.push_toast(true, "It did not work.\n".repeat(40), None)),
    ("restored saves", |app, _| {
        let lines = (0..6).map(|i| (i == 3, format!("What happened to restore {i}.")));
        app.tools.save_backups.set_recovered_for_test(lines.collect());
    }),
    ("opening a folder", |app, ctx| {
        app.folder_opening = FolderOpening::never_ends(ctx, PathBuf::from("C:/Games/Fable"));
    }),
    ("update question", |app, _| {
        app.update_backend = Some(Arc::new(NoUpdates));
        app.auto_check_updates = None;
    }),
    ("update found", |app, _| {
        app.updater.available_release = Some(RemoteRelease {
            tag_name: "v9.0.0".to_owned(),
            version: Version::parse("9.0.0").unwrap(),
            test_build: false,
            title: "v9.0.0".to_owned(),
            body: String::new(),
            html_url: String::new(),
            asset_name: String::new(),
            asset_download_url: String::new(),
            asset_size_bytes: 0,
            sha256_download_url: None,
            published_at: None,
        });
    }),
    ("downloaded", |app, _| app.show_download_for_test("ready")),
    ("download running", |app, _| app.show_download_for_test("running")),
    ("download asks", |app, _| app.show_download_for_test("asks")),
    ("game updated", |app, _| {
        app.game_update_status = GameUpdateStatus::GameUpdated {
            exe_name: "Fable.exe".to_owned(),
            previous_sha256: "a".to_owned(),
            current_sha256: "b".to_owned(),
        };
    }),
    ("mods off", |app, _| app.game_files.bypassed = true),
    ("unfinished install", |app, _| {
        let kept = app.mods_dir.as_ref().unwrap().join("_kept_mods/2026-01-01T00-00-00Z-1-0");
        std::fs::create_dir_all(kept.join("lost_mod")).unwrap();
        std::fs::write(
            kept.join(".fablex-installing.json"),
            r#"{"schema_version":1,"mods":["lost_mod"]}"#,
        )
        .unwrap();
        app.kept_copies.rescan();
    }),
];

fn start_finder(app: &mut ModsApp) {
    let dir = app.mods_dir.clone().unwrap();
    app.bisect_session = Some(crate::bisector::start_session(&dir).unwrap());
}

fn clear(app: &mut ModsApp) {
    app.bisect_session = None;
    app.clear_downloads_for_test();
    app.report.as_mut().unwrap().game_running = false;
    app.toasts.clear();
    app.undo_stack.clear();
    app.tools.save_backups.set_recovered_for_test(Vec::new());
    app.drop_folder_opening();
    app.update_backend = None;
    app.updater.available_release = None;
    app.game_update_status = GameUpdateStatus::NoExecutable;
    app.game_files.bypassed = false;
    let _ = std::fs::remove_dir_all(app.mods_dir.as_ref().unwrap().join("_kept_mods"));
    app.kept_copies.rescan();
}

/// Where everything is that has a name, except what is in the status bar.
fn places(w: &Window) -> Vec<(String, Rect)> {
    let bar = w.h.ctx.content_rect().bottom() - status_bar::STATUS_BAR_HEIGHT;
    w.h.query_all_by(|n| n.label().is_some() || n.value().is_some())
        .filter(|n| n.accesskit_node().raw_bounds().is_some())
        .map(|n| (n.accesskit_node().label().or(n.accesskit_node().value()).unwrap_or_default(), n.rect()))
        .filter(|(_, r)| r.center().y < bar)
        .collect()
}

/// Every place that is not in both lists.
fn moved(before: &[(String, Rect)], after: &[(String, Rect)]) -> Vec<String> {
    let only = |a: &[(String, Rect)], b: &[(String, Rect)], when: &str| -> Vec<String> {
        a.iter().filter(|x| !b.contains(x)).map(|(l, r)| format!("{when} {l}: {r:?}")).collect()
    };
    [only(before, after, "before"), only(after, before, "after")].concat()
}

#[test]
fn nothing_moves_when_a_notice_comes_or_goes_in_a_small_window() {
    nothing_moves(&[SIZES[0], SIZES[3]]);
}

#[test]
fn nothing_moves_when_a_notice_comes_or_goes_in_a_normal_window() {
    nothing_moves(&[SIZES[1], SIZES[4]]);
}

#[test]
fn nothing_moves_when_a_notice_comes_or_goes_in_a_wide_window() {
    nothing_moves(&[SIZES[2], SIZES[5]]);
}

fn nothing_moves(sizes: &[[f32; 2]]) {
    for &size in sizes {
        for density in [ViewDensity::Compact, ViewDensity::Comfortable] {
            let mut w = ready(size, density);
            for page in [ActivePage::Mods, ActivePage::Home, ActivePage::Loadouts, ActivePage::Preferences] {
                if page != ActivePage::Mods && density == ViewDensity::Comfortable {
                    continue; // Only the mod list looks different.
                }
                w.h.state_mut().navigate_to_page(page);
                w.h.run_steps(4);
                let before = places(&w);
                assert!(before.len() > 8, "{page:?} at {size:?}: {before:?}");
                for (name, show) in NOTICES {
                    let ctx = w.h.ctx.clone();
                    show(w.h.state_mut(), &ctx);
                    // Not even for one frame.
                    for step in 0..4 {
                        w.h.step();
                        let diff = moved(&before, &places(&w));
                        assert!(diff.is_empty(), "{name}, {page:?} at {size:?}, frame {step}: {diff:#?}");
                    }
                    let text = w.h.query_all_by(|n| n.live() == egui::accesskit::Live::Polite).count();
                    assert!(text > 0, "{name}, {page:?} at {size:?} is said");
                    clear(w.h.state_mut());
                    for _ in 0..4 {
                        w.h.step();
                        let diff = moved(&before, &places(&w));
                        assert!(diff.is_empty(), "after {name}, {page:?} at {size:?}: {diff:#?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_click_on_a_row_hits_it_when_a_notice_appears_at_that_moment() {
    for size in SIZES {
        for (name, show) in NOTICES {
            let mut w = ready(size, ViewDensity::Compact);
            let at = w.h.get_all_by_label("mod_00").next().unwrap().rect().center();
            assert!(at.y < size[1] - status_bar::STATUS_BAR_HEIGHT, "{at:?} at {size:?}");
            w.move_to(at);
            // Once between aiming and pressing, and once between pressing and letting go.
            for before_press in [true, false] {
                w.h.state_mut().selected_mod_id = Some("mod_01".to_owned());
                let ctx = w.h.ctx.clone();
                for pressed in [true, false] {
                    if pressed == before_press {
                        show(w.h.state_mut(), &ctx);
                    }
                    w.h.event(egui::Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                    w.h.step();
                }
                assert_eq!(w.selected(), "mod_00", "{name} at {size:?}");
                clear(w.h.state_mut());
                w.h.state_mut().compact_inspector_open = false;
                w.h.run_steps(3);
            }
        }
    }
}

#[test]
fn the_crash_finder_notice_says_what_it_waits_for_and_opens_it() {
    for size in SIZES {
        let mut w = ready(size, ViewDensity::Compact);
        start_finder(w.h.state_mut());
        w.h.run();
        // The first test runs with every mod on, the next one with half of them.
        w.h.get_by_label("The crash finder is waiting for your answer. All your mods are on for now.");
        w.h.state_mut().navigate_to_page(ActivePage::Bisector);
        w.h.run();
        w.click(w.rect("It crashed").center(), PointerButton::Primary);
        w.h.state_mut().toasts.clear();
        w.h.state_mut().navigate_to_page(ActivePage::Mods);
        w.h.run();
        w.h.get_by_label("The crash finder is waiting for your answer. 6 mods are off for now.");
        let button = w.rect("Open crash finder");
        let window = w.h.ctx.content_rect();
        assert!(window.contains_rect(button), "{button:?} at {size:?}");
        // The mark in the sidebar stays while the bar says something else.
        w.h.state_mut().push_toast(true, "Something else.".to_owned(), None);
        w.h.run();
        assert!(w.h.query_by_label("Open crash finder").is_none());
        let marked = w.h.query_all_by(|n| n.description().as_deref() == Some("The crash finder is running"));
        assert_eq!(marked.count(), 1, "{size:?}");
        w.click(w.rect("Dismiss").center(), PointerButton::Primary);

        // The keyboard gets there from the top bar.
        let mut reached = false;
        for _ in 0..12 {
            w.press(egui::Key::Tab);
            reached = w.focused().rect.intersects(w.rect("Open crash finder"));
            if reached {
                break;
            }
        }
        assert!(reached, "Tab at {size:?}");
        w.press(egui::Key::Enter);
        assert_eq!(w.app().active_page, ActivePage::Bisector);
    }
}

#[test]
fn fix_a_problem_keeps_its_tools_in_place() {
    for size in SIZES {
        let mut w = ready(size, ViewDensity::Compact);
        w.h.state_mut().navigate_to_page(ActivePage::FixProblem);
        w.h.run();
        let calm = places(&w);
        w.h.state_mut().game_files.bypassed = true;
        w.h.run();
        assert!(moved(&calm, &places(&w)).is_empty(), "{size:?}");
        // The bar has what is new. Opened again, the page lists it.
        assert!(w.h.query_by_label("Turn mods back on").is_some());
        w.h.state_mut().navigate_to_page(ActivePage::FixProblem);
        w.h.run();
        let listed = places(&w);
        assert!(!moved(&calm, &listed).is_empty());
        w.h.state_mut().game_files.bypassed = false;
        w.h.run();
        let rows = |all: Vec<(String, Rect)>| -> Vec<Rect> { all.into_iter().map(|(_, r)| r).collect() };
        assert!(w.h.query_by_label_contains("Solved: ").is_some());
        assert_eq!(rows(listed), rows(places(&w)), "{size:?}");
    }
}

#[test]
fn a_message_too_long_for_the_bar_can_be_read() {
    let mut w = ready([427.0, 267.0], ViewDensity::Compact);
    let long = format!("Removed it. The old copy is at C:/{}end", "somewhere/".repeat(40));
    w.h.state_mut().push_toast(true, long.clone(), None);
    w.h.run();
    w.click(w.rect("Read all").center(), PointerButton::Primary);
    let window = w.h.ctx.content_rect();
    let text = w.h.get_all_by_label(&long).last().unwrap().rect();
    assert!(text.height() > 40.0 && window.contains(pos2(text.center().x, text.top())), "{text:?}");
    w.press(egui::Key::Escape);
    assert!(w.app().full_message.is_none() && !w.app().toasts.is_empty());
}
