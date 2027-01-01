//! What is said about the last start of the game, from the files that FableExt leaves behind.

use std::time::{Duration, SystemTime};

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use tempfile::TempDir;

use super::*;
use crate::app::scan_tests::{make_library, open_app};
use crate::theme::ViewDensity;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

/// A library with a record of a start at `ts`. Every other file is older.
fn library(ids: &[&str], ts: u64, rest: &str) -> TempDir {
    let game = TempDir::new().unwrap();
    make_library(game.path(), ids);
    record(&game, ts, rest);
    game
}

fn write(game: &TempDir, rel: &str, text: &str) {
    let path = game.path().join("FableExtMods").join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn record(game: &TempDir, ts: u64, rest: &str) {
    let text = format!(r#"{{"schema":"fablex.last-boot/1","ts_unix":{ts},{rest}}}"#);
    write(game, RECORD_REL, &text);
}

fn says(app: &ModsApp, id: &str) -> String {
    let mods = &app.report.as_ref().unwrap().mods;
    let entry = mods.iter().find(|m| m.mod_id == id).unwrap();
    app.last_session.as_ref().unwrap().outcome(entry, &app.mod_names()).text().to_owned()
}

const CONFLICT: &str = r#""loaded_mods":["mod_a"],"disabled_mods":{"mod_b":["FX-E209"],"mod_c":["FX-E102"]},
    "disabled_reasons":{"mod_b":"Mods 'mod_a' and 'mod_b' cannot be used together. 'mod_a' loads first, so it stays on",
    "mod_c":"requires 'mod_b', which was disabled","mod_d":"You switched this mod off"}"#;

#[test]
fn every_mod_says_what_happened_to_it() {
    let game = library(&["mod_a", "mod_b", "mod_c", "mod_d", "mod_e"], now() + 60, CONFLICT);
    let app = open_app(game.path());
    assert_eq!(says(&app, "mod_a"), "It loaded.");
    assert_eq!(says(&app, "mod_b"), "mod_b does not work together with mod_a, which loads first.");
    assert_eq!(says(&app, "mod_c"), "mod_c needs mod_b, which did not load.");
    assert_eq!(says(&app, "mod_d"), "It was switched off by you.");
    assert_eq!(says(&app, "mod_e"), "It did not load. FableExt did not record why.");
    assert_eq!(
        app.last_session_summary().unwrap(),
        "mod_b and mod_c did not load the last time you played."
    );
}

/// The released FableExt 0.1.0-alpha.2 writes codes, but no reasons.
#[test]
fn codes_alone_are_explained_too() {
    let rest = r#""loaded_mods":["mod_a"],"disabled_mods":{"mod_b":["FX-E406"],"mod_c":["FX-E103"],"mod_d":["FX-E999"]}"#;
    let game = library(&["mod_a", "mod_b", "mod_c", "mod_d"], now() + 60, rest);
    let app = open_app(game.path());
    assert_eq!(says(&app, "mod_b"), "A DLL file of mod_b could not start.");
    assert!(says(&app, "mod_c").contains("supports"), "{}", says(&app, "mod_c"));
    assert_eq!(says(&app, "mod_d"), "FableExt kept mod_d off.");
}

#[test]
fn an_edit_after_the_start_ends_the_warning_but_not_the_facts() {
    let start = now() - 100;
    let game = library(&["mod_a", "mod_b", "mod_c", "mod_d"], start, CONFLICT);
    let mut app = open_app(game.path());
    assert!(app.last_session_summary().is_some());

    app.commit_single_mod_toggle("mod_a".to_owned(), false);
    assert_eq!(app.last_session_summary(), None);
    assert!(app.report.as_ref().unwrap().mods.iter().all(|m| !app.was_kept_off(m)));
    assert_eq!(says(&app, "mod_c"), "mod_c needs mod_b, which did not load.");

    // The next start is told about again.
    record(&game, now() + 60, r#""loaded_mods":["mod_b","mod_d"],"disabled_mods":{"mod_c":["FX-E304"]}"#);
    app.refresh_all();
    assert_eq!(app.last_session_summary().unwrap(), "mod_c did not load the last time you played.");
}

#[test]
fn changes_made_outside_the_app_count() {
    let start = now() - 100;
    for rel in DECIDING_FILES {
        let game = library(&["mod_a", "mod_b", "mod_c", "mod_d"], start, CONFLICT);
        write(&game, rel, "");
        let path = game.path().join("FableExtMods").join(rel);
        let changed = |app: &ModsApp| app.last_session.as_ref().unwrap().changed_since;
        assert!(changed(&open_app(game.path())), "{rel}");
        let before = SystemTime::now() - Duration::from_secs(500);
        fs::File::options().write(true).open(path).unwrap().set_modified(before).unwrap();
        assert!(!changed(&open_app(game.path())), "{rel}");
    }
    // A mod that was there is gone.
    let game = library(&["mod_a", "mod_c", "mod_d"], start, CONFLICT);
    assert_eq!(open_app(game.path()).last_session_summary(), None);
}

#[test]
fn safe_mode_is_not_blamed_on_a_mod() {
    let game = library(
        &["mod_a", "mod_b"],
        now() + 60,
        r#""safe_mode":"no_mods","boot_loop_guarded":true,"loaded_mods":[]"#,
    );
    let mut app = open_app(game.path());
    assert!(says(&app, "mod_a").contains("safe mode, without mods"));
    assert_eq!(app.last_session_summary(), None);
    assert!(app.last_session.as_ref().unwrap().remarks(false)[0].contains("several times"));

    record(&game, now() + 60, r#""safe_mode":"no_native","loaded_mods":["mod_a","mod_b"]"#);
    app.refresh_all();
    assert!(says(&app, "mod_a").contains("without its DLL files"));
}

#[test]
fn a_later_start_that_failed_is_mentioned() {
    let start = now() - 100;
    let game = library(&["mod_a"], start, r#""loaded_mods":["mod_a"]"#);
    let failed = |last: u64, unfinished: u32| {
        let text = format!(r#"{{"schema":"fablex.boot-state/1","unfinished_starts":{unfinished},"last_start_unix":{last}}}"#);
        write(&game, START_REL, &text);
        let app = open_app(game.path());
        let session = app.last_session.unwrap();
        assert!(session.remarks(true).is_empty(), "the game may still be starting");
        !session.remarks(false).is_empty()
    };
    assert!(failed(start + 50, 1));
    assert!(!failed(start + 50, 0));
    assert!(!failed(start - 5, 1), "that is the same start");
}

#[test]
fn files_that_cannot_be_understood_say_nothing() {
    let game = TempDir::new().unwrap();
    make_library(game.path(), &["mod_a"]);
    assert_eq!(open_app(game.path()).last_session, None);
    for text in ["", "{", r#"{"schema":"fablex.last-boot/2","ts_unix":1}"#, r#"{"ts_unix":1}"#] {
        write(&game, RECORD_REL, text);
        assert_eq!(open_app(game.path()).last_session, None, "{text}");
    }
}

#[test]
fn the_row_leads_to_the_reason_and_the_bar_to_the_whole_story() {
    for density in [ViewDensity::Compact, ViewDensity::Comfortable] {
        let rest = r#""loaded_mods":["mod_a"],"disabled_mods":{"mod_b":["FX-E406"]}"#;
        let game = library(&["mod_a", "mod_b"], now() + 60, rest);
        let mut app = open_app(game.path());
        app.set_auto_refresh(false);
        app.set_view_density(density);
        app.active_page = ActivePage::Mods;
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_context_setup(crate::install_windows_fonts)
            .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
        h.run();
        let chip = h.get_by_label("Did not load last time").rect().center();
        h.event(egui::Event::PointerMoved(chip));
        h.run();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: chip,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.run();
        }
        assert_eq!(h.state().selected_mod_id.as_deref(), Some("mod_b"));
        h.get_by_label("A DLL file of mod_b could not start.");

        // From the list of tools, and back to the mod.
        h.state_mut().navigate_to_page(ActivePage::FixProblem);
        h.run();
        h.get_by_label("mod_b did not load the last time you played.");
        h.get_by_label("See why").click();
        h.run();
        assert!(h.state().last_session_open);
        h.get_by_label_contains("1 mod loaded.");
        h.get_by_label("Loaded");
        h.key_press(egui::Key::Escape);
        h.run();
        assert!(!h.state().last_session_open);
        h.state_mut().selected_mod_id = Some("mod_a".to_owned());
        h.get_by_label("See why").click();
        h.run();
        h.get_by_label("mod_b").click();
        h.run();
        assert_eq!(h.state().active_page, ActivePage::Mods);
        assert_eq!(h.state().selected_mod_id.as_deref(), Some("mod_b"));
    }
}

#[test]
fn a_mod_left_out_after_a_crash_is_tried_again_once_it_is_switched_off_and_on() {
    use fablex_scene::plugin_crashes::{PluginCrash, PluginCrashes};

    let crash = PluginCrash {
        digest: "1".to_owned(),
        report: "crash_report_1.zip".to_owned(),
        site: "on_tick".to_owned(),
    };
    let rest = serde_json::json!({
        "loaded_mods": ["mod_a"],
        "disabled_mods": {"mod_b": [PLUGIN_CRASHES_CODE]},
        "disabled_reasons": {"mod_b": crash.reason()},
    });
    let rest = rest.to_string();
    let game = library(&["mod_a", "mod_b"], now() - 100, &rest[1..rest.len() - 1]);
    let mods_dir = game.path().join("FableExtMods");
    let mut crashes = PluginCrashes::default();
    crashes.set_aside.insert("mod_b".to_owned(), crash);
    crashes.save(&mods_dir).unwrap();

    let mut app = open_app(game.path());
    assert_eq!(says(&app, "mod_b"), "mod_b crashed the game, so FableExt leaves it out.");
    let left_out = || PluginCrashes::load(&mods_dir).set_aside.contains_key("mod_b");
    app.commit_single_mod_toggle("mod_b".to_owned(), false);
    assert!(left_out());
    app.commit_single_mod_toggle("mod_b".to_owned(), true);
    assert!(!left_out());
}
