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
    click(&mut h, "Mods");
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
    h.get_by_label("Off (1)");
    assert!(hero_off());
    click(&mut h, "Loadouts");
    h.get_by_label("Preview Exploration");
}

/// Renders every page into `target/preview`:
/// `cargo test --features preview capture_sample_gallery -- --ignored`.
/// Each window size and theme is a test of its own. Graphics drivers can crash when several
/// devices are used in one process, so the tests take turns. To run them at the same time, start
/// one process per test name, such as `capture_sample_gallery_dark_wide`.
#[cfg(feature = "preview")]
mod gallery {
    use super::*;
    use fablex_mods_app::fableext_setup::{CancelFlag, FableExtBackend, FABLEEXT_REPO};
    use fablex_mods_app::updater::{RemoteRelease, UpdateBackend, UpdateCheckOutcome, Version};
    use fablex_mods_app::ThemeMode;
    use std::sync::{Arc, Mutex, PoisonError};

    static GRAPHICS: Mutex<()> = Mutex::new(());

    /// Makes the first-run question appear. Answering it is not part of the gallery.
    struct Unasked;

    impl UpdateBackend for Unasked {
        fn repo_slug(&self) -> &str {
            "example/fable-mod-manager"
        }

        fn check_latest(&self, _: Version) -> Result<UpdateCheckOutcome, String> {
            panic!("the gallery never contacts anybody")
        }

        fn download_release(&self, _: &RemoteRelease, _: &Path) -> Result<(PathBuf, String), String> {
            panic!("the gallery never downloads")
        }

        fn relaunch_exe(&self, _: &Path) -> Result<(), String> {
            panic!("the gallery never starts programs")
        }
    }

    /// Knows one FableExt release. Nothing can be downloaded.
    struct OneRelease;

