//! The in-game menu dialog, used with the mouse and the keyboard.

use std::fs;

use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::kittest::Queryable;
use tempfile::TempDir;

use super::pointer_tests::{many, window_on, Window};
use super::*;
use crate::controllers::{pretend, Connected, Held, Kind};

fn open(size: [f32; 2]) -> Window {
    let game = TempDir::new().unwrap();
    many(&game, 2);
    let mut w = window_on(game, ViewDensity::Compact, size);
    w.h.state_mut().navigate_to_page(ActivePage::Preferences);
    w.h.run();
    w.h.get_by_label("In-game menu").scroll_to_me();
    w.h.run();
    click(&mut w, "In-game menu");
    assert!(w.app().game_menu.is_open());
    w
}

fn click(w: &mut Window, label: &str) {
    let at = w.rect(label).center();
    assert!(w.h.ctx.content_rect().contains(at), "{label} at {at:?}");
    w.click(at, PointerButton::Primary);
}

fn press(w: &mut Window, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        w.h.event(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers });
        w.h.run();
    }
}

fn file(w: &Window) -> String {
    fs::read_to_string(w._game.path().join("FableExtMods/_config/fablex.toml")).unwrap_or_default()
}

#[test]
fn a_player_changes_the_key_the_buttons_and_the_size() {
    let mut w = open([1024.0, 680.0]);
    let before = file(&w);
    click(&mut w, "Menu key: F10");
    w.h.get_by_label("Menu key: Press a key…");
    // The shortcut for search must not open it now.
    press(&mut w, Key::K, Modifiers::CTRL | Modifiers::COMMAND);
    assert!(!w.app().command_palette_open);
    w.h.get_by_label("Menu key: Ctrl+K");
    click(&mut w, "Controller");
    click(&mut w, "View");
    click(&mut w, "Menu");
    w.h.get_by_label("LB + RB + Menu");
    assert_eq!(file(&w), before, "nothing is written before Save");
    click(&mut w, "Save");
    assert!(!w.app().game_menu.is_open());
    let text = file(&w);
    assert!(text.contains("hotkey = \"Ctrl+K\"") && text.contains("\"LB+RB+Start\""), "{text}");
}

#[test]
fn a_key_can_be_refused_given_up_and_used_only_once() {
    let mut w = open([1024.0, 680.0]);
    click(&mut w, "Menu key: F10");
    press(&mut w, Key::Tab, Modifiers::NONE);
    assert!(w.h.query_by_label_contains("That key can't be used").is_some());
    press(&mut w, Key::Escape, Modifiers::NONE);
    w.h.get_by_label("Menu key: F10");
    click(&mut w, "Menu key: F10");
    press(&mut w, Key::F9, Modifiers::NONE);
    w.h.get_by_label("The menu and the object explorer need different keys.");
    click(&mut w, "Save");
    assert!(w.app().game_menu.is_open(), "Save is off");
    press(&mut w, Key::Escape, Modifiers::NONE);
    assert!(!w.app().game_menu.is_open());
    assert!(!file(&w).contains("hotkey"));
}

#[test]
fn the_buttons_stay_in_a_small_window() {
    for size in [[640.0, 400.0], [427.0, 267.0]] {
        let w = open(size);
        for label in ["Save", "Cancel", "Use defaults"] {
            let rect = w.rect(label);
            assert!(w.h.ctx.content_rect().contains_rect(rect), "{label} at {size:?}: {rect:?}");
        }
    }
}

#[test]
fn a_broken_file_is_named_and_left_alone() {
    let mut w = open([1024.0, 680.0]);
    let path = w._game.path().join("FableExtMods/_config/fablex.toml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "[ui\n").unwrap();
    click(&mut w, "Remove key");
    click(&mut w, "Save");
    assert!(w.h.query_by_label_contains("a mistake in line 1").is_some());
    press(&mut w, Key::Escape, Modifiers::NONE);
    click(&mut w, "In-game menu");
    assert!(!w.app().game_menu.is_open());
    assert_eq!(file(&w), "[ui\n");
}

fn connect(w: &mut Window, kind: Kind, held: Held) {
    pretend(&w.h.ctx, Some(Connected { kind, held, hidden: false }));
    w.h.run();
}

#[test]
fn the_connected_controller_is_named_and_nothing_moves() {
    for size in [[1024.0, 680.0], [640.0, 400.0], [427.0, 267.0]] {
        let mut w = open(size);
        click(&mut w, "Controller");
        w.h.get_by_label("No controller found");
        let places = |w: &Window| [w.rect("Save"), w.rect("Left stick"), w.rect("D-pad up")];
        let before = places(&w);
        for (kind, name, detail) in [
            (Kind::Xbox, "Xbox controller", "Press a button"),
            (Kind::Ps5, "PS5 controller", "turn on Steam Input"),
            (Kind::SteamController, "Steam Controller", "can't light up here"),
        ] {
            connect(&mut w, kind, Held::default());
            w.h.get_by_label(name);
            assert!(w.h.query_by_label_contains(detail).is_some(), "{name}");
            assert_eq!(places(&w), before, "{name} at {size:?}");
        }
        let held = Held::default();
        pretend(&w.h.ctx, Some(Connected { kind: Kind::Ps5, held, hidden: true }));
        w.h.run();
        assert!(w.h.query_by_label_contains("Another app keeps it hidden").is_some());
        assert_eq!(places(&w), before, "hidden at {size:?}");
        pretend(&w.h.ctx, None);
        w.h.run();
        w.h.get_by_label("No controller found");
    }
}

#[test]
fn pressing_on_the_controller_shows_but_chooses_nothing() {
    let mut w = open([1024.0, 680.0]);
    click(&mut w, "Controller");
    // LB, RB and Back, which open the menu, and A.
    let held = Held { buttons: 0b100_0000_0111, ..Held::default() };
    connect(&mut w, Kind::Xbox, held);
    w.h.get_by_label("That's it. This opens the menu.");
    w.h.get_by_label("LB + RB + View");
    connect(&mut w, Kind::Xbox, Held { buttons: 0b11, ..held });
    w.h.get_by_label("Click the buttons that open the menu together.");
}

#[test]
fn a_playstation_controller_has_its_own_names() {
    let mut w = open([1024.0, 680.0]);
    click(&mut w, "Controller");
    connect(&mut w, Kind::Ps5, Held::default());
    w.h.get_by_label("L1 + R1 + Create");
    click(&mut w, "Create");
    click(&mut w, "Triangle");
    w.h.get_by_label("L1 + R1 + Triangle");
    click(&mut w, "Save");
    // FableExt gets the names it always had.
    assert!(file(&w).contains("\"LB+RB+Y\""), "{}", file(&w));
}
