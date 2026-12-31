//! What a mouse does at given places of the window: these tests press and release at positions
//! and never ask a control to act by its name.

use egui::{pos2, vec2, CursorIcon, Event, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::fs;
use tempfile::TempDir;

use super::scan_tests::{make_library, open_app};
use super::*;

const LEFT: PointerButton = PointerButton::Primary;
const RIGHT: PointerButton = PointerButton::Secondary;

pub(super) struct Window {
    pub(super) h: Harness<'static, ModsApp>,
    pub(super) _game: TempDir,
}

fn window(ids: &[&str], density: ViewDensity, size: [f32; 2]) -> Window {
    let game = TempDir::new().unwrap();
    make_library(game.path(), ids);
    window_on(game, density, size)
}

pub(super) fn window_on(game: TempDir, density: ViewDensity, size: [f32; 2]) -> Window {
    let mut app = open_app(game.path());
    app.set_auto_refresh(false);
    app.view_density = density;
    app.active_page = ActivePage::Mods;
    let mut h = Harness::builder()
        .with_size(size)
        .with_context_setup(crate::install_windows_fonts)
        .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
    h.run();
    Window { h, _game: game }
}

impl Window {
    pub(super) fn move_to(&mut self, at: Pos2) {
        self.h.event(Event::PointerMoved(at));
        self.h.run();
    }

    pub(super) fn button(&mut self, at: Pos2, button: PointerButton, pressed: bool) {
        self.h.event(Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
        self.h.run();
    }

    pub(super) fn click(&mut self, at: Pos2, button: PointerButton) {
        self.move_to(at);
        self.button(at, button, true);
        self.button(at, button, false);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.move_to(from);
        self.button(from, LEFT, true);
        for step in 1..=4_u8 {
            self.move_to(from.lerp(to, f32::from(step) / 4.0));
        }
        self.button(to, LEFT, false);
    }

    fn wheel(&mut self, at: Pos2, dy: f32) {
        self.move_to(at);
        self.h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        self.h.run();
    }

    pub(super) fn rect(&self, label: &str) -> Rect {
        self.h.get_by_label(label).rect()
    }

    /// The card of a mod, worked out from its switch at the left and the list's right edge.
    pub(super) fn card(&self, id: &str) -> Rect {
        let switch = self.rect(&format!("{id} ({id})"));
        let last = match self.app().view_density {
            ViewDensity::Compact => self.rect(&format!("More for {id}")),
            ViewDensity::Comfortable => self.rect(&format!("Remove {id}")),
        };
        // The comfortable view also has a picture left of the switch and a line below it.
        let (left, bottom) = match self.app().view_density {
            ViewDensity::Compact => (switch.left() - 36.0, switch.bottom()),
            ViewDensity::Comfortable => (switch.left() - 72.0, switch.bottom() + 24.0),
        };
        Rect::from_min_max(pos2(left, switch.top()), pos2(last.right(), bottom))
    }

    pub(super) fn app(&self) -> &ModsApp {
        self.h.state()
    }

    pub(super) fn selected(&self) -> &str {
        self.app().selected_mod_id.as_deref().unwrap_or("none")
    }

    fn order(&self) -> Vec<String> {
        let mods = self.app().ordered_mod_entries();
        mods.into_iter().map(|m| m.mod_id).collect()
    }

    fn cursor(&self) -> CursorIcon {
        self.h.output().platform_output.cursor_icon
    }
}

const DENSITIES: [ViewDensity; 2] = [ViewDensity::Compact, ViewDensity::Comfortable];

#[test]
fn a_click_anywhere_on_a_row_selects_the_mod() {
    for density in DENSITIES {
        let mut w = window(&["alpha", "bravo", "carol"], density, [1280.0, 800.0]);
        let card = w.card("bravo");
        let name = w.h.get_all_by_label("bravo").next().unwrap().rect();
        let places = [
            ("left edge", pos2(card.left() - 6.0, card.center().y)),
            ("top edge", pos2(card.center().x, card.top() - 3.0)),
            ("bottom edge", pos2(card.center().x, card.bottom() + 3.0)),
            ("empty middle", card.center()),
            ("order number", pos2(card.left() + 5.0, card.top() + 14.0)),
            ("name", name.center()),
            ("right edge", pos2(card.right() + 5.0, card.center().y)),
            ("full access badge", w.badge("bravo")),
        ];
        for (place, at) in places {
            w.h.state_mut().select_mod("alpha".to_owned(), None);
            w.h.run();
            w.click(at, LEFT);
            assert_eq!(w.selected(), "bravo", "{density:?}: {place} {at:?}");
            if place != "order number" {
                assert_eq!(w.cursor(), CursorIcon::PointingHand, "{density:?}: {place}");
            }
        }
    }
}

impl Window {
    fn badge(&self, id: &str) -> Pos2 {
        let row = self.card(id);
        self.h
            .get_all_by_label("Full access")
            .map(|n| n.rect())
            .find(|r| r.center().y > row.top() && r.center().y < row.bottom() && r.left() < row.right())
            .unwrap()
            .center()
    }
}

#[test]
fn a_row_names_a_needed_mod_that_is_not_installed() {
    for density in DENSITIES {
        let mut w = window(&["alpha", "bravo"], density, [1280.0, 800.0]);
        let manifest = w._game.path().join("FableExtMods/bravo/manifest.json");
        let needs = r#"{"schema_version": 1, "mod_id": "bravo", "name": "bravo", "version": "1.0.0", "dependencies": {"alpha": "*", "quest-library": "*"}}"#;
        std::fs::write(manifest, needs).unwrap();
        w.h.state_mut().refresh_all();
        w.h.state_mut().select_mod("alpha".to_owned(), Some(InspectorTab::Conflicts));
        w.h.run();
        w.click(w.rect("Needs quest-library").center(), LEFT);
        assert_eq!(w.selected(), "bravo", "{density:?}");
        assert!(w.h.query_by_label_contains("Not installed: quest-library").is_some());
        w.h.state_mut().inspector_tab = InspectorTab::Overview;
        w.h.run();
        assert_eq!(w.h.query_all_by_label("Needed mods").count(), 1);
        assert!(w.h.query_by_label("Needs:").is_some());
        // Nothing is wrong with a mod that is off.
        w.click(w.rect("bravo (bravo)").center(), LEFT);
        assert!(w.app().ordered_mod_entries()[1].player_off);
        assert!(w.h.query_by_label("Needs quest-library").is_none(), "{density:?}");
    }
}

#[test]
fn the_controls_in_a_row_keep_their_own_clicks() {
    for density in DENSITIES {
        let mut w = window(&["alpha", "bravo", "carol"], density, [1280.0, 800.0]);
        w.click(w.card("alpha").center(), LEFT);
        // The very top of the area around the switch still switches.
        let switch = w.rect("bravo (bravo)");
        w.click(switch.center_top() + vec2(0.0, 1.0), LEFT);
        assert!(w.app().ordered_mod_entries()[1].player_off, "{density:?}");
        assert_eq!(w.selected(), "alpha", "{density:?}");
        if density == ViewDensity::Compact {
            w.click(w.rect("More for bravo").center(), LEFT);
            assert!(w.h.query_by_label("Copy mod ID").is_some());
        } else {
            w.click(w.rect("Favorite bravo").center(), LEFT);
            assert!(w.app().mod_layout.favorites.contains("bravo"));
            w.click(w.rect("Move up bravo").center(), LEFT);
            assert_eq!(w.order(), ["bravo", "alpha", "carol"]);
        }
        assert_eq!(w.selected(), "alpha", "{density:?}");
    }
}

#[test]
fn an_installed_mod_is_selected_and_scrolled_to() {
    let ids: Vec<String> = (0..40).map(|n| format!("mod_{n:02}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut w = window(&ids, ViewDensity::Compact, [1280.0, 500.0]);
    // A change to the settings of the mod that is selected now.
    w.click(w.card("mod_00").center(), LEFT);
    w.click(w.rect("Mod settings").center(), LEFT);
    let speed = w.h.get_by_role(egui::Role::SpinButton).rect().center();
    w.drag(speed, speed + vec2(40.0, 0.0));
    assert!(w.app().config_dirty);

    let zip = w._game.path().join("two.zip");
    let entries = ["mod_38b", "mod_39b"].map(|id| {
        let text = format!(r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0"}}"#);
        (format!("{id}/manifest.json"), text.into_bytes())
    });
    fablex_install::write_zip_entries(&zip, &entries).unwrap();
    w.h.state_mut().queue_install_path(zip);
    w.h.run();
    w.click(w.rect("Install").center(), LEFT);
    assert_eq!(w.selected(), "mod_38b", "the first one in the zip");
    let row = w.card("mod_38b");
    assert!(row.top() > 100.0 && row.bottom() < 460.0, "{row:?}");
    assert!(w.app().has_unsaved_config("mod_00"));
}

#[test]
fn a_right_click_anywhere_on_a_row_opens_its_menu() {
    for density in DENSITIES {
        for on_name in [false, true] {
            let mut w = window(&["alpha", "bravo"], density, [1280.0, 800.0]);
            let at = if on_name {
                w.h.get_all_by_label("bravo").next().unwrap().rect().center()
            } else {
                w.card("bravo").center()
            };
            w.click(at, RIGHT);
            assert!(w.h.query_by_label("Copy mod ID").is_some(), "{density:?} {on_name}");
        }
    }
}

#[test]
fn a_dragged_mod_lands_where_the_line_shows() {
    for density in DENSITIES {
        let ids = ["alpha", "bravo", "carol", "delta"];
        let mut w = window(&ids, density, [1280.0, 800.0]);
        let handle = |w: &Window, id: &str| {
            let card = w.card(id);
            pos2(card.left() + 5.0, card.top() + 14.0)
        };
        let from = handle(&w, "alpha");
        // Lower half of the third row: after it.
        let to = pos2(from.x + 200.0, w.card("carol").bottom());
        w.drag(from, to);
        assert_eq!(w.order(), ["bravo", "carol", "alpha", "delta"], "{density:?}");
        // Upper half of the first row: before it.
        let from = handle(&w, "delta");
        let to = pos2(from.x + 200.0, w.card("bravo").top());
        w.drag(from, to);
        assert_eq!(w.order(), ["delta", "bravo", "carol", "alpha"], "{density:?}");
        // Its own lower neighbour's upper half is where it already is.
        let from = handle(&w, "delta");
        let to = pos2(from.x + 200.0, w.card("bravo").top());
        w.drag(from, to);
        assert_eq!(w.order(), ["delta", "bravo", "carol", "alpha"], "{density:?}");
        assert_eq!(w.app().undo_stack.len(), 2, "{density:?}");
    }
}

#[test]
fn clearing_the_history_asks_first() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    w.h.state_mut().request_mod_toggle("alpha".to_owned(), false);
    w.h.state_mut().tools.tab = ToolsTab::History;
    w.h.state_mut().navigate_to_page(ActivePage::Tools);
    w.h.run();
    let clear = w.rect("Clear history").center();
    let saved = |w: &Window| history::load_history(w.app().mods_dir().unwrap()).len();
    w.click(clear, LEFT);
    w.click(w.rect("Cancel").center(), LEFT);
    assert_eq!((w.app().history_entries.len(), saved(&w)), (1, 1));
    w.click(clear, LEFT);
    w.h.key_press(egui::Key::Escape);
    w.h.run();
    assert!(!w.app().any_modal_open());
    assert_eq!((w.app().history_entries.len(), saved(&w)), (1, 1));
    w.click(clear, LEFT);
    w.click(w.rect("Delete the history").center(), LEFT);
    assert_eq!((w.app().history_entries.len(), saved(&w)), (0, 0));
}

#[test]
fn unsaved_settings_wait_while_the_player_looks_at_another_mod() {
    use crate::config_editor::ConfigValue;
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.card("alpha").center(), LEFT);
    w.click(w.rect("Mod settings").center(), LEFT);
    // Dragging sideways over the number raises it.
    let speed = w.h.get_by_role(egui::Role::SpinButton).rect().center();
    w.drag(speed, speed + vec2(40.0, 0.0));
    let value = |w: &Window| match w.app().selected_mod_config.as_ref().unwrap().fields[0].current_value {
        ConfigValue::Int(n) => n,
        _ => panic!("not a number"),
    };
    let raised = value(&w);
    assert!(raised > 1);

    w.click(w.card("bravo").center(), LEFT);
    assert_eq!(value(&w), 1, "the other mod has its own settings");
    assert!(!w.app().config_dirty);
    // The row still says so, and a click there goes back to the change.
    w.click(w.rect("Unsaved settings").center(), LEFT);
    assert_eq!(w.selected(), "alpha");
    assert_eq!(value(&w), raised);
    assert!(w.app().config_dirty);

    w.click(w.rect("Discard changes").center(), LEFT);
    assert_eq!(value(&w), 1);
    assert!(w.h.query_by_label("Unsaved settings").is_none());
}

/// Changes the only setting of `id` and returns its new value.
fn change_setting(w: &mut Window, id: &str) -> i64 {
    w.click(w.card(id).center(), LEFT);
    w.click(w.rect("Mod settings").center(), LEFT);
    let speed = w.h.get_by_role(egui::Role::SpinButton).rect().center();
    w.drag(speed, speed + vec2(40.0, 0.0));
    setting(w)
}

fn setting(w: &Window) -> i64 {
    let doc = w.app().selected_mod_config.as_ref().unwrap();
    match doc.fields[0].current_value {
        crate::config_editor::ConfigValue::Int(n) => n,
        _ => panic!("not a number"),
    }
}

pub(super) fn put_fableext(game: &Path) {
    let bin = game.join("FableExtMods/_bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("fablex_core.dll"), b"MZ core").unwrap();
    fs::write(game.join("version.dll"), b"MZ FABLEX_PROXY_BOOT").unwrap();
    fs::write(game.join("Fable.exe"), b"MZ").unwrap();
}

/// Starts the app again on the same library, as if it had been closed or had crashed.
fn reopen(w: Window) -> Window {
    let Window { h, _game: game } = w;
    drop(h);
    // Without it, that is the most serious problem.
    put_fableext(game.path());
    window_on(game, ViewDensity::Compact, [1280.0, 800.0])
}

#[test]
fn unsaved_settings_are_still_there_after_the_app_was_closed() {
    let ids = ["alpha", "bravo", "carol"];
    let mut w = window(&ids, ViewDensity::Compact, [1280.0, 800.0]);
    let bravo = change_setting(&mut w, "bravo");
    let carol = change_setting(&mut w, "carol");
    let saved = w.app().mods_dir().unwrap().join("_config/carol.toml");
    // Closing the window asks nothing and keeps the changes.
    let viewport = w.h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.events.push(egui::ViewportEvent::Close);
    w.h.run();

    let mut w = reopen(w);
    w.h.get_by_label_contains("changed settings for bravo and 1 other mod without saving");
    assert!(!saved.exists(), "a draft is never saved by itself");
    w.click(w.rect("Show them").center(), LEFT);
    assert_eq!((w.selected(), setting(&w)), ("bravo", bravo));
    w.click(w.rect("Discard changes").center(), LEFT);
    assert_eq!(setting(&w), 1);
    w.h.get_by_label_contains("changed settings for carol without saving");
    w.click(w.rect("Show them").center(), LEFT);
    assert_eq!((w.selected(), setting(&w)), ("carol", carol));
    w.click(w.rect("Save settings").center(), LEFT);
    assert!(fs::read_to_string(&saved).unwrap().contains(&carol.to_string()));
    assert!(w.h.query_by_label_contains("without saving them").is_none());

    w.h.state_mut().write_unsaved_settings();
    let w = reopen(w);
    assert!(w.h.query_by_label_contains("without saving them").is_none());
    assert!(ids.iter().all(|id| !w.app().has_unsaved_config(id)));
}

#[test]
fn unsaved_settings_survive_a_crash_and_a_mod_that_is_away() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    let bravo = change_setting(&mut w, "bravo");
    // Written by itself a moment later: nobody closes the window.
    std::thread::sleep(Duration::from_millis(550));
    w.h.run();
    let mods_dir = w.app().mods_dir().unwrap().to_path_buf();
    let away = mods_dir.join("_bravo");
    fs::rename(mods_dir.join("bravo"), &away).unwrap();

    let mut w = reopen(w);
    assert!(w.h.query_by_label_contains("without saving them").is_none());
    change_setting(&mut w, "alpha");
    w.h.state_mut().write_unsaved_settings();
    fs::rename(&away, mods_dir.join("bravo")).unwrap();
    w.h.state_mut().refresh_all();
    w.h.run();
    assert!(w.app().has_unsaved_config("alpha"));
    w.click(w.rect("Show them").center(), LEFT);
    assert_eq!((w.selected(), setting(&w)), ("bravo", bravo));
}

#[test]
fn opening_another_library_keeps_the_unsaved_settings_of_both() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    let first = w._game.path().to_path_buf();
    change_setting(&mut w, "alpha");
    let other = TempDir::new().unwrap();
    make_library(other.path(), &["alpha"]);
    w.h.state_mut().open_game_dir(other.path().to_path_buf(), true);
    w.h.run();
    assert!(!w.app().has_unsaved_config("alpha"));
    w.h.state_mut().write_unsaved_settings();
    w.h.state_mut().open_game_dir(first, true);
    w.h.run();
    assert!(w.app().has_unsaved_config("alpha"));
}

#[test]
fn the_list_scrolls_while_a_mod_is_dragged_to_its_edge() {
    let ids: Vec<String> = (0..40).map(|n| format!("mod_{n:02}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut w = window(&ids, ViewDensity::Compact, [1280.0, 500.0]);
    let first = w.card("mod_00");
    let handle = pos2(first.left() + 5.0, first.top() + 14.0);
    let hold = |w: &mut Window, at: Pos2| {
        w.h.event(Event::PointerMoved(at));
        // The list keeps moving, so there is never a frame that asks for no other.
        w.h.run_steps(150);
    };
    w.move_to(handle);
    w.button(handle, LEFT, true);
    w.move_to(handle + vec2(30.0, 60.0));
    let middle = w.rect("mod_10 (mod_10)").top();
    w.h.run_steps(20);
    assert_eq!(w.rect("mod_10 (mod_10)").top(), middle, "it stands still in the middle");

    let bottom = pos2(handle.x + 30.0, 490.0);
    hold(&mut w, bottom);
    let last = w.card("mod_39");
    assert!(last.bottom() < 500.0, "{last:?}");
    w.button(pos2(bottom.x, last.bottom()), LEFT, false);
    assert_eq!(w.order().last().unwrap(), "mod_00");

    // And back up again, once the message no longer covers the last row.
    w.h.state_mut().toasts.clear();
    w.h.run();
    let from = w.card("mod_00");
    let from = pos2(from.left() + 5.0, from.top() + 14.0);
    w.move_to(from);
    w.button(from, LEFT, true);
    w.move_to(from - vec2(-30.0, 100.0));
    hold(&mut w, pos2(from.x + 30.0, first.top()));
    w.button(pos2(from.x + 30.0, w.card("mod_01").top()), LEFT, false);
    assert_eq!(w.order()[0], "mod_00");
}

#[test]
fn each_mod_opens_at_the_top_of_its_details() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 500.0]);
    w.click(w.card("alpha").center(), LEFT);
    let top = w.rect("Mod notes").top();
    w.wheel(pos2(1100.0, 420.0), -60.0);
    assert!(w.rect("Mod notes").top() < top - 20.0);
    w.click(w.card("bravo").center(), LEFT);
    assert_eq!(w.rect("Mod notes").top(), top);
}

#[test]
fn searching_moves_nothing_beside_the_search_field() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    let search = w.h.get_by_role_and_label(egui::Role::TextInput, "Search mods").rect();
    let view = w.rect("View");
    w.click(search.center(), LEFT);
    w.h.event(Event::Text("bra".to_owned()));
    w.h.run();
    assert_eq!(w.app().last_visible_mod_ids, ["bravo"]);
    assert_eq!(w.rect("View"), view);
    let clear = w.rect("Clear");
    assert!(search.expand(1.0).contains_rect(clear), "{clear:?} in {search:?}");
    assert!(clear.width() >= 27.9 && clear.height() >= 27.9, "{clear:?}");
    w.click(pos2(clear.right() - 2.0, clear.center().y), LEFT);
    assert!(w.app().search_query.is_empty());
    assert_eq!(w.rect("View"), view);
}