    impl FableExtBackend for OneRelease {
        fn releases_json(&self, _: &CancelFlag) -> Result<String, String> {
            let base = format!("https://github.com/{FABLEEXT_REPO}/releases/download/v0.2.0");
            let zip = "fable-ext-v0.2.0-win64-runtime.zip";
            Ok(format!(
                r#"[{{"tag_name":"v0.2.0","prerelease":false,"assets":[
                  {{"name":"{zip}","size":9000000,"browser_download_url":"{base}/{zip}"}},
                  {{"name":"SHA256SUMS.txt","size":9,"browser_download_url":"{base}/SHA256SUMS.txt"}}]}}]"#
            ))
        }

        fn checksums(&self, _: &str, _: &CancelFlag) -> Result<String, String> {
            Err("the gallery never downloads".to_owned())
        }

        fn download(&self, _: &str, _: u64, _: &Path, _: &CancelFlag) -> Result<(), String> {
            Err("the gallery never downloads".to_owned())
        }
    }

    struct Gallery {
        h: Harness<'static, ModsApp>,
        suffix: String,
        size: (u32, u32),
    }

    impl Gallery {
        fn new(app: ModsApp, size: (u32, u32), mode: ThemeMode) -> Self {
            let mut app = app;
            app.set_auto_refresh(false);
            app.set_theme_mode(mode);
            let mut h = Harness::builder()
                .with_size([size.0 as f32, size.1 as f32])
                .with_context_setup(install_windows_fonts)
                .wgpu()
                .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
            h.set_render_cursor(false);
            h.run();
            let theme = mode.as_str();
            Self {
                h,
                suffix: format!("{theme}-{}x{}", size.0, size.1),
                size,
            }
        }

        fn shot(&mut self, name: &str) {
            for _ in 0..3 {
                self.h.step();
            }
            let frame = self.h.render().unwrap();
            assert_eq!(frame.dimensions(), self.size);
            let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/preview");
            std::fs::create_dir_all(&output).unwrap();
            frame
                .save(output.join(format!("{name}-{}.png", self.suffix)))
                .unwrap();
        }

        fn click(&mut self, label: &str) {
            self.h.get_all_by_label(label).last().unwrap().scroll_to_me();
            self.h.run();
            self.h.get_all_by_label(label).last().unwrap().click();
            self.h.run();
        }

        fn escape(&mut self) {
            self.h.key_press(egui::Key::Escape);
            self.h.run();
        }
    }

    /// Everything about source links, and the notice about an install that never finished.
    fn capture_links(g: &mut Gallery, base: &Path, game: &Path, mode: ThemeMode) {
        let mods = game.join("FableExtMods");
        let source = base.join("source/night_sky");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(
            source.join("manifest.json"),
            r#"{"schema_version":1,"mod_id":"night_sky","name":"Night Sky","version":"1.2.0"}"#,
        )
        .unwrap();
        g.h.state_mut().queue_install_path(source);
        g.h.run();
        g.shot("install-dialog");
        g.click("Install");
        // A mod with a DLL. The warning must stay next to the buttons.
        let native = base.join("source/better_camera");
        std::fs::create_dir_all(native.join("plugins")).unwrap();
        std::fs::write(native.join("plugins/better_camera.dll"), b"MZ").unwrap();
        std::fs::write(
            native.join("manifest.json"),
            r#"{"schema_version":1,"mod_id":"better_camera","name":"Better Camera","version":"2.0.0","tiers":{"plugins":["plugins/better_camera.dll"]}}"#,
        )
        .unwrap();
        g.h.state_mut().queue_install_path(native);
        g.h.run();
        g.shot("install-dll");
        g.click("Cancel");
        let link = "https://mods.example.com/fable/night-sky?file=12";
        let url = fablex_install::SourceUrl::parse(link).unwrap();
        fablex_install::set_source_url(&mods.join("night_sky"), Some(url)).unwrap();
        g.click("Refresh");
        g.click("More for night_sky");
        g.click("Show details");
        g.h.get_by_label("Copy link").scroll_to_me();
        g.h.run();
        g.shot("link-card");
        g.click("Edit link");
        g.shot("link-edit");
        g.click("Cancel link edit");
        g.click("Open link…");
        g.shot("link-open");
        g.escape();

        fablex_install::save_loadout(&mods, "Evening walk").unwrap();
        g.click("Loadouts");
        g.click("Refresh");
        g.click("Share");
        g.shot("link-share");
        g.click("Copy code with links");

        // A share code whose name is in use.
        let loadout = fablex_install::list_loadouts(&mods).remove(0);
        let code = fablex_install::encode_loadout_code(&loadout).unwrap();
        let field = g.h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Import share code");
        field.scroll_to_me();
        field.focus();
        field.type_text(&code);
        g.h.run();
        g.click("Add loadout");
        g.shot("toast-name-in-use");

        // What a crash leaves: the old copy set aside and the new version not placed.
        let kept = mods.join("_kept_mods/2026-01-01T00-00-00Z-1-0");
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(
            kept.join(".fablex-installing.json"),
            r#"{"schema_version":1,"mods":["night_sky"]}"#,
        )
        .unwrap();
        std::fs::rename(mods.join("night_sky"), kept.join("night_sky")).unwrap();
        let mut app = ModsApp::new(Some(game.to_path_buf()), vec![], Box::new(NoShell));
        app.set_auto_refresh(false);
        app.set_theme_mode(mode);
        *g.h.state_mut() = app;
        g.h.run();
        g.click("Mods");
        g.shot("unfinished-install");
        g.click("Home");
        g.shot("unfinished-install-home");
        g.click("Loadouts");
        g.click("Preview Evening walk");
        g.h.get_by_label("Open link for night_sky…").scroll_to_me();
        g.h.run();
        g.shot("missing-mods");
    }

    fn capture(size: (u32, u32), mode: ThemeMode) {
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();

        // First run, with the update question on top.
        let mut app = manager(&base);
        app.set_update_backend(Arc::new(Unasked));
        let mut g = Gallery::new(app, size, mode);
        g.shot("first-run");
        g.click("No thanks");
        g.shot("welcome");

        // The practice library: every page.
        g.click("Try sample library");
        g.shot("mods");
        g.click("Home");
        g.shot("home");
        g.click("Loadouts");
        g.shot("loadouts-empty");
        for (page, name) in [("Fix a problem", "fix"), ("Settings", "settings")] {
            g.click(page);
            g.shot(name);
        }
        g.click("Updates");
        g.shot("updates");
        g.click("Advanced");
        g.shot("updates-advanced");
        for (title, name) in [
            ("Check my setup", "check"),
            ("Find a crashing mod", "crash-finder"),
            ("Game logs", "logs"),
            ("File conflicts", "conflicts"),
            ("Saves", "saves"),
            ("Turn all mods off", "mods-off"),
            ("Change history", "history"),
            ("Mod safety", "safety"),
            ("Load times", "load-times"),
            ("In-game menu (F10)", "game-menu"),
            ("Support report", "support"),
        ] {
            g.click("Fix a problem");
            g.click(title);
            g.shot(name);
        }
        for (title, name) in [
            ("Downloads folder", "downloads"),
            ("Import from MO2 or Vortex", "import"),
            ("Create a mod", "create"),
        ] {
            g.click("Add mod");
            g.click(title);
            g.shot(name);
        }

        // Menus, dialogs, details and messages on the Mods page.
        g.click("Mods");
        g.click("Add mod");
        g.shot("add-mod-menu");
        g.escape();
        g.click("View");
        g.shot("view-menu");
        g.click("Comfortable view");
        g.shot("mods-comfortable");
        g.click("View");
        g.click("Compact view");
        g.click("More for first-lua-mod");
        g.shot("row-menu");
        g.click("Show details");
        g.shot("mod-details");
        g.click("Mod settings");
        g.shot("mod-settings");
        g.click("Mods");
        if g.h.query_by_label("‹ Back to Mods").is_some() {
            g.click("‹ Back to Mods");
        }
        g.click("Command palette");
        g.shot("palette");
        g.escape();
        g.click(HERO);
        g.shot("toast");
        g.click("Loadouts");
        g.shot("toast-loadouts");
        g.click("Settings");
        g.click("Show all");
        g.shot("shortcuts");
        g.escape();
        save(&mut g.h, "Exploration");
        g.shot("loadouts");

        // A real-looking game folder: the checklist, then problems that need attention.
        let game = base.0.join("Fable");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("Fable.exe"), b"MZ").unwrap();
        let mut g = Gallery::new(
            ModsApp::new(Some(game.clone()), vec![], Box::new(NoShell)),
            size,
            mode,
        );
        g.h.state_mut().set_fableext_backend(Arc::new(OneRelease));
        g.shot("checklist-install");
        g.click("Install FableExt…");
        g.shot("fableext-setup");
        g.escape();
        // Stand-ins for FableExt's files, and another mod's file in the way at first.
        std::fs::write(game.join("version.dll"), b"MZ camera mod").unwrap();
        g.click("Refresh");
        g.shot("checklist-other-mod");
        g.click("Install FableExt…");
        g.h.get_by_label("Check GitHub for FableExt").click();
        for _ in 0..500 {
            g.h.step();
            if g.h.query_by_label("Download and install v0.2.0").is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        g.h.run_steps(4);
        g.shot("fableext-review");
        g.h.get_by_label("Take the other mod's file out of use").scroll_to_me();
        g.h.run();
        g.shot("fableext-review-end");
        g.escape();
        let bin = game.join("FableExtMods/_bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("fablex_core.dll"), b"MZ core").unwrap();
        std::fs::write(game.join("version.dll"), b"MZ FABLEX_PROXY_BOOT").unwrap();
        g.click("Refresh");
        g.click("Create them");
        g.shot("checklist-add-mod");

        let mods = game.join("FableExtMods");
        for (id, name, needs) in [
            ("core_lib", "Core Library", ""),
            ("child_mod", "A mod with quite a long name that needs the core library", r#""core_lib": "*""#),
        ] {
            std::fs::create_dir_all(mods.join(id)).unwrap();
            std::fs::write(
                mods.join(id).join("manifest.json"),
                format!(
                    r#"{{"schema_version":1,"mod_id":"{id}","name":"{name}","version":"1.0.0","dependencies":{{{needs}}}}}"#
                ),
            )
            .unwrap();
        }
        g.click("Refresh");
        g.shot("checklist-play");
        fablex_install::set_mod_enabled(&mods, "core_lib", false).unwrap();
        g.click("Refresh");
        g.click("Mods");
        g.shot("attention");
        g.click("Fix a problem");
        g.shot("fix-attention");
        g.click("Mods");
        g.click("Launch options");
        g.shot("launch-options");
        g.escape();

        // Save backups and the restore dialog.
        std::fs::create_dir_all(mods.join("_cosave_vault")).unwrap();
        std::fs::write(mods.join("_cosave_vault/slot.bin"), b"mod data").unwrap();
        let snapshot = fablex_install::save_backups::create_save_snapshot(&mods, "Before combat", None)
            .unwrap()
            .file_name;
        g.click("Refresh");
        g.click("Fix a problem");
        g.click("Saves");
        g.shot("saves-backups");
        g.click(&format!("Restore {snapshot}"));
        g.shot("saves-restore");
        g.escape();

        // A linked mod folder cannot be recycled, which gives a long warning.
        let source = base.0.join("source/linked_mod");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(
            source.join("manifest.json"),
            r#"{"schema_version":1,"mod_id":"linked_mod","name":"Linked mod","version":"1.0.0"}"#,
        )
        .unwrap();
        let limits = fablex_install::ArchiveLimits::default();
        let plan = fablex_install::prepare_install(&mods, &source, &limits).unwrap();
        fablex_install::commit_install(plan, fablex_install::CommitOptions::default()).unwrap();
        let real = base.0.join("linked_mod");
        std::fs::rename(mods.join("linked_mod"), &real).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&mods.join("linked_mod"), &real])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        g.click("Refresh");
        g.click("Mods");
        g.click("More for linked_mod");
        g.click("Move to Recycle Bin");
        g.shot("remove-dialog");
        g.click("Move to Recycle Bin");
        g.shot("toast-long");
        g.click("Dismiss");
        capture_links(&mut g, &base.0, &game, mode);
    }

    #[test]
    #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
    fn capture_sample_gallery_dark_wide() {
        capture((1024, 680), ThemeMode::Dark);
    }

    #[test]
    #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
    fn capture_sample_gallery_light_wide() {
        capture((1024, 680), ThemeMode::Light);
    }

    #[test]
    #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
    fn capture_sample_gallery_dark_small() {
        capture((640, 400), ThemeMode::Dark);
    }

    #[test]
    #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
    fn capture_sample_gallery_light_small() {
        capture((640, 400), ThemeMode::Light);
    }
}
