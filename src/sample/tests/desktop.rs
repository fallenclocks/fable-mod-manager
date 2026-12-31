use super::{open_in, Scratch};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
#[cfg(feature = "preview")]
use fablex_mods_app::{pretend_controller, Connected, ControllerKind, Held};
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
    click(&mut h, "Open practice library");
    h.get_by_label("Practice library");
    h.get_by_label("Leave practice");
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
    click(&mut h, "Leave practice");
    assert!(h.query_by_label("Practice library").is_none());
    click(&mut h, "Open practice library");
    h.get_by_label(HERO);
    h.get_by_label("Off (1)");
    assert!(hero_off());
    click(&mut h, "Loadouts");
    h.get_by_label("Preview Exploration");
}

/// The way of a real download: GitHub's answer, its redirect to the file server, and the check of
/// the fingerprint. The file is a small one of FableExt. It is only downloaded and not installed.
#[test]
#[ignore = "contacts GitHub"]
fn downloads_a_published_release_from_github() {
    use fablex_mods_app::online::{nxm::NxmLink, secrets::MemorySecret, NexusConfig};

    let base = Scratch::new();
    let game = base.0.join("Fable");
    std::fs::create_dir_all(game.join("FableExtMods")).unwrap();
    std::fs::write(game.join("Fable.exe"), b"stand-in").unwrap();
    let mut app = ModsApp::new(Some(game.clone()), vec![], Box::new(NoShell));
    app.set_auto_refresh(false);
    app.set_online(fablex_mods_app::OnlineSetup {
        web: std::sync::Arc::new(crate::web_backend::CurlWeb::default()),
        nexus: NexusConfig::released(),
        secrets: std::sync::Arc::new(MemorySecret::default()),
        links: None,
    });
    let mut h = Harness::builder()
        .with_size([1280.0, 1200.0])
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
    h.run_steps(5);
    // Without a game on Nexus Mods this does nothing but say so.
    h.state_mut().open_outside_link(NxmLink::parse("nxm://fable/mods/1/files/2"));
    h.run_steps(3);
    click(&mut h, "Dismiss");
    click(&mut h, "Add mod");
    click(&mut h, "Downloads");
    let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Link");
    field.focus();
    field.type_text("https://github.com/fallenclocks/fable-ext/releases/download/v0.1.0-alpha.2/fable-ext-v0.1.0-alpha.2-mo2-plugin.zip");
    h.run();
    h.get_by_label("Download").click();
    let start = std::time::Instant::now();
    let done = "Downloaded. It is the file that was published on GitHub.";
    while h.query_by_label(done).is_none() {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let seen: Vec<String> = h.query_all_by_label_contains("GitHub").filter_map(|n| {
            use egui_kittest::kittest::NodeT;
            n.accesskit_node().value().or(n.accesskit_node().label())
        }).collect();
        assert!(start.elapsed().as_secs() < 120, "{seen:?}");
    }
    let files = std::fs::read_dir(game.join("FableExtMods/_downloads")).unwrap();
    assert_eq!(files.filter(|f| f.as_ref().unwrap().path().is_file()).count(), 1);
}

/// Renders every page into `target/preview`:
/// `cargo test --features preview capture_ -- --ignored`.
/// Each window size and theme is a test of its own. Graphics drivers can crash when several
/// devices are used in one process, so the tests take turns. To run them at the same time, start
/// one process per test name, such as `wide::capture_sample_gallery_dark`.
#[cfg(feature = "preview")]
mod gallery {
    use super::*;
    use fablex_mods_app::fableext_setup::{CancelFlag, FableExtBackend, FABLEEXT_REPO};
    use fablex_mods_app::updater::{RemoteRelease, UpdateBackend, UpdateCheckOutcome, Version};
    use fablex_mods_app::ThemeMode;
    use egui_kittest::kittest::NodeT;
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

    /// Window size in pixels, text zoom and theme of one set of pictures.
    #[derive(Clone, Copy)]
    struct Look {
        size: (u32, u32),
        zoom: f32,
        mode: ThemeMode,
    }

    struct Gallery {
        h: Harness<'static, ModsApp>,
        suffix: String,
        size: (u32, u32),
    }

    impl Gallery {
        fn new(app: ModsApp, look: Look) -> Self {
            let Look { size, zoom, mode } = look;
            let mut app = app;
            app.set_auto_refresh(false);
            app.set_theme_mode(mode);
            let mut h = Harness::builder()
                .with_size([size.0 as f32 / zoom, size.1 as f32 / zoom])
                .with_pixels_per_point(zoom)
                .with_context_setup(install_windows_fonts)
                .wgpu()
                .build_ui_state(|ui, app: &mut ModsApp| app.render(ui), app);
            h.set_render_cursor(false);
            h.run();
            let theme = mode.as_str();
            let text = if zoom == 1.0 {
                String::new()
            } else {
                format!("-text{:.0}", zoom * 100.0)
            };
            Self {
                h,
                suffix: format!("{theme}-{}x{}{text}", size.0, size.1),
                size,
            }
        }