#[test]
fn an_open_window_keeps_clicks_from_the_page_behind() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    let row = w.card("bravo");
    let settings = w.rect("Settings").center();
    let at = pos2(row.left() + 5.0, row.center().y);

    // Search closes, as the player pointed elsewhere, and nothing behind it happens.
    w.h.key_press_modifiers(Modifiers::COMMAND, egui::Key::K);
    w.h.run();
    assert!(w.app().command_palette_open);
    w.click(settings, LEFT);
    assert!(!w.app().command_palette_open);
    assert!(w.app().active_page == ActivePage::Mods);

    // A question stays until it is answered.
    w.h.state_mut().pending_remove = Some(("alpha".to_owned(), "alpha".to_owned()));
    w.h.run();
    w.click(at, LEFT);
    w.click(at, RIGHT);
    w.click(settings, LEFT);
    assert!(w.app().pending_remove.is_some());
    assert_eq!(w.selected(), "alpha");
    assert!(w.app().active_page == ActivePage::Mods);
    assert!(w.h.query_by_label("Copy mod ID").is_none());
    // The question's own buttons still work after a click beside it.
    w.click(w.rect("Cancel").center(), LEFT);
    assert!(w.app().pending_remove.is_none());
    w.click(settings, LEFT);
    assert!(w.app().active_page == ActivePage::Preferences);
}

