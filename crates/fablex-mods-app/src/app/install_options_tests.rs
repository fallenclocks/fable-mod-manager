//! Picking options with a mouse and with the keyboard, in every window size.

use std::fs;

use egui::{PointerButton, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use tempfile::TempDir;

use super::super::pointer_tests::{window_on, Window};
use super::*;

/// 1280x800, 640x400, and 640x400 with text at 150%.
const SIZES: [[f32; 2]; 3] = [[1280.0, 800.0], [640.0, 400.0], [427.0, 267.0]];

const SPEC: &str = r#"
[info]
name = "Guild HUD"
[[required_files]]
source = "manifest.json"

[[steps]]
name = "Look"
[[steps.groups]]
name = "Theme"
[[steps.groups.options]]
name = "Light"
description = "Dark letters on parchment."
files = [{ source = "light.lua", destination = "hud/theme.lua" }]
[[steps.groups.options]]
name = "Dark"
type = "Recommended"
image = "dark.png"
description = "Bright letters on slate, for playing at night."
files = [{ source = "dark.lua", destination = "hud/theme.lua" }]
flags = { theme = "dark" }
[[steps.groups]]
name = "Extras"
type = "SelectAtLeastOne"
[[steps.groups.options]]
name = "Map"
files = [{ source = "map.lua" }]
[[steps.groups.options]]
name = "Compass"
files = [{ source = "compass.lua" }]

[[steps]]
name = "Night sky"
visible_when = { theme = "dark" }
[[steps.groups]]
name = "Stars"
type = "SelectAny"
[[steps.groups.options]]
name = "Shooting stars"
files = [{ source = "stars.lua" }]
[[steps.groups.options]]
name = "Broken"
files = [{ source = "gone.lua" }]
"#;

/// The mod as `fablex pack` makes it, with one file left out of the zip.
fn pack(dir: &Path, version: &str) -> PathBuf {
    let source = dir.join("source");
    fs::create_dir_all(&source).unwrap();
    let manifest =
        format!(r#"{{"schema_version":1,"mod_id":"hud","name":"Guild HUD","version":"{version}"}}"#);
    fs::write(source.join("manifest.json"), &manifest).unwrap();
    image::RgbImage::from_pixel(640, 360, image::Rgb([40, 60, 90])).save(source.join("dark.png")).unwrap();
    for name in ["light", "dark", "map", "compass", "stars", "gone"] {
        fs::write(source.join(format!("{name}.lua")), name).unwrap();
    }
    let parsed = fablex_scene::ModManifest::from_json_str(&manifest, None, None).unwrap();
    let made = fablex_cli::commands::fomod::compile_fomod_toml(SPEC, &source, &parsed).unwrap();
    let mut entries = vec![
        ("fomod/info.xml".to_owned(), made.info_xml.into_bytes()),
        ("fomod/ModuleConfig.xml".to_owned(), made.module_config_xml.into_bytes()),
    ];
    for entry in fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name != "gone.lua" {
            entries.push((format!("hud/{name}"), fs::read(&path).unwrap()));
        }
    }
    let zip = dir.join(format!("hud-{version}.zip"));
    fablex_install::write_zip_entries(&zip, &entries).unwrap();
    zip
}

struct Test {
    w: Window,
    tmp: TempDir,
}

impl Test {
    fn new(size: [f32; 2]) -> Self {
        let game = TempDir::new().unwrap();
        super::super::scan_tests::make_library(game.path(), &["other"]);
        Self { w: window_on(game, ViewDensity::Compact, size), tmp: TempDir::new().unwrap() }
    }

    fn open(&mut self, version: &str) {
        let zip = pack(self.tmp.path(), version);
        self.w.h.state_mut().queue_install_path(zip);
        self.w.h.run();
    }

    /// Clicks in the middle of something that can be seen, after scrolling to it.
    fn click(&mut self, label: &str) {
        self.w.h.get_all_by_label(label).last().unwrap().scroll_to_me();
        self.w.h.run();
        let at = self.rect(label).center();
        assert!(self.w.h.ctx.content_rect().contains(at), "{label} is out of the window");
        self.w.click(at, PointerButton::Primary);
        self.w.h.run();
    }

    fn rect(&self, label: &str) -> Rect {
        self.w.h.get_all_by_label(label).last().unwrap().rect()
    }

    fn shows(&self, text: &str) -> bool {
        self.w.h.query_all_by_label_contains(text).next().is_some()
    }

    fn mods(&self) -> PathBuf {
        self.w.app().mods_dir.clone().unwrap()
    }

    fn installed(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.mods().join("hud"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort();
        names
    }

    fn staged(&self) -> usize {
        fs::read_dir(self.mods().join("_incoming")).map_or(0, Iterator::count)
    }
}

#[test]
fn a_mod_with_options_is_installed_with_what_was_picked() {
    for size in SIZES {
        let mut t = Test::new(size);
        t.open("1.0.0");
        assert!(t.shows("Page 1 of 2: Look"), "{size:?}");
        assert!(!t.mods().join("hud").exists());
        t.click("Compass");
        t.click("Next");
        assert!(t.shows("Page 2 of 2: Night sky"));
        t.click("Shooting stars");
        t.click("Back");
        t.click("Next");
        t.click("Continue");
        assert!(t.shows("Theme: Dark") && t.shows("Stars: Shooting stars"), "{size:?}");
        t.click("Install");
        assert_eq!(
            t.installed(),
            ["compass.lua", "manifest.json", "map.lua", "stars.lua", "theme.lua"]
        );
        assert_eq!(fs::read_to_string(t.mods().join("hud/theme.lua")).unwrap(), "dark");
        assert_eq!(t.staged(), 0, "nothing is left of the unpacked mod");
        assert!(t.w.app().install_options.is_none());
    }
}

#[test]
fn an_update_shows_the_earlier_choices_and_options_can_be_changed_at_the_end() {
    let mut t = Test::new(SIZES[0]);
    t.open("1.0.0");
    t.click("Light");
    assert!(!t.shows("Page 1 of"), "the second page belongs to the dark theme");
    t.click("Continue");
    t.click("Install");
    assert_eq!(t.installed(), ["manifest.json", "map.lua", "theme.lua"]);

    t.open("2.0.0");
    assert!(t.shows("Your choices from last time are filled in."));
    t.click("Continue");
    assert!(t.shows("Theme: Light") && t.shows("Update: v1.0.0 -> v2.0.0"));
    t.click("Change options");
    assert!(t.w.app().active_install_plan.is_none());
    t.click("Dark");
    t.click("Next");
    t.click("Continue");
    assert!(t.shows("Theme: Dark"));
    t.click("Install");
    assert_eq!(fs::read_to_string(t.mods().join("hud/theme.lua")).unwrap(), "dark");
    assert_eq!(t.staged(), 0);
}

#[test]
fn a_click_anywhere_on_an_option_picks_it() {
    let mut t = Test::new(SIZES[0]);
    t.open("1.0.0");
    let picked = |t: &Test, o| t.w.app().install_options.as_ref().unwrap().plan.as_ref().unwrap().is_picked(0, 0, o);
    assert!(picked(&t, 1));
    let text = t.rect("Dark letters on parchment.");
    t.w.click(text.center(), PointerButton::Primary);
    assert!(picked(&t, 0) && !picked(&t, 1));
    // Next to the text, at the right edge of the card.
    let dark = t.rect("Dark");
    let edge = egui::pos2(t.rect("Pick your options").center().x + 200.0, dark.center().y);
    t.w.click(edge, PointerButton::Primary);
    assert!(picked(&t, 1));
    // The picture is there and can be clicked too.
    t.w.click(text.center(), PointerButton::Primary);
    let below = t.rect("Bright letters on slate, for playing at night.");
    t.w.click(below.left_bottom() + egui::vec2(60.0, 60.0), PointerButton::Primary);
    assert!(picked(&t, 1));
}

#[test]
fn a_group_that_needs_an_answer_holds_the_page_back() {
    for size in SIZES {
        let mut t = Test::new(size);
        t.open("1.0.0");
        t.click("Map");
        assert!(t.shows("Pick an option first."), "{size:?}");
        assert!(t.w.h.get_by_label("Next").accesskit_node().is_disabled());
        t.click("Compass");
        assert!(!t.w.h.get_by_label("Next").accesskit_node().is_disabled());
    }
}

#[test]
fn a_broken_option_is_explained_and_another_can_be_picked() {
    let mut t = Test::new(SIZES[0]);
    t.open("1.0.0");
    t.click("Next");
    t.click("Broken");
    t.click("Continue");
    assert!(t.shows("the file 'hud/gone.lua' is missing"));
    t.click("Broken");
    assert!(!t.shows("is missing"));
    t.click("Continue");
    t.click("Install");
    assert_eq!(t.installed(), ["manifest.json", "map.lua", "theme.lua"]);
}

#[test]
fn cancel_and_escape_leave_nothing_and_let_the_next_file_in() {
    for escape in [true, false] {
        for at_the_question in [true, false] {
            let mut t = Test::new(SIZES[0]);
            t.open("1.0.0");
            let plain = t.tmp.path().join("plain.zip");
            let manifest = r#"{"schema_version":1,"mod_id":"plain","name":"Plain","version":"1.0.0"}"#;
            let entries = [("plain/manifest.json".to_owned(), manifest.as_bytes().to_vec())];
            fablex_install::write_zip_entries(&plain, &entries).unwrap();
            t.w.h.state_mut().queue_install_path(plain);
            t.w.h.run();
            assert!(t.w.app().active_install_plan.is_none(), "one at a time");
            if at_the_question {
                t.click("Next");
                t.click("Continue");
            }
            if escape {
                t.w.press(egui::Key::Escape);
            } else {
                t.click("Cancel");
            }
            assert!(t.w.app().install_options.is_none() && t.shows("Plain (plain)"));
            t.click("Cancel");
            assert!(!t.mods().join("hud").exists());
            assert_eq!(t.staged(), 0);
        }
    }
}

#[test]
fn the_keyboard_reaches_every_option() {
    let mut t = Test::new(SIZES[2]);
    t.open("1.0.0");
    for label in ["Light", "Compass", "Continue"] {
        let mut there = false;
        for _ in 0..20 {
            t.w.press(egui::Key::Tab);
            there = t.w.h.query_all_by_label(label).any(|n| n.accesskit_node().is_focused());
            if there {
                break;
            }
        }
        assert!(there, "Tab never reached {label}");
        t.w.press(egui::Key::Space);
    }
    assert!(t.shows("Theme: Light") && t.shows("Extras: Map and Compass"));
}