        fn shot(&mut self, name: &str) {
            for _ in 0..3 {
                self.h.step();
            }
            let frame = self.h.render().unwrap();
            // A zoomed window is a whole number of points, so it can differ by a pixel.
            let (w, h) = frame.dimensions();
            assert!(w.abs_diff(self.size.0) <= 1 && h.abs_diff(self.size.1) <= 1, "{w}x{h}");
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

        /// Clicks a button whose name also has a date in it.
        fn click_starting(&mut self, start: &str) {
            self.h.get_by_label_contains(start).scroll_to_me();
            self.h.run();
            self.h.get_by_label_contains(start).click();
            self.h.run();
        }

        /// Background work has to end before its page can be shown.
        fn wait_for(&mut self, label: &str) {
            for _ in 0..1000 {
                if self.h.query_all_by_label(label).next().is_some() {
                    self.h.run();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                self.h.step();
            }
            panic!("'{label}' never showed");
        }

        /// Clicks with the mouse, where a person would: on something that can be seen.
        fn point(&mut self, label: &str) {
            fn find<'a>(g: &'a Gallery, label: &'a str) -> egui_kittest::Node<'a> {
                let mut all: Vec<_> = g.h.get_all_by_label_contains(label).collect();
                let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().as_deref() == Some(label);
                let at = all.iter().rposition(named).unwrap_or(all.len() - 1);
                all.swap_remove(at)
            }
            find(self, label).scroll_to_me();
            for _ in 0..8 {
                self.h.step();
            }
            let at = find(self, label).rect().center();
            assert!(self.h.ctx.content_rect().contains(at), "{label} is out of the window");
            self.h.hover_at(at);
            self.h.step();
            for pressed in [true, false] {
                self.h.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                self.h.step();
            }
            self.h.run();
        }

        fn keys(&mut self, keys: &[egui::Key]) {
            for key in keys {
                self.h.key_press(*key);
                self.h.run();
            }
        }

        /// Presses Tab until the control called `label` has the focus.
        fn tab_to(&mut self, label: &str) {
            for _ in 0..80 {
                self.keys(&[egui::Key::Tab]);
                let there = self
                    .h
                    .query_all_by_label_contains(label)
                    .any(|n| n.accesskit_node().is_focused());
                if there {
                    return;
                }
            }
            panic!("Tab never reached {label}");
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
        g.click("Fix a problem");
        g.click("Get it back…");
        g.shot("unfinished-install-dialog");
        g.escape();
        g.click("Loadouts");
        g.click("Preview Evening walk");
        g.h.get_by_label_contains("Open link for ").scroll_to_me();
        g.h.run();
        g.shot("missing-mods");
    }

    fn capture(look: Look) {
        let mode = look.mode;
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();

        // First run, with the update question on top.
        let mut app = manager(&base);
        app.set_update_backend(Arc::new(Unasked));
        let mut g = Gallery::new(app, look);
        g.shot("first-run");
        g.click("No thanks");
        g.shot("welcome");

        // The practice library: every page.
        g.click("Open practice library");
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
            if name == "game-menu" {
                g.click("Keys, buttons and size…");
                g.shot("game-menu-dialog");
                g.click("Controller");
                g.shot("game-menu-controller");
                for (kind, name) in [
                    (ControllerKind::Xbox, "game-menu-controller-xbox"),
                    (ControllerKind::Ps5, "game-menu-controller-ps5"),
                    (ControllerKind::SteamController, "game-menu-controller-steam"),
                    (ControllerKind::Ps5, "game-menu-controller-hidden"),
                ] {
                    // LB, the left stick, D-pad right and A.
                    let held = if name.ends_with("steam") || name.ends_with("hidden") {
                        Held::default()
                    } else {
                        Held {
                            buttons: 0b110_0000_0001,
                            sticks: [egui::vec2(0.7, -0.7), egui::Vec2::ZERO],
                            triggers: [0.0, 0.6],
                        }
                    };
                    pretend_controller(&g.h.ctx, Some(Connected { kind, held, hidden: name.ends_with("hidden") }));
                    g.shot(name);
                }
                g.escape();
            }
        }
        for (title, name) in [
            ("Downloads", "downloads"),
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
        if g.h.query_by_label("Back to Mods").is_some() {
            g.click("Back to Mods");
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
        std::fs::write(game.join("Fable.exe"), PROGRAM).unwrap();
        let mut g = Gallery::new(
            ModsApp::new(Some(game.clone()), vec![], Box::new(NoShell)),
            look,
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
        g.h.get_by_label("Check GitHub for FableExt").scroll_to_me();
        g.h.run();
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
        fablex_install::save_backups::create_save_snapshot(&mods, "Before combat", None).unwrap();
        g.click("Refresh");
        g.click("Fix a problem");
        g.click("Saves");
        g.shot("saves-backups");
        while g.h.query_all_by_label("Dismiss").count() > 0 {
            g.h.get_all_by_label("Dismiss").next().unwrap().click();
            g.h.run();
        }
        g.click_starting("Restore Before combat, ");
        g.shot("saves-restore");
        g.escape();

        if look.size.1 as f32 / look.zoom < 300.0 {
            // Too little is left of the list here to open the menu of a row.
            return;
        }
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
        if g.h.query_by_label("Read all").is_some() {
            g.click("Read all");
            g.shot("toast-long-all");
            g.click("Close");
        }
        g.click("Dismiss");
        capture_links(&mut g, &base.0, &game, mode);
    }

    /// Somebody with 200 mods whose game crashes, then a friend's modpack, then the keyboard.
    fn capture_large_library(look: Look) {
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let game = base.0.join("Fable");
        let mods = game.join("FableExtMods");
        std::fs::create_dir_all(mods.join("_bin")).unwrap();
        std::fs::write(mods.join("_bin/fablex_core.dll"), b"MZ core").unwrap();
        std::fs::write(game.join("version.dll"), b"MZ FABLEX_PROXY_BOOT").unwrap();
        std::fs::write(game.join("Fable.exe"), PROGRAM).unwrap();
        for i in 0..200 {
            let dir = mods.join(format!("mod_{i:03}"));
            std::fs::create_dir_all(dir.join("assets")).unwrap();
            std::fs::write(
                dir.join("manifest.json"),
                format!(r#"{{"schema_version":1,"mod_id":"mod_{i:03}","name":"Albion Tweak {i:03}","version":"1.{i}.0"}}"#),
            )
            .unwrap();
            std::fs::write(dir.join(format!("assets/tree_{}.dds", i % 150)), b"tree").unwrap();
        }
        let logs = mods.join("_runtime/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(
            logs.join("fablex.jsonl"),
            concat!(
                r#"{"timestamp":"2027-02-20T19:00:01Z","level":"info","message":"200 mods loaded"}"#, "\n",
                r#"{"timestamp":"2027-02-20T19:04:11Z","level":"warn","mod_id":"mod_017","message":"timer took 40 ms"}"#, "\n",
                r#"{"timestamp":"2027-02-20T19:04:12Z","level":"error","mod_id":"mod_042","code":"FX-E401","message":"script stopped: attempt to index a nil value (field 'hero')"}"#, "\n",
            ),
        )
        .unwrap();
        let app = ModsApp::new(Some(game.clone()), vec![], Box::new(NoShell));
        let mut g = Gallery::new(app, look);
        g.shot("many-mods");
        g.click("Home");
        g.shot("many-home");
        g.click("Fix a problem");
        g.shot("many-fix");
        g.click("Game logs");
        g.shot("many-logs");
        g.click("Fix a problem");
        g.click("File conflicts");
        g.shot("many-conflicts");
        g.click("Fix a problem");
        g.click("Find a crashing mod");
        g.click("Start");
        g.shot("many-crash-finder");
        g.click("It crashed");
        g.shot("many-crash-finder-2");
        g.click("Mods");
        g.shot("many-crash-finder-mods");

        // Tab alone, from the Mods page.
        for n in [1, 8, 20] {
            for _ in 0..n {
                g.h.key_press(egui::Key::Tab);
                g.h.run();
            }
            g.shot(&format!("keyboard-tab-{n}"));
        }

        g.click("View");
        g.click("Select several mods");
        g.h.key_press(egui::Key::Escape);
        g.h.run();
        for key in [egui::Key::Home, egui::Key::Space, egui::Key::ArrowDown, egui::Key::Space] {
            g.h.key_press(key);
            g.h.run();
        }
        g.shot("keyboard-select-several");

        // A modpack from a friend, dropped into a library without any of its mods.
        let pack = fablex_install::export_portable_modpack_zip(&mods, "Friends pack", true, true).unwrap();
        let friend = base.0.join("friend/Fable");
        std::fs::create_dir_all(friend.join("FableExtMods/_bin")).unwrap();
        std::fs::write(friend.join("FableExtMods/_bin/fablex_core.dll"), b"MZ core").unwrap();
        std::fs::write(friend.join("version.dll"), b"MZ FABLEX_PROXY_BOOT").unwrap();
        std::fs::write(friend.join("Fable.exe"), PROGRAM).unwrap();
        for with_mods in [true, false] {
            let pack = if with_mods {
                pack.clone()
            } else {
                fablex_install::export_portable_modpack_zip(&mods, "List only", false, true).unwrap()
            };
            let app = ModsApp::new(Some(friend.clone()), vec![], Box::new(NoShell));
            let mut g = Gallery::new(app, look);
            g.h.state_mut().queue_install_path(pack);
            g.h.run();
            g.shot(if with_mods { "modpack-with-mods" } else { "modpack-list-only" });
        }
    }

    /// The least that counts as a Windows program.
    const PROGRAM: [u8; 68] = {
        let mut bytes = [0; 68];
        (bytes[0], bytes[1], bytes[60]) = (b'M', b'Z', 64);
        (bytes[64], bytes[65]) = (b'P', b'E');
        bytes
    };

    /// A library with FableExt and `ids` in it.
    fn ready_game(base: &Path, ids: &[(&str, &str)]) -> PathBuf {
        let game = base.join("Fable");
        let mods = game.join("FableExtMods");
        for dir in ["_bin", "_config", "_loadouts", "_runtime", "_cosave_vault"] {
            std::fs::create_dir_all(mods.join(dir)).unwrap();
        }
        std::fs::write(mods.join("_bin/fablex_core.dll"), b"MZ core").unwrap();
        std::fs::write(game.join("version.dll"), b"MZ FABLEX_PROXY_BOOT").unwrap();
        std::fs::write(game.join("Fable.exe"), PROGRAM).unwrap();
        for (id, name) in ids {
            std::fs::create_dir_all(mods.join(id)).unwrap();
            let manifest =
                format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"{name}","version":"1.0.0"}}"#);
            std::fs::write(mods.join(id).join("manifest.json"), manifest).unwrap();
            std::fs::write(mods.join(id).join("config.defaults.toml"), "damage_multiplier = 1\n").unwrap();
        }
        game
    }

    fn open(game: &Path, look: Look) -> Gallery {
        Gallery::new(ModsApp::new(Some(game.to_path_buf()), vec![], Box::new(NoShell)), look)
    }

    /// Has game support data v4, which knows [`PROGRAM`].
    struct NewTable(String);

    impl NewTable {
        fn hash(bytes: &[u8]) -> String {
            let mut hash = fablex_mods_app::updater::Sha256::new();
            hash.update(bytes);
            hash.finalize_hex()
        }

        fn new() -> Self {
            let exe = Self::hash(&PROGRAM);
            Self(format!(
                r#"{{"format":1,"game":"fable","table_version":4,"ids":{{}},"builds":{{"{exe}":{{"exe_version":"1.1","offsets":{{}}}}}}}}"#
            ))
        }
    }

    impl FableExtBackend for NewTable {
        fn releases_json(&self, _: &CancelFlag) -> Result<String, String> {
            let base = format!("https://github.com/{FABLEEXT_REPO}/releases/download/ids-v4");
            let size = self.0.len();
            Ok(format!(
                r#"[{{"tag_name":"ids-v4","assets":[
                  {{"name":"fablex-ids.json","size":{size},"browser_download_url":"{base}/fablex-ids.json"}},
                  {{"name":"SHA256SUMS.txt","size":9,"browser_download_url":"{base}/SHA256SUMS.txt"}}]}}]"#
            ))
        }