#[test]
fn names_line_up_while_several_mods_are_selected() {
    for density in DENSITIES {
        let mut w = window(&["a", "a_mod_with_a_long_id"], density, [1280.0, 800.0]);
        w.h.state_mut().bulk_select_mode = true;
        w.h.run();
        let left = |w: &Window, id: &str| w.rect(&format!("{id} ({id})")).left();
        let apart = left(&w, "a") - left(&w, "a_mod_with_a_long_id");
        assert!(apart.abs() < 1.0, "{density:?}: {apart}");
        // The boxes keep their full names for screen readers, and a size that is easy to hit.
        let tick = w.h.get_by_role_and_label(egui::Role::CheckBox, "Select a_mod_with_a_long_id");
        let tick = tick.rect();
        assert!(tick.width() >= 27.9 && tick.height() >= 27.9, "{tick:?}");
        w.click(tick.left_top() + vec2(2.0, 2.0), LEFT);
        assert_eq!(w.app().bulk_selected.len(), 1, "{density:?}");
        w.click(tick.center(), LEFT);
        assert!(w.app().bulk_selected.is_empty(), "{density:?}");
    }
}

#[test]
fn a_search_result_takes_clicks_over_its_whole_width() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    for left in [true, false] {
        w.h.state_mut().active_page = ActivePage::Mods;
        w.h.key_press_modifiers(Modifiers::COMMAND, egui::Key::K);
        w.h.run();
        let row = w.rect("Go to Loadouts");
        let field = w.h.get_by_role_and_label(egui::Role::Label, "Command search").rect();
        let x = if left { row.left() - 32.0 } else { field.left() + 400.0 };
        w.click(pos2(x, row.top() - 3.0), LEFT);
        assert!(!w.app().command_palette_open, "left: {left}");
        assert!(w.app().active_page == ActivePage::Loadouts, "left: {left}");
    }
}

