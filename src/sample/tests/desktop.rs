use super::{open_in, Scratch};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use fablex_mods_app::{install_windows_fonts, AppPlatform, ModsApp};
use std::path::{Path, PathBuf};

#[derive(Debug)]
struct NoShell;

impl AppPlatform for NoShell {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        panic!("unexpected archive picker")
    }

    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        panic!("unexpected folder picker")
    }

    fn open_local_path(&mut self, _: &Path) -> Result<(), String> {
        panic!("unexpected shell action")
    }
}

fn manager(base: &Scratch) -> ModsApp {
    let mut app = ModsApp::new(None, vec![], Box::new(NoShell));
    app.set_auto_refresh(false);
    let local = base.0.clone();
    app.set_sample_library(move || open_in(&local).map_err(|err| err.to_string()));
    app
}

fn click(h: &mut Harness<'_, ModsApp>, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn save(h: &mut Harness<'_, ModsApp>, name: &str) {
    click(h, "Loadouts");
    let role = egui::accesskit::Role::TextInput;
    h.get_by_role_and_label(role, "Loadout name").click();
    h.run();
    h.get_by_role_and_label(role, "Loadout name")
        .type_text(name);
    h.run();
    click(h, "Save loadout");
}

const HERO: &str = "Hero Boost (first-lua-mod)";

#[test]
fn practice_library_switches_survive_real_loadout_apply_undo_and_reopen() {
    let base = Scratch::new();
    let mods = base.0.join("FableModManager/Samples/FableExtMods");
    let mut h = Harness::builder()
        .with_size([1024.0, 680.0])
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), manager(&base));
    h.run();
    assert!(!mods.exists());
    click(&mut h, "Try sample library");
    h.get_by_label("Sample library");
    h.get_by_label("Exit sample");
    for label in [
        HERO,
        "Timers and Saves (lua-timers-and-saves)",
        "Lua NPC Inspector (lua-npc-inspector)",
        "Muscle Morph (lua-muscle-morph)",
    ] {
        h.get_by_label(label);
    }

    save(&mut h, "Exploration");
    click(&mut h, "Close loadouts");
    click(&mut h, HERO);
    let hero_off = || {
        let (state, warning) = fablex_install::load_mods_state(&mods);
        assert!(warning.is_none());
        state.off.contains("first-lua-mod")
    };
    assert!(hero_off());
    click(&mut h, "Loadouts");
    click(&mut h, "Preview Exploration");
    h.get_by_label("Switch on (1)");
    assert!(hero_off());
    click(&mut h, "Apply loadout");
    assert!(!hero_off());
    click(&mut h, "Loadouts");
    click(&mut h, "Undo last loadout");
    assert!(hero_off());
    click(&mut h, "Exit sample");
    assert!(h.query_by_label("Sample library").is_none());
    click(&mut h, "Try sample library");
    h.get_by_label(HERO);
    h.get_by_label("Disabled (1)");
    assert!(hero_off());
    click(&mut h, "Loadouts");
    h.get_by_label("Preview Exploration");
}

#[cfg(feature = "preview")]
#[test]
#[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
fn capture_sample_gallery() {
    let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/preview");
    std::fs::create_dir_all(&output).unwrap();
    for (width, height) in [(1024, 680), (640, 400)] {
        let base = Scratch::new();
        let mut h = Harness::builder()
            .with_size([width as f32, height as f32])
            .with_context_setup(install_windows_fonts)
            .wgpu()
            .build_ui_state(|ui, app| app.render(ui), manager(&base));
        h.set_render_cursor(false);
        h.run();
        let capture = |h: &mut Harness<'_, ModsApp>, name: &str| {
            for _ in 0..3 {
                h.step();
            }
            let frame = h.render().unwrap();
            assert_eq!(frame.dimensions(), (width, height));
            frame
                .save(output.join(format!("{name}-{width}x{height}.png")))
                .unwrap();
        };
        capture(&mut h, "welcome");
        click(&mut h, "Try sample library");
        capture(&mut h, "sample");
        if width == 1024 {
            click(&mut h, "Home");
            capture(&mut h, "home");
            click(&mut h, "Preferences");
            capture(&mut h, "preferences");
            click(&mut h, "Updates");
            capture(&mut h, "updates");
            click(&mut h, "Tools");
            click(&mut h, "Performance");
            capture(&mut h, "tools-benchmark");
            click(&mut h, "Security");
            capture(&mut h, "tools-security");
            click(&mut h, "Mod Creator");
            capture(&mut h, "tools-creator");
            click(&mut h, "Preferences");
            click(&mut h, "Spire Sapphire");
            click(&mut h, "Mods");
            capture(&mut h, "sample-sapphire");
            click(&mut h, "Preferences");
            click(&mut h, "Albion Emerald");
            click(&mut h, "Mods");
            click(&mut h, "Command palette");
            capture(&mut h, "spotlight");
            click(&mut h, "Close palette");
            click(&mut h, "Compact view");
            capture(&mut h, "sample-compact");
            click(&mut h, "Comfortable view");
            click(&mut h, "Light mode");
            capture(&mut h, "sample-light");
            click(&mut h, "Dark mode");
        }
        save(&mut h, "All examples");
        click(&mut h, "Close loadouts");
        click(&mut h, HERO);
        save(&mut h, "Exploration");
        capture(&mut h, "loadouts");
    }
}