        fn checksums(&self, _: &str, _: &CancelFlag) -> Result<String, String> {
            Ok(format!("{}  fablex-ids.json\n", Self::hash(self.0.as_bytes())))
        }

        fn download(&self, _: &str, _: u64, to: &Path, _: &CancelFlag) -> Result<(), String> {
            std::fs::write(to, &self.0).map_err(|e| e.to_string())
        }
    }

    /// The game was updated, and FableExt has published support for the new version.
    fn capture_game_update(look: Look) {
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let game = ready_game(&base.0, &[("night_sky", "Night Sky"), ("sword_glow", "Sword Glow")]);
        std::fs::write(game.join("Fable.exe"), b"MZ before the update").unwrap();
        let mut g = open(&game, look);
        g.h.state_mut().set_fableext_backend(Arc::new(NewTable::new()));
        std::fs::write(game.join("Fable.exe"), PROGRAM).unwrap();
        g.click("Refresh");
        g.click("Fix a problem");
        g.shot("game-update-notice");
        g.click("Get game support…");
        g.shot("game-support");
        g.h.get_by_label("Look on GitHub").click();
        for _ in 0..500 {
            g.h.step();
            if g.h.query_by_label("Install game support data v4?").is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        g.shot("game-support-found");
        g.click("Install");
        g.shot("game-support-installed");

        // One mod changes a file that the update removed.
        let mods = game.join("FableExtMods");
        std::fs::create_dir_all(mods.join("sword_glow/patches")).unwrap();
        std::fs::write(
            mods.join("sword_glow/patches/glow.patch.json"),
            r#"{"schema_version":1,"target":"Media/Data/Swords.bxml","operations":[{"op":"set","path":"Items/Sword/@glow","value":5}]}"#,
        )
        .unwrap();
        g.click("Check mods after a game update");
        g.shot("game-fit");
    }

    /// What protects the player's files: interrupted restores, unsaved settings, old copies.
    fn capture_safety(look: Look) {
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let game = ready_game(&base.0, &[("night_sky", "Night Sky"), ("sword_glow", "Sword Glow")]);
        let mods = game.join("FableExtMods");
        let write = |rel: &str, bytes: &[u8]| {
            let path = mods.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        };
        // A restore that died after the old save was moved away.
        write("_fmm_restore-1/old/slot.fxcs", b"mine");
        write("_fmm_restore-1/new/slot.fxcs", b"backup");
        write("_save_backups/2026-12-20T18-30-00Z-before-restore.zip", b"copy");
        write(
            "_save_backups/.fmm-restore-1.jsonl",
            concat!(
                r#"{"step":"start","schema_version":1,"mod_data":true,"game_saves":null}"#, "\n",
                r#"{"step":"swap","safety":"2026-12-20T18-30-00Z-before-restore.zip","files":[{"area":"mod_data","path":"slot.fxcs","replaces":true,"size_bytes":6,"modified_ms":null}],"new_dirs":[]}"#, "\n",
            ).as_bytes(),
        );
        // Settings changed last time, and copies that were kept.
        write(
            "_runtime/fmm_unsaved_settings.json",
            br#"{"schema_version":1,"mods":{"night_sky":[{"section":null,"key":"damage_multiplier","value":{"int":3}}]}}"#,
        );
        for (n, size) in [(1, 300_000), (2, 90_000)] {
            let dir = format!("_kept_mods/2026-01-0{n}T00-00-00Z-1-0/big_forest");
            write(&format!("{dir}/manifest.json"), format!(r#"{{"schema_version":1,"mod_id":"big_forest","name":"Big Forest","version":"{n}.0.0"}}"#).as_bytes());
            write(&format!("{dir}/trees.dds"), &vec![0; size]);
        }
        for n in 1..=8 {
            write(&format!("_save_backups/2026-12-1{n}T18-30-00Z-Chapter-{n}.zip"), &vec![0; n * 1000]);
        }
        write("_backups/fmm-config-backup-2026-12-01T10-00-00Z.zip", b"settings");
        write("_backups/friends-2026-12-02T10-00-00Z.fmmpack.zip", &[0; 5000]);
        let in_use = std::fs::File::open(
            mods.join("_kept_mods/2026-01-02T00-00-00Z-1-0/big_forest/trees.dds"),
        )
        .unwrap();

        let mut g = open(&game, look);
        for _ in 0..500 {
            if g.h.query_by_label_contains("were put back").is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            g.h.step();
        }
        g.shot("restore-interrupted");
        g.click("Details…");
        g.shot("restore-interrupted-details");
        g.click("OK");
        g.shot("unsaved-settings");
        g.click("Settings");
        g.h.get_by_label("Review and clear…").scroll_to_me();
        g.h.run();
        g.shot("storage");
        g.click("Review and clear…");
        g.click("Choose older ones");
        g.click("Big Forest 2.0.0");
        g.shot("old-copies");
        g.h.get_by_label_contains(" to Recycle Bin (").click();
        g.h.run();
        g.shot("old-copies-refused");
        drop(in_use);
        g.click("Keep them");
        g.escape();
        g.click("Fix a problem");
        g.click("Change history");
        g.shot("history-dates");
    }

    /// What FableExt recorded the last time the game started.
    fn capture_last_session(look: Look) {
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let mods = [
            ("better_camera", "Better Camera"),
            ("big_forest", "Big Forest"),
            ("night_sky", "Night Sky"),
            ("old_roads", "Old Roads"),
            ("summer_blades", "Summer Blades"),
            ("winter_blades", "Winter Blades"),
            ("winter_blades_glow", "Winter Blades Glow"),
        ];
        let game = ready_game(&base.0, &mods);
        let mods_dir = game.join("FableExtMods");
        std::fs::write(mods_dir.join("_config/disabled_mods.toml"), "disabled = [\"old_roads\"]\n").unwrap();
        std::fs::create_dir_all(mods_dir.join("_runtime/logs")).unwrap();
        // A little ahead of the files above, so nothing counts as changed after it.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        let record = format!(
            r#"{{"schema":"fablex.last-boot/1","ts_unix":{},"safe_mode":"off",
            "loaded_mods":["better_camera","big_forest","night_sky","summer_blades"],
            "disabled_mods":{{"winter_blades":["FX-E209"],"winter_blades_glow":["FX-E102"]}},
            "disabled_reasons":{{"old_roads":"You switched this mod off",
            "winter_blades":"Mods 'summer_blades' and 'winter_blades' cannot be used together. 'summer_blades' loads first, so it stays on",
            "winter_blades_glow":"requires 'winter_blades', which was disabled"}}}}"#,
            now.as_secs() + 60
        );
        std::fs::write(mods_dir.join("_runtime/logs/last_boot.json"), record).unwrap();

        let mut g = open(&game, look);
        g.click("Mods");
        g.shot("last-session-mods");
        g.click("Winter Blades");
        g.shot("last-session-mod");
        g.escape();
        g.click("Fix a problem");
        g.shot("last-session-fix");
        g.click("See why");
        g.shot("last-session-dialog");
    }