/// Counts how often the game is started, and starts nothing.
#[derive(Debug)]
struct Starts(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl AppPlatform for Starts {
    fn pick_mod_archive(&mut self) -> Option<std::path::PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<std::path::PathBuf> {
        None
    }
    fn open_local_path(&mut self, _: &std::path::Path) -> Result<(), String> {
        Ok(())
    }
    fn launch_game(&mut self, _: &std::path::Path, _: LaunchMode, _: bool, _: &[String]) -> Result<(), String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}

#[test]
fn a_double_click_on_play_starts_the_game_once() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    std::fs::write(w._game.path().join("Fable.exe"), b"MZ").unwrap();
    let starts = std::sync::Arc::default();
    w.h.state_mut().platform = Box::new(Starts(std::sync::Arc::clone(&starts)));
    w.h.state_mut().refresh_all();
    w.h.run();
    let count = || starts.load(std::sync::atomic::Ordering::Relaxed);
    let play = w.rect("Play without mods").center();
    w.click(play, LEFT);
    w.click(play, LEFT);
    assert_eq!(count(), 1);
    assert!(w.h.query_by_label_contains("The game is starting.").is_some());
    // It works again later, for example after the game was closed.
    w.h.state_mut().last_start = std::time::Instant::now().checked_sub(START_PAUSE);
    w.click(play, LEFT);
    assert_eq!(count(), 2);
}

#[test]
fn a_wrong_share_code_is_not_called_a_wrong_name() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.rect("Loadouts").center(), LEFT);
    let field = w.h.get_by_role_and_label(egui::Role::TextInput, "Import share code");
    let field = field.rect().center();
    w.click(field, LEFT);
    w.h.event(Event::Text("nonsense".to_owned()));
    w.h.run();
    w.click(w.rect("Add loadout").center(), LEFT);
    let message = "This is not a share code. Share codes start with 'FMM1:'.";
    assert!(w.h.query_by_label(message).is_some());
}

#[test]
fn a_deleted_or_overwritten_loadout_comes_back_with_undo() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.rect("Loadouts").center(), LEFT);
    let save = |w: &mut Window| {
        let role = egui::Role::TextInput;
        let field = w.h.get_by_role_and_label(role, "Loadout name").rect().center();
        w.click(field, LEFT);
        w.h.event(Event::Text("Evening".to_owned()));
        w.h.run();
        w.click(w.rect("Save loadout").center(), LEFT);
    };
    save(&mut w);
    let first = w.app().loadouts.clone();
    assert_eq!(first.len(), 1);

    w.click(w.rect("Delete Evening").center(), LEFT);
    assert!(w.app().loadouts.is_empty());
    w.click(w.rect("Undo").center(), LEFT);
    assert_eq!(w.app().loadouts, first);

    w.h.state_mut().request_mod_toggle("bravo".to_owned(), false);
    w.h.run();
    save(&mut w);
    assert_ne!(w.app().loadouts, first);
    w.click(w.rect("Undo").center(), LEFT);
    assert_eq!(w.app().loadouts, first);
}

#[test]
fn an_applied_loadout_is_undone_with_its_switches_order_and_settings() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    let mods = w._game.path().join("FableExtMods");
    let config = mods.join("_config/alpha.toml");
    std::fs::create_dir_all(mods.join("_config")).unwrap();
    std::fs::write(&config, "speed = 5\n").unwrap();
    w.click(w.rect("Loadouts").center(), LEFT);
    let field = w.h.get_by_role_and_label(egui::Role::TextInput, "Loadout name");
    let field = field.rect().center();
    w.click(field, LEFT);
    w.h.event(Event::Text("Evening".to_owned()));
    w.h.run();
    w.click(w.rect("Save loadout").center(), LEFT);

    // Another setup: one mod off, the other order, other settings.
    std::fs::write(&config, "speed = 9\n").unwrap();
    let ids = ["bravo".to_owned(), "alpha".to_owned()];
    fablex_install::save_load_order(&mods, &ids, None, None).unwrap();
    w.h.state_mut().request_mod_toggle("bravo".to_owned(), false);
    w.h.run();
    let off = |w: &Window| {
        let mods = &w.app().report.as_ref().unwrap().mods;
        mods.iter().filter(|m| m.player_off).count()
    };
    let speed = || std::fs::read_to_string(&config).unwrap();
    let before = (w.order(), off(&w), speed());
    assert_eq!(before.1, 1);

    // From the message, and from the Loadouts page.
    for button in ["Undo", "Undo last loadout"] {
        w.h.state_mut().navigate_to_page(ActivePage::Loadouts);
        w.h.run();
        w.click(w.rect("Preview Evening").center(), LEFT);
        w.click(w.rect("Apply loadout").center(), LEFT);
        assert_eq!((off(&w), speed()), (0, "speed = 5\n".to_owned()));
        let steps = w.app().undo_stack.len();
        if button != "Undo" {
            w.click(w.rect("Loadouts").center(), LEFT);
        }
        w.click(w.rect(button).center(), LEFT);
        assert_eq!((w.order(), off(&w), speed()), before, "{button}");
        // Neither way leaves the other one behind.
        assert_eq!(w.app().undo_stack.len(), steps - 1, "{button}");
        assert!(w.app().last_loadout_undo.is_none(), "{button}");
    }
}

/// Writes a mod folder that is not installed yet.
fn new_mod(w: &Window, id: &str, needs: &str) -> std::path::PathBuf {
    let dir = w._game.path().join("downloads").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let needs = if needs.is_empty() { String::new() } else { format!(r#""{needs}": "*""#) };
    let manifest = format!(
        r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0", "dependencies": {{{needs}}}}}"#
    );
    std::fs::write(dir.join("manifest.json"), manifest).unwrap();
    dir
}

#[test]
fn the_install_window_folds_problems_the_library_already_has() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    let broken = new_mod(&w, "broken", "missing_old");
    std::fs::rename(broken, w._game.path().join("FableExtMods/broken")).unwrap();
    let old = "Already in your library: 1 problem";

    let fine = new_mod(&w, "fine", "");
    w.h.state_mut().queue_install_path(fine);
    w.h.run();
    assert!(w.h.query_by_label("No new problems found.").is_some());
    assert!(w.h.query_by_label_contains("missing_old").is_none());
    assert!(w.h.query_by_label_contains("The check found").is_none());
    w.click(w.rect(old).center(), LEFT);
    assert!(w.h.query_by_label_contains("missing_old").is_some());
    w.click(w.rect("Cancel").center(), LEFT);

    let needy = new_mod(&w, "needy", "missing_new");
    w.h.state_mut().queue_install_path(needy);
    w.h.run();
    assert!(w.h.query_by_label("1 problem:").is_some());
    assert!(w.h.query_by_label_contains("missing_new").is_some());
    assert!(w.h.query_by_label_contains("missing_old").is_none());
    assert!(w.h.query_by_label("The check found 1 problem. It is listed above.").is_some());
    assert!(w.h.query_by_label(old).is_some());
}

#[test]
fn program_files_are_named_before_installing_and_in_the_details() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 900.0]);
    let write = |id: &str, plugins: &str| {
        let dir = w._game.path().join("downloads").join(id);
        std::fs::create_dir_all(dir.join("tools")).unwrap();
        std::fs::write(dir.join("tools/setup.exe"), b"MZ").unwrap();
        std::fs::write(dir.join("main.dll"), b"MZ").unwrap();
        let manifest = format!(
            r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0", "tiers": {{"plugins": [{plugins}]}}}}"#
        );
        std::fs::write(dir.join("manifest.json"), manifest).unwrap();
        dir
    };
    let quiet = write("quiet", "");
    let native = write("native", r#""main.dll""#);
    let there = "Has program files that FableExt does not normally load: main.dll, tools/setup.exe";
    let runs = "Runs its own program code: main.dll";
    let warning = "This mod contains program files that FableExt does not normally load.";
    // The mod that is already there has a DLL that FableExt loads.
    let full_access = |w: &Window| w.h.query_all_by_label("Full access").count();
    assert_eq!(full_access(&w), 2, "its row and its details");

    w.h.state_mut().queue_install_path(quiet);
    w.h.run();
    assert!(w.h.query_by_label(there).is_some());
    assert!(w.h.query_by_label_contains(warning).is_some());
    assert_eq!(full_access(&w), 2, "not the new mod");
    w.click(w.rect("Install").center(), LEFT);
    assert_eq!(w.selected(), "quiet");
    assert!(w.h.query_by_label(there).is_some(), "in the details");
    assert_eq!(full_access(&w), 1);

    w.h.state_mut().queue_install_path(native);
    w.h.run();
    assert!(w.h.query_by_label(runs).is_some());
    assert!(w.h.query_by_label_contains(warning).is_none());
    assert!(w.h.query_by_label_contains("a DLL that FableExt loads").is_some());
    w.click(w.rect("Install").center(), LEFT);
    assert!(w.h.query_by_label(runs).is_some(), "in the details");
    assert!(w.h.query_by_label_contains("Also has: tools/setup.exe.").is_some());
    assert_eq!(full_access(&w), 3, "two rows and the details");
}

#[test]
fn a_menu_shows_all_its_entries_when_the_window_has_room() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.rect("View").center(), LEFT);
    let last = w.rect("Select several mods");
    // Only an entry that is really drawn there takes the click.
    w.click(last.center(), LEFT);
    assert!(w.app().bulk_select_mode);
}

#[test]
fn a_right_click_menu_stays_inside_a_small_window() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [640.0, 400.0]);
    w.click(w.card("bravo").center(), RIGHT);
    let window = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 400.0));
    assert!(window.contains_rect(w.rect("Show details")));
    // The last entries are a turn of the wheel away.
    w.wheel(w.rect("Move up").center(), -200.0);
    w.click(w.rect("Copy mod ID").center(), LEFT);
    assert_eq!(w.app().toasts.len(), 1);
}

#[test]
fn a_category_folds_wherever_its_bar_is_clicked() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.rect("View").center(), LEFT);
    w.click(w.rect("Edit categories").center(), LEFT);
    w.click(w.rect("Add default categories").center(), LEFT);
    let folded = |w: &Window| w.app().mod_layout.separators[1].collapsed;
    let color = |w: &Window| w.app().mod_layout.separators[1].color.clone();
    let title = w.rect("▼  Gameplay (0)");
    w.click(pos2(600.0, title.center().y), LEFT);
    assert!(folded(&w));
    w.click(w.rect("▶  Gameplay (0)").center(), LEFT);
    assert!(!folded(&w));
    // The color button at its right end keeps its own click.
    let button = w.h.get_all_by_label("●").map(|n| n.rect()).find(|r| {
        r.y_range().contains(title.center().y) && r.left() > 600.0
    });
    let before = color(&w);
    w.click(button.unwrap().center(), LEFT);
    assert_ne!(color(&w), before);
    assert!(!folded(&w));
}

#[test]
fn the_top_bar_and_list_toolbar_fit_every_window() {
    // 640x400 and 1024x680, at 100% and 150% text.
    for size in [[640.0, 400.0], [426.0, 266.0], [1024.0, 680.0], [683.0, 453.0]] {
        let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, size);
        std::fs::write(w._game.path().join("Fable.exe"), b"MZ").unwrap();
        w.h.state_mut().refresh_all();
        w.h.run();
        w.h.state_mut().explicit_load_order = Some(vec!["bravo".to_owned(), "alpha".to_owned()]);
        w.h.run();
        let mut names = vec!["Command palette", "Add mod", "Launch options"];
        let roomy = size[0] >= ROOM_FOR_ALL_BUTTONS;
        assert_eq!(w.h.query_by_label("Play without mods").is_some(), roomy, "{size:?}");
        if roomy {
            names.push("Play without mods");
        }
        names.push("Play with mods");
        let rects: Vec<Rect> = names.iter().map(|n| w.rect(n)).collect();
        assert!(rects[0].left() >= 36.0, "covers the logo at {size:?}: {:?}", rects[0]);
        for pair in rects.windows(2) {
            assert!(pair[0].right() <= pair[1].left(), "{size:?}: {pair:?}");
        }
        assert!(rects.last().unwrap().right() <= size[0], "{size:?}: {rects:?}");
        let order = w.rect("Load order");
        assert!(order.height() < 40.0 && order.right() <= size[0], "{size:?}: {order:?}");
    }
}

#[test]
fn a_small_window_plays_without_mods_from_launch_options() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [426.0, 400.0]);
    std::fs::write(w._game.path().join("Fable.exe"), b"MZ").unwrap();
    let starts = std::sync::Arc::default();
    w.h.state_mut().platform = Box::new(Starts(std::sync::Arc::clone(&starts)));
    w.h.state_mut().refresh_all();
    w.h.run();
    w.click(w.rect("Launch options").center(), LEFT);
    w.click(w.rect("Play without mods").center(), LEFT);
    assert_eq!(starts.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(!w.app().launch_options_open);
}

#[test]
fn tab_stays_inside_every_open_dialog() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1024.0, 680.0]);
    let dialogs: [fn(&mut ModsApp); 8] = [
        |app| app.launch_options_open = true,
        |app| app.shortcuts_overlay_open = true,
        |app| app.command_palette_open = true,
        ModsApp::open_fableext_setup,
        ModsApp::open_game_support,
        ModsApp::open_game_fit,
        ModsApp::open_old_copies,
        ModsApp::open_game_menu,
    ];
    for (n, open) in dialogs.into_iter().enumerate() {
        open(w.h.state_mut());
        w.h.run();
        for step in 0..14 {
            w.h.key_press(egui::Key::Tab);
            w.h.run();
            let Some(id) = w.h.ctx.memory(|m| m.focused()) else {
                continue;
            };
            let focused = w.h.ctx.read_response(id).unwrap();
            assert_eq!(focused.layer_id.order, egui::Order::Foreground, "dialog {n}, Tab {step}");
        }
        w.h.key_press(egui::Key::Escape);
        w.h.run();
        assert!(!w.app().any_modal_open(), "dialog {n} closes with Escape");
    }
}

#[test]
fn text_can_be_half_as_large_again() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1024.0, 680.0]);
    w.click(w.rect("Settings").center(), LEFT);
    w.click(w.rect("150%").center(), LEFT);
    assert_eq!(w.app().ui_scale(), UiScale::Huge150);
    assert_eq!(UiScale::parse(UiScale::Huge150.as_str()), Some(UiScale::Huge150));
    assert!((w.h.ctx.zoom_factor() - 1.5).abs() < 0.01);
}

#[test]
fn a_number_setting_has_step_buttons_and_a_readable_name() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.card("alpha").center(), LEFT);
    w.click(w.rect("Mod settings").center(), LEFT);
    assert_eq!(setting(&w), 1);
    assert!(w.h.query_by_label("Speed").is_some());
    w.click(w.rect("More Speed").center(), LEFT);
    w.click(w.rect("More Speed").center(), LEFT);
    assert_eq!(setting(&w), 3);
    w.click(w.rect("Less Speed").center(), LEFT);
    assert_eq!(setting(&w), 2);
    w.click(w.rect("Reset Speed").center(), LEFT);
    assert_eq!(setting(&w), 1);
    assert!(w.h.query_by_label("Reset Speed").is_none());
}

#[test]
fn what_is_new_shows_once_after_an_update_and_never_on_a_first_start() {
    let told = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let start = |seen: Option<u32>| {
        let mut w = window(&["alpha"], ViewDensity::Compact, [640.0, 400.0]);
        let told = told.clone();
        w.h.state_mut().set_whats_new(seen, move |n| told.borrow_mut().push(n));
        w.h.run();
        w
    };
    let w = start(None);
    assert!(w.h.query_by_label("What's new").is_none());
    let latest = told.borrow_mut().pop().expect("a first start counts as seen");

    let mut w = start(Some(0));
    assert_eq!(*told.borrow(), [latest]);
    w.click(w.rect("Got it").center(), LEFT);
    assert!(!w.app().any_modal_open());
    // It can be read again.
    w.click(w.rect("Settings").center(), LEFT);
    w.h.get_by_label(&format!("Fable Mod Manager v{}", crate::updater::Version::running().label()));
    w.h.get_by_label("What's new").scroll_to_me();
    w.h.run();
    w.click(w.rect("What's new").center(), LEFT);
    w.h.key_press(egui::Key::Escape);
    w.h.run();
    assert!(!w.app().any_modal_open());

    let w = start(Some(latest));
    assert!(!w.app().any_modal_open());
}