    /// Screens that need a library made for them.
    fn capture_extras(look: Look) {
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let game = ready_game(&base.0, &[("night_sky", "Night Sky"), ("sword_glow", "Sword Glow")]);
        let sky = game.join("FableExtMods/night_sky");
        std::fs::write(sky.join("config.defaults.toml"), SKY_SETTINGS).unwrap();
        std::fs::write(sky.join("config.ui.toml"), SKY_MENU).unwrap();
        let mut g = open(&game, look);
        g.h.state_mut().set_whats_new(Some(0), |_| {});
        g.h.run();
        g.shot("whats-new");
        g.click("Got it");
        g.click("More for night_sky");
        g.click("Show details");
        g.click("Mod settings");
        g.click("More Number of stars");
        g.shot("settings-own-names");

        // The setup check: all well, then several things wrong at once.
        g.click("Fix a problem");
        g.click("Check my setup");
        g.wait_for("Looks good");
        g.shot("check-good");
        let mods = game.join("FableExtMods");
        std::fs::create_dir_all(mods.join("download/lost_mod")).unwrap();
        std::fs::write(
            mods.join("download/lost_mod/manifest.json"),
            r#"{"schema_version":1,"mod_id":"lost_mod","name":"Lost mod","version":"1.0.0"}"#,
        )
        .unwrap();
        std::fs::write(
            mods.join("sword_glow/manifest.json"),
            r#"{"schema_version":1,"mod_id":"sword_glow","name":"Sword Glow","version":"1.0.0","dependencies":{"glow_lib":"*"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(mods.join("_runtime/crash_reports")).unwrap();
        std::fs::write(mods.join("_runtime/crash_reports/crash_report_1.zip"), b"x").unwrap();
        g.click("Check again");
        g.wait_for("Some mods will not work.");
        g.shot("check-problems");
        capture_modpack(&base.0.join("pack"), look);
    }

    /// Whole visits from start to end, with the mouse or the keyboard only.
    fn capture_walkthrough(look: Look) {
        use egui::Key;
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);

        // Someone who has no game yet.
        let base = Scratch::new();
        let mut app = manager(&base);
        app.set_update_backend(Arc::new(Unasked));
        let mut g = Gallery::new(app, look);
        g.point("No thanks");
        g.point("Open practice library");
        g.point("Mods");
        g.point("Muscle Morph (");
        g.shot("walk-new-1-switch");
        g.point("Undo");
        g.point("Loadouts");
        g.point("Loadout name");
        g.h.event(egui::Event::Text("Evening".to_owned()));
        g.h.run();
        g.point("Save loadout");
        g.shot("walk-new-2-loadout");
        g.point("Fix a problem");
        g.point("Check my setup");
        g.wait_for("Check again");
        g.shot("walk-new-3-check");
        g.point("Leave practice");
        g.shot("walk-new-4-left");

        // The keyboard alone.
        let mut g = Gallery::new(manager(&base), look);
        g.tab_to("Open practice library");
        g.keys(&[Key::Enter]);
        g.keys(&[Key::ArrowDown, Key::ArrowDown, Key::Space]);
        g.shot("walk-keys-1-switched");
        g.keys(&[Key::Enter]);
        g.tab_to("Mod settings");
        g.keys(&[Key::Enter]);
        g.shot("walk-keys-2-details");
        g.tab_to("Loadouts");
        g.keys(&[Key::Enter]);
        g.tab_to("Loadout name");
        g.h.event(egui::Event::Text("By keyboard".to_owned()));
        g.h.run();
        g.tab_to("Save loadout");
        g.keys(&[Key::Space]);
        g.tab_to("Preview By keyboard");
        g.keys(&[Key::Enter]);
        g.shot("walk-keys-3-loadout");

        // Many mods and a crash: from the notice to the mod that crashes.
        let ids: Vec<(String, String)> =
            (0..200).map(|i| (format!("mod_{i:03}"), format!("Albion Tweak {i:03}"))).collect();
        let ids: Vec<(&str, &str)> = ids.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let game = ready_game(&base.0.join("many"), &ids);
        let mods = game.join("FableExtMods");
        std::fs::create_dir_all(mods.join("_runtime/logs")).unwrap();
        std::fs::write(
            mods.join("_runtime/logs/fablex.jsonl"),
            r#"{"timestamp":"2027-02-20T19:04:12Z","level":"error","mod_id":"mod_042","code":"FX-E401","message":"script stopped"}"#,
        )
        .unwrap();
        let mut g = open(&game, look);
        g.point("Open logs");
        g.shot("walk-crash-1-logs");
        g.point("Find a crashing mod");
        g.shot("walk-crash-2-start");
        g.point("Start");
        // The bar and the mark in the sidebar say it on the other pages.
        g.point("It crashed");
        g.point("Mods");
        if g.h.query_by_label("Dismiss").is_some() {
            g.point("Dismiss");
        }
        g.shot("walk-crash-2b-mods");
        g.point("Open crash finder");
        for _ in 0..12 {
            if g.h.query_by_label("It crashed").is_none() {
                break;
            }
            let bad_is_on = !fablex_install::load_mods_state(&mods).0.off.contains("mod_137");
            g.point(if bad_is_on { "It crashed" } else { "It worked" });
        }
        g.shot("walk-crash-3-found");

        // Someone who just updated the manager and has old copies.
        let game = ready_game(&base.0.join("updated"), &[("night_sky", "Night Sky")]);
        let mut g = open(&game, look);
        g.h.state_mut().set_whats_new(Some(0), |_| {});
        g.h.run();
        g.point("Got it");
        g.shot("walk-updated-1-home");
        g.point("Settings");
        g.shot("walk-updated-2-settings");
    }