/// The names are long and there are many, as in a real library.
#[test]
fn the_crash_finder_keeps_its_answers_in_view_with_many_mods() {
    let ids: Vec<String> = (0..60).map(|i| format!("mod_{i:02}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let game = TempDir::new().unwrap();
    make_library(game.path(), &ids);
    put_fableext(game.path());
    for id in &ids {
        let file = game.path().join("FableExtMods").join(id).join("manifest.json");
        let text = fs::read_to_string(&file).unwrap();
        let named = text.replace(&format!(r#""name": "{id}""#), &format!(r#""name": "Albion {id}""#));
        fs::write(file, named).unwrap();
    }
    // A log error is more serious than a missing working folder.
    let logs = game.path().join("FableExtMods/_runtime/logs");
    fs::create_dir_all(&logs).unwrap();
    let line = r#"{"timestamp":"2027-02-20T19:04:12Z","level":"error","mod_id":"mod_42","message":"stopped"}"#;
    fs::write(logs.join("fablex.jsonl"), line).unwrap();

    let mut w = window_on(game, ViewDensity::Compact, [640.0, 400.0]);
    assert!(w.h.query_by_label("The last game log has 1 error.").is_some());
    w.h.state_mut().active_page = ActivePage::Logs;
    w.h.run();
    assert!(w.h.query_by_label("1 error").is_some());
    assert!(w.h.query_by_label("Switch off Albion mod_42").is_some());

    w.h.state_mut().active_page = ActivePage::Bisector;
    w.h.run();
    w.click(w.rect("Start").center(), LEFT);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 400.0));
    for test in 0..4 {
        for answer in ["Play to test", "It worked", "It crashed", "Stop and restore my mods"] {
            assert!(screen.contains_rect(w.rect(answer)), "{answer}, test {test}");
        }
        assert!(w.h.query_by_label("Albion mod_42").is_some(), "the likely cause is named");
        w.click(w.rect("It crashed").center(), LEFT);
    }
    w.h.state_mut().active_page = ActivePage::Mods;
    w.h.run();
    assert!(w.h.query_by_label_contains("The crash finder is waiting for your answer. ").is_some());
    w.click(w.rect("Open crash finder").center(), LEFT);
    w.click(w.rect("Stop and restore my mods").center(), LEFT);
    let mods = w.app().report.as_ref().unwrap();
    assert!(mods.mods.iter().all(|m| !m.player_off));
}

#[test]
fn the_setup_check_offers_the_fix_and_copies_the_whole_report() {
    let game = TempDir::new().unwrap();
    make_library(game.path(), &["mod_a"]);
    let mut program = vec![0_u8; 68];
    program[..2].copy_from_slice(b"MZ");
    program[60] = 64;
    program[64..66].copy_from_slice(b"PE");
    fs::write(game.path().join("Fable.exe"), program).unwrap();
    let mut w = window_on(game, ViewDensity::Compact, [640.0, 400.0]);
    w.h.state_mut().navigate_to_page(ActivePage::Doctor);
    w.h.run();
    assert!(w.h.query_by_label("Your game was found.").is_some());
    w.click(w.rect("Copy report").center(), LEFT);
    assert!(w.h.query_by_label("Report copied.").is_some());
    let text = w.app().setup_report_text().unwrap();
    assert!(text.contains("[FAIL]") && text.contains("version.dll"));
    let label = w.app().fableext_button_label();
    let button = w.h.get_all_by_label(label).last().unwrap().rect();
    w.click(button.center(), LEFT);
    assert!(w.app().any_modal_open(), "the fix opens FableExt setup");
}

impl Window {
    pub(super) fn press(&mut self, key: egui::Key) {
        self.h.key_press(key);
        self.h.run();
    }

    /// The control with the keyboard focus.
    pub(super) fn focused(&self) -> egui::Response {
        let id = self.h.ctx.memory(|m| m.focused()).expect("something has the focus");
        self.h.ctx.read_response(id).expect("the focus is on something that is drawn")
    }
}

pub(super) fn many(game: &TempDir, n: usize) -> Vec<String> {
    let ids: Vec<String> = (0..n).map(|i| format!("mod_{i:02}")).collect();
    make_library(game.path(), &ids.iter().map(String::as_str).collect::<Vec<_>>());
    for dir in ["_config", "_loadouts", "_runtime", "_cosave_vault"] {
        fs::create_dir_all(game.path().join("FableExtMods").join(dir)).unwrap();
    }
    put_fableext(game.path());
    ids
}

#[test]
fn tab_goes_from_the_top_bar_to_the_list_the_details_and_the_sidebar() {
    for density in DENSITIES {
        let game = TempDir::new().unwrap();
        many(&game, 40);
        let mut w = window_on(game, density, [1280.0, 800.0]);
        w.h.state_mut().select_mod("mod_00".to_owned(), None);
        w.h.run();
        let list = w.card("mod_00");
        let (mut areas, mut before_list) = (Vec::new(), 0);
        for _ in 0..70 {
            w.press(egui::Key::Tab);
            let focused = w.focused().rect;
            if focused.width() < 10.0 {
                continue; // The edge of the details, which the arrow keys can move.
            }
            let at = focused.center();
            let bar = w.h.ctx.content_rect().bottom() - status_bar::STATUS_BAR_HEIGHT;
            let area = if at.y > bar {
                "page"
            } else if at.y < 60.0 && at.x > 164.0 {
                "top"
            } else if at.x < 164.0 {
                "sidebar"
            } else if at.x > list.right() + 8.0 {
                "details"
            } else if list.contains(at) {
                "list"
            } else {
                before_list += usize::from(!areas.contains(&"list"));
                "page"
            };
            if areas.last() != Some(&area) {
                areas.push(area);
            }
            if area == "sidebar" {
                break;
            }
        }
        areas.retain(|a| *a != "page");
        assert_eq!(areas, ["top", "list", "details", "sidebar"], "{density:?}");
        assert!(before_list <= 7, "{before_list}");
    }
}

#[test]
fn arrows_and_space_work_in_the_list_wherever_the_focus_is_in_a_row() {
    let game = TempDir::new().unwrap();
    many(&game, 40);
    let mut w = window_on(game, ViewDensity::Compact, [640.0, 400.0]);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 400.0));
    w.h.state_mut().select_mod("mod_00".to_owned(), None);
    w.h.run();
    for n in 1..=25 {
        w.press(egui::Key::ArrowDown);
        assert_eq!(w.selected(), format!("mod_{n:02}"));
        w.h.run();
        assert!(screen.contains_rect(w.rect(&format!("mod_{n:02}"))), "mod {n} is in view");
        assert!(!w.app().compact_inspector_open, "the arrows only choose");
    }
    let off = |w: &Window, id: &str| {
        let mods = &w.app().report.as_ref().unwrap().mods;
        mods.iter().find(|m| m.mod_id == id).unwrap().player_off
    };
    w.press(egui::Key::Space);
    assert!(off(&w, "mod_25") && !w.app().compact_inspector_open);

    // From a button of the row the arrows go on too, but Space presses the button.
    w.h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    w.h.run();
    assert!(w.app().list_keys.has_focus, "still in the row");
    assert_ne!(Some(w.focused().id), w.app().list_keys.title);
    w.press(egui::Key::Space);
    assert!(off(&w, "mod_25"), "Space went to the button, not to the switch");
    w.press(egui::Key::Escape);
    w.press(egui::Key::ArrowUp);
    assert_eq!(w.selected(), "mod_24");
    w.press(egui::Key::End);
    assert_eq!(w.selected(), "mod_39");
    w.press(egui::Key::Home);
    assert_eq!(w.selected(), "mod_00");
    w.press(egui::Key::Enter);
    assert!(w.app().compact_inspector_open, "Enter opens the details");
}

#[test]
fn whatever_tab_goes_to_is_scrolled_into_view() {
    let game = TempDir::new().unwrap();
    many(&game, 12);
    let mut w = window_on(game, ViewDensity::Compact, [640.0, 400.0]);
    for page in [
        ActivePage::Home,
        ActivePage::Mods,
        ActivePage::Loadouts,
        ActivePage::FixProblem,
        ActivePage::Doctor,
        ActivePage::Preferences,
        ActivePage::Updates,
    ] {
        w.h.state_mut().navigate_to_page(page);
        w.h.run();
        for step in 0..45 {
            w.h.key_press(egui::Key::Tab);
            w.h.run_steps(6);
            let r = w.focused();
            let seen = r.interact_rect.expand(1.0).contains_rect(r.rect);
            assert!(seen, "{page:?}, Tab {step}: {:?} shows only {:?}", r.rect, r.interact_rect);
        }
    }
}

#[test]
fn control_and_a_number_open_the_pages_of_the_sidebar() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1024.0, 680.0]);
    for (key, page) in [
        (egui::Key::Num1, ActivePage::Home),
        (egui::Key::Num4, ActivePage::FixProblem),
        (egui::Key::Num2, ActivePage::Mods),
    ] {
        w.h.key_press_modifiers(Modifiers::COMMAND, key);
        w.h.run();
        assert_eq!(w.app().active_page, page);
    }
}

#[test]
fn the_details_are_as_wide_as_their_tabs() {
    let game = TempDir::new().unwrap();
    many(&game, 2);
    for id in ["mod_00", "mod_01"] {
        let assets = game.path().join("FableExtMods").join(id).join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("tree.dds"), id).unwrap();
    }
    let mut w = window_on(game, ViewDensity::Compact, [1024.0, 680.0]);
    w.h.state_mut().select_mod("mod_00".to_owned(), None);
    w.h.run();
    assert!(w.h.query_by_label("Conflicts (1)").is_some());
    let last = w.h.get_by_label("Files and logs");
    let id = last.rect();
    assert!(id.right() <= 1024.0 - 14.0, "{id:?}");
}

/// A modpack of a friend who has `ids`, with a link for each.
fn friends_pack(w: &Window, ids: &[&str], with_mods: bool) -> std::path::PathBuf {
    let friend = w._game.path().join("friend");
    make_library(&friend, ids);
    let mods = friend.join("FableExtMods");
    fs::create_dir_all(mods.join("_config")).unwrap();
    for id in ids {
        // A pack leaves out mods with program files.
        fs::remove_dir_all(mods.join(id).join("plugins")).unwrap();
        let manifest = format!(
            r#"{{"schema_version": 1, "mod_id": "{id}", "name": "The {id} mod", "version": "2.0.0"}}"#
        );
        fs::write(mods.join(id).join("manifest.json"), manifest).unwrap();
        let mut marker = fablex_install::InstallMarker::new(*id, "x.zip", "0");
        marker.source_url = SourceUrl::parse(&format!("https://www.example.com/{id}")).ok();
        fablex_install::write_install_marker(&mods.join(id), &marker).unwrap();
    }
    fablex_install::export_portable_modpack_zip(&mods, "Friends", with_mods, true).unwrap()
}

#[test]
fn a_modpack_is_shown_before_it_changes_anything_and_can_be_undone() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1024.0, 680.0]);
    let pack = friends_pack(&w, &["bravo", "carol", "delta"], true);
    w.h.state_mut().queue_install_path(pack.clone());
    w.h.run();
    assert!(w.h.query_by_label("Open this modpack?").is_some());
    assert!(w.h.query_by_label("Will be installed (2)").is_some());
    assert!(w.h.query_by_label("yours v1.0.0, the pack's v2.0.0").is_some());
    w.press(egui::Key::Escape);
    assert!(w.h.query_by_label("Open this modpack?").is_none());
    assert_eq!(w.order(), ["alpha", "bravo"]);

    w.h.state_mut().queue_install_path(pack);
    w.h.run();
    w.click(w.rect("Install 2 mods and add loadout").center(), LEFT);
    assert_eq!(w.app().active_page, ActivePage::Loadouts);
    let off = |w: &Window| -> Vec<String> {
        let mods = w.app().ordered_mod_entries();
        mods.into_iter().filter(|m| m.player_off).map(|m| m.mod_id).collect()
    };
    assert_eq!(off(&w), ["carol", "delta"], "nothing is on before the loadout is applied");
    assert!(w.h.query_by_label("The carol mod, The delta mod").is_some());

    let apply = w.rect("Apply loadout");
    assert!(apply.bottom() < 680.0, "{apply:?}");
    w.click(apply.center(), LEFT);
    assert_eq!(off(&w), ["alpha"]);
    w.click(w.rect("Undo").center(), LEFT);
    assert_eq!(off(&w), ["carol", "delta"]);
}

#[test]
fn the_whole_setup_is_backed_up_from_settings_and_restored() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1024.0, 680.0]);
    fablex_install::save_loadout(&w._game.path().join("FableExtMods"), "Evening").unwrap();
    w.h.state_mut().navigate_to_page(ActivePage::Loadouts);
    w.h.run();
    assert!(w.h.query_by_label("Export modpack").is_none());
    w.h.state_mut().navigate_to_page(ActivePage::Preferences);
    w.h.run();
    let button = w.h.get_by_label("Back up my whole setup");
    button.scroll_to_me();
    w.h.run();
    w.h.get_by_label("Back up my whole setup").click();
    for _ in 0..200 {
        w.h.step();
        if !w.app().toasts.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let said = &w.app().toasts[0];
    assert!(!said.is_error && said.message.starts_with("Private backup saved to "), "{}", said.message);
    let made = fs::read_dir(w._game.path().join("FableExtMods/_backups")).unwrap();
    let file = made.map(|e| e.unwrap().path()).next().unwrap();

    let mut new = window(&["alpha"], ViewDensity::Compact, [1024.0, 680.0]);
    new.h.state_mut().queue_install_path(file);
    new.h.run();
    assert!(new.h.query_by_label("Restore this backup?").is_some());
    assert!(new.h.query_by_label("Also brings back 1 saved loadout. Yours stay.").is_some());
    assert!(new.h.query_by_label("Will be installed (1)").is_some());
    new.click(new.rect("Install 1 mod and add loadout").center(), LEFT);
    assert_eq!(new.app().loadouts.len(), 2);
    let bravo = new.app().ordered_mod_entries().into_iter().find(|m| m.mod_id == "bravo").unwrap();
    assert!(bravo.player_off, "nothing starts by itself");
}

#[test]
fn a_link_in_a_modpack_opens_only_after_a_question() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1024.0, 680.0]);
    let pack = friends_pack(&w, &["carol"], false);
    w.h.state_mut().queue_install_path(pack);
    w.h.run();
    assert!(w.h.query_by_label("Not in the pack (1)").is_some());
    assert!(w.h.query_by_label("The carol mod").is_some());
    // The question comes up each time, and Escape goes back to the pack.
    for _ in 0..2 {
        w.click(w.rect("Open link…").center(), LEFT);
        assert!(w.h.query_by_label("Open this address in your browser?").is_some());
        assert!(w.h.query_by_label("Site: www.example.com").is_some());
        assert!(w.h.query_by_label("Open this modpack?").is_none());
        w.press(egui::Key::Escape);
        assert!(w.h.query_by_label("Open this modpack?").is_some());
    }
    w.click(w.rect("Add loadout").center(), LEFT);
    assert!(w.h.query_by_label("Open link for The carol mod…").is_some());
    assert_eq!(w.order(), ["alpha"]);
}

#[test]
fn a_damaged_modpack_says_so_and_the_next_file_opens() {
    let mut w = window(&["alpha"], ViewDensity::Compact, [1024.0, 680.0]);
    let bad = w._game.path().join("bad.fmmpack.zip");
    fs::write(&bad, b"PK half a file").unwrap();
    let good = friends_pack(&w, &["carol"], false);
    w.h.state_mut().queue_install_path(bad);
    w.h.state_mut().queue_install_path(good);
    w.h.run();
    let said = "damaged or was not downloaded completely";
    assert!(w.app().toasts.iter().any(|t| t.is_error && t.message.contains(said)));
    assert!(w.h.query_by_label("Open this modpack?").is_some());
}