    /// A friend's modpack: new mods, another version, missing ones, and one with a program in it.
    fn capture_modpack(base: &Path, look: Look) {
        let theirs = ready_game(&base.join("friend"), &[
            ("night_sky", "Night Sky"),
            ("sword_glow", "Sword Glow"),
            ("wild_rivers", "Wild Rivers"),
            ("old_roads", "Old Roads"),
            ("camera_tool", "Camera Tool"),
        ]);
        let theirs = theirs.join("FableExtMods");
        let manifest = |id: &str, name: &str, version: &str| {
            format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"{name}","version":"{version}"}}"#)
        };
        std::fs::write(theirs.join("night_sky/manifest.json"), manifest("night_sky", "Night Sky", "1.4.0")).unwrap();
        // Mods with a program in them are left out of a pack, so these are missing.
        for id in ["old_roads", "camera_tool"] {
            std::fs::write(theirs.join(id).join("tool.dll"), b"MZ").unwrap();
        }
        let link = fablex_install::SourceUrl::parse("https://www.example.com/mods/old-roads").ok();
        let mut marker = fablex_install::InstallMarker::new("old_roads", "old_roads.zip", "0");
        marker.source_url = link;
        fablex_install::write_install_marker(&theirs.join("old_roads"), &marker).unwrap();
        std::fs::write(theirs.join("_config/night_sky.toml"), "stars = 9000\n").unwrap();
        let pack = fablex_install::export_portable_modpack_zip(&theirs, "Moonlit Albion", true, true).unwrap();

        let game = ready_game(&base.join("mine"), &[("night_sky", "Night Sky"), ("own_mod", "My Own Mod")]);
        let sky = game.join("FableExtMods/night_sky");
        let marker = fablex_install::InstallMarker::new("night_sky", "night_sky.zip", "0");
        fablex_install::write_install_marker(&sky, &marker).unwrap();
        let mut g = open(&game, look);
        g.h.state_mut().queue_install_path(pack);
        g.wait_for("Open this modpack?");
        g.shot("modpack-preview");
        g.click("Open link…");
        g.shot("modpack-link");
        g.click("Don't open");
        g.click("Replace mine with the versions in the pack");
        g.shot("modpack-replace");
        g.click("Replace mine with the versions in the pack");
        g.click("Install 2 mods and add loadout");
        g.wait_for("Preview: Moonlit Albion");
        g.shot("modpack-added");
        let bad = base.join("half.fmmpack.zip");
        std::fs::write(&bad, b"PK").unwrap();
        g.h.state_mut().queue_install_path(bad);
        g.h.run();
        g.shot("modpack-damaged");

        // Moving to another PC: the whole setup, also the mod with a program in it.
        let backup = fablex_install::export_setup_backup(&theirs).unwrap().path;
        let new = ready_game(&base.join("new"), &[]);
        let mut g = open(&new, look);
        g.click("Settings");
        g.h.get_by_label("Back up my whole setup").scroll_to_me();
        g.h.run();
        g.shot("setup-backup");
        g.h.state_mut().queue_install_path(backup);
        g.wait_for("Restore this backup?");
        g.shot("setup-restore");
    }

    const SKY_SETTINGS: &str = "stars = 400\nshooting_stars = true\nmoon_size = 1.25\n\
        [sky_colors]\nstyle = \"deep\"\n# Shown when the sky changes.\ngreeting_text = \"Good night\"\n";
    const SKY_MENU: &str = r#"schema_version = 1