#[test]
fn the_mod_list_is_copied_as_text_from_one_button() {
    let mut w = window(&["alpha", "bravo"], ViewDensity::Compact, [1280.0, 800.0]);
    w.click(w.rect("bravo (bravo)").center(), LEFT);
    w.h.state_mut().navigate_to_page(ActivePage::Loadouts);
    w.h.run();
    w.click(w.rect("Copy mod list").center(), LEFT);
    let copied = w.h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    let expected = "  1. [+] alpha (alpha) v1.0.0\n  2. [-] bravo (bravo) v1.0.0\n";
    assert_eq!(crate::mod_insights::mod_list_text(&w.app().ordered_mod_entries()), expected);
    assert!(copied.is_none_or(|text| text == expected));
    assert!(w.app().toasts.iter().any(|t| t.message == "Mod list copied."));
}

#[test]
fn choosing_several_mods_is_one_stop_with_arrows_and_space() {
    for density in DENSITIES {
        let game = TempDir::new().unwrap();
        many(&game, 20);
        let mut w = window_on(game, density, [1024.0, 680.0]);
        w.h.state_mut().select_mod("mod_00".to_owned(), None);
        w.h.state_mut().bulk_select_mode = true;
        w.h.run();
        let list = w.card("mod_00");
        let mut in_list = 0;
        for _ in 0..50 {
            w.press(egui::Key::Tab);
            let at = w.focused().rect.center();
            in_list += usize::from(at.y > list.top() - 4.0 && at.x > list.left() && at.x < list.right());
            if at.x < 160.0 && at.y > 100.0 {
                break;
            }
        }
        assert_eq!(in_list, 1, "{density:?}");

        w.press(egui::Key::Escape);
        w.press(egui::Key::Home);
        w.press(egui::Key::Space);
        w.press(egui::Key::ArrowDown);
        w.press(egui::Key::ArrowDown);
        w.press(egui::Key::Space);
        let chosen: Vec<_> = w.app().bulk_selected.iter().cloned().collect();
        assert_eq!(chosen, ["mod_00", "mod_02"], "{density:?}");
        assert!(w.app().ordered_mod_entries().iter().all(|m| !m.player_off));
        // The mouse ticks as before.
        w.click(w.rect("Select mod_02").center(), LEFT);
        w.click(w.rect("Select mod_01").center(), LEFT);
        let chosen: Vec<_> = w.app().bulk_selected.iter().cloned().collect();
        assert_eq!(chosen, ["mod_00", "mod_01"], "{density:?}");
    }
}

#[test]
fn the_list_stays_in_view_while_choosing_several_mods_in_the_smallest_window() {
    let game = TempDir::new().unwrap();
    many(&game, 20);
    // The smallest window at 150% text.
    let mut w = window_on(game, ViewDensity::Compact, [427.0, 267.0]);
    w.h.state_mut().bulk_select_mode = true;
    w.h.run();
    for key in [egui::Key::Home, egui::Key::ArrowDown, egui::Key::ArrowDown] {
        w.press(key);
        w.h.run_steps(6);
        let row = w.focused();
        assert_eq!(row.rect.intersect(row.interact_rect), row.rect, "{key:?}: {:?}", row.rect);
    }
    w.press(egui::Key::Space);
    w.click(w.rect("Selected: 1").center(), LEFT);
    w.h.run_steps(6);
    w.h.get_by_label("Switch off selected").click();
    w.h.run_steps(6);
    let off: Vec<_> = w.app().ordered_mod_entries().into_iter().filter(|m| m.player_off).collect();
    assert_eq!(off.iter().map(|m| m.mod_id.as_str()).collect::<Vec<_>>(), ["mod_02"]);
    w.click(w.rect("Selected: 1").center(), LEFT);
    w.h.run_steps(6);
    w.h.get_by_role_and_label(egui::accesskit::Role::Button, "Done").click();
    w.h.run_steps(6);
    assert!(!w.app().bulk_select_mode && w.app().bulk_selected.is_empty());
}

#[test]
fn a_message_leaves_the_switched_mod_in_view() {
    let game = TempDir::new().unwrap();
    many(&game, 12);
    let mut w = window_on(game, ViewDensity::Compact, [427.0, 300.0]);
    for _ in 0..4 {
        w.press(egui::Key::ArrowDown);
    }
    w.press(egui::Key::Space);
    w.h.run_steps(6);
    assert!(!w.app().toasts.is_empty());
    let row = w.focused();
    assert_eq!(row.rect.intersect(row.interact_rect), row.rect);
}

#[test]
fn a_message_does_not_take_the_focus_from_a_control() {
    let mut w = window(&["alpha", "bravo", "carol"], ViewDensity::Compact, [1024.0, 680.0]);
    w.press(egui::Key::Home);
    w.press(egui::Key::ArrowDown);
    for _ in 0..2 {
        w.press(egui::Key::Space);
        assert!(!w.app().toasts.is_empty());
        assert_eq!(Some(w.focused().id), w.app().list_keys.title, "after switching");
    }
    w.h.state_mut().toasts.clear();
    w.h.run();
    assert_eq!(Some(w.focused().id), w.app().list_keys.title, "after the message left");

    // The same for a control on another page.
    w.h.state_mut().navigate_to_page(ActivePage::Preferences);
    w.h.run();
    w.h.get_by_label("Light").focus();
    w.h.run();
    let before = w.focused().id;
    w.h.state_mut().push_toast(false, "Something happened.".to_owned(), None);
    w.h.run();
    assert_eq!(w.focused().id, before);
}

/// Two mods that set the same value and use the same key, and a third that is not on.
#[test]
fn a_shared_value_can_be_taken_from_the_other_mod_in_the_smallest_window() {
    let game = TempDir::new().unwrap();
    make_library(game.path(), &["mod_a", "mod_b", "mod_c"]);
    let mods_dir = game.path().join("FableExtMods");
    for id in ["mod_a", "mod_b", "mod_c"] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(dir.join("patches")).unwrap();
        let manifest = serde_json::json!({
            "schema_version": 1, "mod_id": id, "name": id, "version": "1.0.0",
            "keybinds": [{ "id": "go", "label": "Go", "default_key": "F6" }],
            "tiers": { "patches": ["patches/p.patch.json"] },
        });
        fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        let patch = serde_json::json!({
            "schema_version": 1, "target": "Media/Data/Shop.bxml",
            "operations": [{
                "op": "set", "path": "Shop/Item[@id='potion']/@price", "value": 2, "value_type": "i32",
            }],
        });
        fs::write(dir.join("patches/p.patch.json"), patch.to_string()).unwrap();
    }
    fablex_install::set_mod_enabled(&mods_dir, "mod_c", false).unwrap();
    let mut w = window_on(game, ViewDensity::Compact, [640.0, 400.0]);
    let shared = w.app().shared_changes();
    assert_eq!(shared.keys[0].owners, ["mod_a", "mod_b"], "mod_c is off");

    w.h.state_mut().active_page = ActivePage::DataConflicts;
    w.h.run();
    w.h.get_by_label("Values and keys (2)").click();
    w.h.run();
    w.h.get_by_label("In use: mod_b");
    w.h.get_by_label("Use the value from mod_a").scroll_to_me();
    w.h.run();
    let button = w.h.get_by_label("Use the value from mod_a").rect();
    assert!(button.right() <= 640.0 && button.bottom() <= 400.0, "{button:?}");
    w.h.get_by_label("Use the value from mod_a").click();
    w.h.run();
    w.h.get_by_label("In use: mod_a");
    w.h.get_by_label("Use the value from mod_b");

    // The details of the mod that lost say the same.
    w.h.state_mut().active_page = ActivePage::Mods;
    w.h.state_mut().select_mod("mod_b".to_owned(), Some(InspectorTab::Conflicts));
    w.h.state_mut().compact_inspector_open = true;
    w.h.run();
    w.h.get_by_label("In use: mod_a");
    w.h.get_by_label("Settings of mod_b");
}