[[pages]]
id = "sky"
label = "Sky"
[[pages.sections]]
id = "stars"
label = "Stars"
[[pages.sections.settings]]
key = "stars"
type = "int"
label = "Number of stars"
tooltip = "More stars can cost some speed."
min = 0
max = 1000
step = 50
[[pages.sections.settings]]
key = "sky_colors.style"
type = "enum"
label = "Style"
options = [{ value = "deep", label = "Deep blue" }, { value = "aurora", label = "Northern lights" }]
"#;

    /// Downloads, the Nexus Mods account and newer versions, against the stand-in for the sites.
    fn capture_online(look: Look) {
        use fablex_mods_app::online::link_handler::{LinkHandler, LinkRegistry, MemoryRegistry, RegistryText};
        use fablex_mods_app::online::mock::{MockSites, Trouble, GOOD_KEY};
        use fablex_mods_app::online::{nxm::NxmLink, secrets::MemorySecret, NexusConfig};
        use fablex_mods_app::OnlineSetup;

        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let game = ready_game(&base.0, &[("night_sky", "Night Sky"), ("better_camera", "Better Camera")]);
        let zip = |id: &str, version: &str| {
            let path = base.0.join("a.zip");
            let text = format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"Better Boots","version":"{version}"}}"#);
            fablex_install::write_zip_entries(&path, &[(format!("{id}/manifest.json"), text.into_bytes())]).unwrap();
            std::fs::read(path).unwrap()
        };
        let sites = MockSites::new();
        sites.state().premium = true;
        sites.add_file(12, 345, "1.0", &zip("boots", "1.0.0"));
        sites.state().release = vec![
            ("roads.zip".to_owned(), zip("roads", "1.0.0")),
            ("roads-high-resolution.zip".to_owned(), zip("roads", "1.0.0")),
        ];
        let mut registry = MemoryRegistry::default();
        let command = RegistryText { text: r#""C:\Vortex\Vortex.exe" "-d" "%1""#.to_owned(), expand: false };
        registry.write(r"Software\Classes\nxm\shell\open\command", "", &command).unwrap();
        let online = |nexus: NexusConfig| OnlineSetup {
            web: Arc::new(sites.clone()),
            nexus,
            secrets: Arc::new(MemorySecret::default()),
            links: Some(LinkHandler::new(Box::new(registry.clone()), base.0.join("fable-mod-manager.exe"), &base.0)),
        };

        // As it is released: GitHub only.
        let mut g = open(&game, look);
        g.h.state_mut().set_online(online(NexusConfig::released()));
        g.click("Add mod");
        g.click("Downloads");
        g.shot("online-downloads-released");
        g.click("Settings");
        g.shot("online-settings-released");

        g.h.state_mut().set_online(online(NexusConfig::for_testers(Some("fable".to_owned()))));
        g.h.run();
        g.h.get_by_label("Personal API key").scroll_to_me();
        g.h.run();
        g.shot("online-signed-out");
        let field = g.h.get_by_role_and_label(egui::accesskit::Role::PasswordInput, "Personal API key");
        field.focus();
        field.type_text(GOOD_KEY);
        g.h.run();
        g.h.get_by_label("Sign in with key").click();
        g.wait_for("Signed in as Tester (Premium).");
        g.shot("online-signed-in");
        g.click("Dismiss");
        g.click("Open Mod Manager Download links here");
        g.shot("online-take-links");
        g.click("Keep Vortex");

        // The queue, with one download in each state that can last.
        let paste = |g: &mut Gallery, link: &str| {
            g.click("Add mod");
            g.click("Downloads");
            let field = g.h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Link");
            field.focus();
            field.type_text(link);
            g.h.run();
            g.h.get_by_label("Download").click();
            g.h.run_steps(3);
        };
        paste(&mut g, "nxm://fable/mods/12/files/345");
        g.wait_for("Install…");
        g.shot("online-ready");
        g.click("Home");
        g.shot("online-ready-notice");
        paste(&mut g, "https://github.com/me/roads");
        g.wait_for("This release has several files. Which one do you want?");
        sites.state().trouble = Trouble::BreaksOff;
        sites.add_file(13, 1, "2.0", &zip("lamps", "2.0.0"));
        paste(&mut g, "nxm://fable/mods/13/files/1");
        g.wait_for("Try again");
        g.h.state_mut().open_outside_link(NxmLink::parse("nxm://fable/mods/14/files/1"));
        g.h.run();
        g.shot("online-queue");
        sites.state().trouble = Trouble::None;

        // The usual install window, with the link filled in.
        g.click("Later");
        g.click("Add mod");
        g.click("Downloads");
        g.click("Install…");
        g.wait_for("Install");
        g.shot("online-install");
        g.click("Install");
        g.wait_for("Dismiss");
        g.click("Dismiss");

        // A newer version of it.
        sites.add_file(12, 400, "1.1", &zip("boots", "1.1.0"));
        sites.state().updates.push((345, 400));
        g.click("Settings");
        g.click("Updates");
        g.h.get_by_label("Check mods for updates").scroll_to_me();
        g.h.run();
        g.shot("online-updates");
        g.h.get_by_label("Check mods for updates").click();
        g.wait_for("Download 1.1");
        g.h.get_by_label("Download 1.1").scroll_to_me();
        g.h.run();
        g.shot("online-updates-found");

        // Nexus Mods wants no more requests for a while.
        sites.state().trouble = Trouble::Limited;
        paste(&mut g, "nxm://fable/mods/15/files/1");
        for _ in 0..50 {
            g.h.step();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        g.h.run();
        g.h.get_all_by_label("Cancel download").last().unwrap().scroll_to_me();
        g.h.run();
        g.shot("online-queue-end");
    }

    /// A mod that offers options, as `fablex pack` makes it.
    fn capture_options(look: Look) {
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
name = "Parchment"
type = "Recommended"
description = "Dark letters on old paper, like the quest book."
image = "picture.png"
[[steps.groups.options]]
name = "Slate"
description = "Bright letters on dark stone. Easier to read at night."
flags = { theme = "slate" }
[[steps.groups]]
name = "Extras"
type = "SelectAny"
[[steps.groups.options]]
name = "Compass"
type = "Recommended"
description = "Shows the way to your quest at the top of the screen."
[[steps.groups.options]]
name = "Controller icons"
type = "CouldBeUsable"
[[steps.groups.options]]
name = "Core files"
type = "Required"
[[steps]]
name = "Bounties"
[[steps.groups]]
name = "Guild bounty rewards"
type = "SelectAtLeastOne"
[[steps.groups.options]]
name = "Higher rewards"
description = "Raises guild bounty rewards."
[[steps.groups.options]]
name = "More bounties"
"#;
        let _turn = GRAPHICS.lock().unwrap_or_else(PoisonError::into_inner);
        let base = Scratch::new();
        let source = base.0.join("hud");
        std::fs::create_dir_all(&source).unwrap();
        let manifest = r#"{"schema_version":1,"mod_id":"guild_hud","name":"Guild HUD","version":"1.2.0"}"#;
        let picture = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/assets/mods-page.png")).unwrap();
        std::fs::write(source.join("manifest.json"), manifest).unwrap();
        std::fs::write(source.join("picture.png"), picture).unwrap();
        std::fs::write(source.join("fomod.toml"), SPEC).unwrap();
        let zip = base.0.join("guild_hud.zip");
        let _exit_code = fablex_cli::commands::pack::execute(&fablex_cli::cli::PackArgs {
            mod_dir: source,
            out: Some(zip.clone()),
            fomod: false,
            json: false,
        })
        .unwrap();

        let game = ready_game(&base.0, &[("night_sky", "Night Sky")]);
        let mut g = open(&game, look);
        g.h.state_mut().queue_install_path(zip);
        g.wait_for("Pick your options");
        g.shot("options-first");
        g.h.get_by_label("Core files").scroll_to_me();
        g.h.run();
        g.shot("options-more");
        g.click("Next");
        g.click("Higher rewards");
        g.shot("options-unanswered");
        g.click("More bounties");
        g.click("Continue");
        g.wait_for("Install this mod?");
        g.shot("options-question");
    }

    /// One test per theme for each window size and zoom.
    macro_rules! gallery {
        ($($name:ident: $size:expr, $zoom:expr;)*) => {$(
            mod $name {
                use super::*;

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_sample_gallery_dark() {
                    capture(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_sample_gallery_light() {
                    capture(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_large_library_dark() {
                    capture_large_library(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_large_library_light() {
                    capture_large_library(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_safety_dark() {
                    capture_safety(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_safety_light() {
                    capture_safety(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_game_update_dark() {
                    capture_game_update(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_last_session_dark() {
                    capture_last_session(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_game_update_light() {
                    capture_game_update(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_last_session_light() {
                    capture_last_session(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_extras_dark() {
                    capture_extras(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_extras_light() {
                    capture_extras(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_options_dark() {
                    capture_options(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_options_light() {
                    capture_options(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_online_dark() {
                    capture_online(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_online_light() {
                    capture_online(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_walkthrough_dark() {
                    capture_walkthrough(Look { size: $size, zoom: $zoom, mode: ThemeMode::Dark });
                }

                #[test]
                #[ignore = "explicit offscreen developer preview, requires a graphics adapter"]
                fn capture_walkthrough_light() {
                    capture_walkthrough(Look { size: $size, zoom: $zoom, mode: ThemeMode::Light });
                }
            }
        )*};
    }

    gallery! {
        small: (640, 400), 1.0;
        normal: (1024, 680), 1.0;
        wide: (1280, 800), 1.0;
        full_hd: (1920, 1080), 1.0;
        small_150: (640, 400), 1.5;
        normal_150: (1024, 680), 1.5;
        wide_150: (1280, 800), 1.5;
        full_hd_150: (1920, 1080), 1.5;
    }
}
