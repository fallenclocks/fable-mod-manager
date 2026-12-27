//! Accessibility-tree (`egui_kittest`) UI tests and no-network dependency guard for
//! `FableExt Mods.exe` (`#287`).

#![cfg(windows)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use fablex_install::{
    commit_install, decode_loadout_code, load_mods_state, prepare_install,
    read_install_marker, save_loadout, set_source_url, ArchiveLimits, CommitOptions, SourceUrl,
};
use fablex_mods_app::discovery::{DiscoveredInstall, InstallState, Store};
use fablex_mods_app::ipc::{try_send_paths, IpcServer};
use fablex_mods_app::launcher::{is_vanilla_bypassed, prepare_launch_mode, LaunchMode};
use fablex_mods_app::{
    install_windows_fonts, vanilla_restore, AccentColor, AppPlatform, GameFinder, ModsApp, ThemeMode, UiScale,
    ViewDensity,
};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Debug, Default)]
struct MockPlatform {
    next_archive: Option<PathBuf>,
    next_folder: Option<PathBuf>,
    next_save_folder: Option<PathBuf>,
    discovered: Vec<DiscoveredInstall>,
    opened_paths: Arc<Mutex<Vec<PathBuf>>>,
    opened_addresses: Arc<Mutex<Vec<String>>>,
    launches: Arc<Mutex<Vec<(PathBuf, LaunchMode, bool)>>>,
}

impl AppPlatform for MockPlatform {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        self.next_archive.take()
    }

    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        self.next_folder.take()
    }

    fn pick_save_folder(&mut self, _title: &str) -> Option<PathBuf> {
        self.next_save_folder.take()
    }

    fn open_local_path(&mut self, path: &Path) -> Result<(), String> {
        self.opened_paths.lock().unwrap().push(path.to_path_buf());
        Ok(())
    }

    fn open_web_address(&mut self, url: &SourceUrl) -> Result<(), String> {
        self.opened_addresses.lock().unwrap().push(url.to_string());
        Ok(())
    }

    fn launch_game(
        &mut self,
        game_dir: &Path,
        mode: LaunchMode,
        use_steam: bool,
        _extra_args: &[String],
    ) -> Result<(), String> {
        prepare_launch_mode(game_dir, mode).map_err(|e| e.to_string())?;
        self.launches
            .lock()
            .unwrap()
            .push((game_dir.to_path_buf(), mode, use_steam));
        Ok(())
    }

    fn game_finder(&self) -> GameFinder {
        let found = self.discovered.clone();
        Arc::new(move || found.clone())
    }
}

fn sample_manifest(mod_id: &str, name: &str, version: &str) -> String {
    format!(
        r#"{{
  "schema_version": 1,
  "mod_id": "{mod_id}",
  "name": "{name}",
  "version": "{version}",
  "author": "Test Author"
}}"#
    )
}

fn build_mod_zip(path: &Path, mod_id: &str, name: &str, version: &str) {
    let file = File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(format!("{mod_id}/manifest.json"), opts)
        .unwrap();
    zip.write_all(sample_manifest(mod_id, name, version).as_bytes())
        .unwrap();
    zip.finish().unwrap();
}

fn make_harness(game_dir: PathBuf, platform: MockPlatform) -> Harness<'static, ModsApp> {
    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(platform));
    app.set_auto_refresh(false);
    // The comfortable rows show every row action as its own button.
    app.set_view_density(ViewDensity::Comfortable);
    Harness::builder()
        .with_size(egui::Vec2::new(960.0, 620.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app)
}

/// The files of an installed FableExt that the app looks for. They are stand-ins.
fn put_fableext(game_dir: &Path) {
    let bin = game_dir.join("FableExtMods/_bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("fablex_core.dll"), b"MZ core").unwrap();
    fs::write(game_dir.join("version.dll"), b"MZ FABLEX_PROXY_BOOT").unwrap();
}

fn click(h: &mut Harness<'_, ModsApp>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

/// Opens a page listed under **Fix a problem**.
fn open_fix(h: &mut Harness<'_, ModsApp>, title: &str) {
    click(h, "Fix a problem");
    click(h, title);
}

/// Picks an entry of the **Add mod** menu.
fn add_mod(h: &mut Harness<'_, ModsApp>, entry: &str) {
    click(h, "Add mod");
    click(h, entry);
}

#[test]
fn mod_list_switch_unmanaged_guard_and_confirm_install_via_accessibility_tree() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    // 1. Install one managed mod via fablex-install.
    let alpha_zip = tmp.path().join("alpha.zip");
    build_mod_zip(&alpha_zip, "mod_alpha", "Alpha Mod", "1.0.0");
    let plan = prepare_install(&mods_dir, &alpha_zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();

    // 2. Place one unmanaged (hand-copied) mod without `.fablex-install.json`.
    let manual_dir = mods_dir.join("manual_mod");
    fs::create_dir_all(&manual_dir).unwrap();
    fs::write(
        manual_dir.join("manifest.json"),
        sample_manifest("manual_mod", "Manual Mod", "1.0.0"),
    )
    .unwrap();

    // 3. Prepare a second zip to install through the UI confirm flow.
    let beta_zip = tmp.path().join("beta.zip");
    build_mod_zip(&beta_zip, "mod_beta", "Beta Mod", "2.0.0");

    let platform = MockPlatform {
        next_archive: Some(beta_zip),
        ..Default::default()
    };

    let mut harness = make_harness(game_dir.clone(), platform);
    harness.run();

    // Both mods appear in the accessibility tree by name.
    let alpha_switch = harness.get_by_label("Alpha Mod (mod_alpha)");
    assert!(!alpha_switch.accesskit_node().is_disabled());
    let _manual_switch = harness.get_by_label("Manual Mod (manual_mod)");

    // Managed mod's Remove button is enabled; unmanaged mod's Remove button is DISABLED.
    let alpha_remove = harness.get_by_label("Remove mod_alpha");
    assert!(!alpha_remove.accesskit_node().is_disabled());
    let manual_remove = harness.get_by_label("Remove manual_mod");
    assert!(
        manual_remove.accesskit_node().is_disabled(),
        "unmanaged mod without .fablex-install.json must not be removable"
    );

    // Click Alpha Mod switch -> lists `mod_alpha` in `_config/disabled_mods.toml`.
    harness.get_by_label("Alpha Mod (mod_alpha)").click();
    harness.run();
    let (state, warn) = load_mods_state(&mods_dir);
    assert!(warn.is_none());
    assert!(
        state.off.contains("mod_alpha"),
        "clicking switch must persist mod_alpha to off list"
    );

    // Install flow: Add mod -> zip -> confirm dialog opens -> NOT installed yet!
    add_mod(&mut harness, "From a file…");
    assert!(
        !mods_dir.join("mod_beta").exists(),
        "mod_beta must not be installed before clicking Install"
    );
    let confirm_btn = harness.get_by_label("Install");
    assert!(!confirm_btn.accesskit_node().is_disabled());

    // Install -> mod_beta is installed and appears in the list!
    harness.get_by_label("Install").click();
    harness.run();
    assert!(
        mods_dir.join("mod_beta/manifest.json").is_file(),
        "mod_beta must be installed after confirming"
    );
    let _beta_switch = harness.get_by_label("Beta Mod (mod_beta)");
}

/// Installs a mod whose folder is a link. Such a folder is never recycled, which reaches the long
/// "old copy kept" messages without injection.
#[cfg(windows)]
fn install_linked_mod(tmp: &TempDir, mods_dir: &Path, id: &str, name: &str) {
    let zip = tmp.path().join(format!("{id}.zip"));
    build_mod_zip(&zip, id, name, "1.0.0");
    let plan = prepare_install(mods_dir, &zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();
    let real = tmp.path().join(id);
    fs::rename(mods_dir.join(id), &real).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([&mods_dir.join(id), &real])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(windows)]
#[test]
fn update_and_removal_say_where_an_old_copy_that_was_not_recycled_is() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    for (id, name) in [("mod_alpha", "Alpha Mod"), ("mod_beta", "Beta Mod")] {
        install_linked_mod(&tmp, &mods_dir, id, name);
    }
    let alpha_v2 = tmp.path().join("alpha2.zip");
    build_mod_zip(&alpha_v2, "mod_alpha", "Alpha Mod", "2.0.0");

    let platform = MockPlatform {
        next_archive: Some(alpha_v2),
        ..Default::default()
    };
    let mut harness = make_harness(game_dir, platform);
    harness.run();

    click(&mut harness, "Mods");
    click(&mut harness, "Remove mod_beta");
    harness.get_by_label("Move to Recycle Bin").click();
    harness.run();
    harness.get_by_label_contains("Removed 'mod_beta'. The old copy of 'mod_beta' could not go to the Recycle Bin, so it was kept at");
    assert!(!mods_dir.join("mod_beta").exists());

    add_mod(&mut harness, "From a file…");
    click(&mut harness, "Install");
    harness.get_by_label_contains("Alpha Mod updated v1.0.0 -> v2.0.0. The old copy of 'mod_alpha' could not go to the Recycle Bin, so it was kept at");

    for id in ["mod_alpha", "mod_beta"] {
        assert!(tmp.path().join(id).join("manifest.json").is_file(), "{id}");
        assert!(fs::read_dir(mods_dir.join("_kept_mods"))
            .unwrap()
            .any(|e| e.unwrap().path().join(id).join("manifest.json").is_file()));
    }
}

fn check_running_game_banner(loaded_file: &str) {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let alpha_zip = tmp.path().join("alpha.zip");
    build_mod_zip(&alpha_zip, "mod_alpha", "Alpha Mod", "1.0.0");
    let plan = prepare_install(&mods_dir, &alpha_zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();

    // Hold the file without write sharing, as Windows does for a loaded DLL or EXE.
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_SHARE_READ: u32 = 1;
    let dll = game_dir.join(loaded_file);
    fs::create_dir_all(dll.parent().unwrap()).unwrap();
    fs::write(&dll, b"MZ").unwrap();
    let _game = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&dll)
        .unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    // Banner text is present in the accessibility tree.
    let _banner = harness.get_by_label_contains("The game is running.");

    // Install and Remove buttons are disabled while the lock is held.
    assert!(harness
        .get_by_label("Add mod")
        .accesskit_node()
        .is_disabled());
    assert!(harness
        .get_by_label("Remove mod_alpha")
        .accesskit_node()
        .is_disabled());

    // Switches STILL work while the game is running!
    let switch = harness.get_by_label("Alpha Mod (mod_alpha)");
    assert!(!switch.accesskit_node().is_disabled());
    switch.click();
    harness.run();
    let (state, _) = load_mods_state(&mods_dir);
    assert!(state.off.contains("mod_alpha"));
}

#[test]
fn running_game_banner_disables_install_and_remove_while_keeping_switches_enabled() {
    check_running_game_banner("FableExtMods/_bin/fablex_core.dll");
}

#[test]
fn a_game_started_without_fableext_shows_the_same_banner() {
    check_running_game_banner("Fable.exe");
}

#[test]
fn no_http_or_tls_dependencies_in_fablex_mods_app() {
    let output = std::process::Command::new("cargo")
        .args(["tree", "-p", "fablex-mods-app", "--edges", "normal"])
        .output()
        .expect("run cargo tree");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8_lossy(&output.stdout);
    let forbidden = [
        "reqwest",
        "ureq",
        "hyper",
        "rustls",
        "native-tls",
        "openssl",
        "winhttp",
        "curl",
        "surf",
        "isahc",
        "attohttpc",
    ];
    for crate_name in forbidden {
        let needle = format!("{crate_name} v");
        assert!(
            !tree.contains(&needle),
            "fablex-mods-app must never pull network/HTTP/TLS crate '{crate_name}'"
        );
    }
}

#[test]
fn vanilla_onboarding_bootstrap_and_play_modded_vanilla_flow() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("FableVanilla");
    fs::create_dir_all(&game_dir).unwrap();
    fs::write(game_dir.join("Fable.exe"), b"MZ").unwrap();

    let launches = Arc::new(Mutex::new(Vec::new()));
    let platform = MockPlatform {
        discovered: vec![DiscoveredInstall {
            path: game_dir.clone(),
            store: Store::Steam,
            state: InstallState::Vanilla,
        }],
        launches: Arc::clone(&launches),
        ..Default::default()
    };

    let mut app = ModsApp::new(None, Vec::new(), Box::new(platform));
    app.set_auto_refresh(false);
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();

    // Welcome screen surfaces auto-discovered Steam Vanilla install.
    harness.get_by_label("Set up mods (0 of 4 done)");
    click(&mut harness, "Use the Steam copy");

    // Step two is next. Playing with mods and adding mods wait for it; the plain game works.
    harness.get_by_label("Set up mods (1 of 4 done)");
    assert!(harness
        .get_by_label("Play with mods")
        .accesskit_node()
        .is_disabled());
    assert!(harness
        .get_by_label("Add mod")
        .accesskit_node()
        .is_disabled());
    assert!(!harness
        .get_by_label("Play without mods")
        .accesskit_node()
        .is_disabled());

    // The step opens the FableExt window. Another mod's version.dll does not count as FableExt.
    fs::write(game_dir.join("version.dll"), b"MZ camera mod").unwrap();
    click(&mut harness, "Refresh");
    harness.get_by_label("Set up mods (1 of 4 done)");
    harness.get_by_label_contains("Another mod's version.dll is in the game folder.");
    click(&mut harness, "Install FableExt…");
    harness.get_by_label("FableExt setup");
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("FableExt setup").is_none());

    // With FableExt in place, one click creates the other folders. Then both ways to play work.
    put_fableext(&game_dir);
    click(&mut harness, "Refresh");
    click(&mut harness, "Create them");
    assert!(game_dir.join("FableExtMods/_runtime/logs").is_dir());
    harness.get_by_label("Set up mods (2 of 4 done)");
    assert!(!harness
        .get_by_label("Play with mods")
        .accesskit_node()
        .is_disabled());
    assert!(!harness
        .get_by_label("Add mod")
        .accesskit_node()
        .is_disabled());

    // Play Vanilla parks version.dll -> version.dll.fmm-disabled and surfaces restore button.
    harness.get_by_label("Play without mods").click();
    harness.run();
    assert!(is_vanilla_bypassed(&game_dir));
    click(&mut harness, "Dismiss");
    harness.get_by_label_contains("Mods are off because the game was last started without them");

    // Turn mods back on and play with them.
    harness.get_by_label("Turn mods back on").click();
    harness.run();
    assert!(!is_vanilla_bypassed(&game_dir));

    // Right after a start, another one is ignored.
    std::thread::sleep(std::time::Duration::from_millis(5100));
    harness.get_by_label("Play with mods").click();
    harness.run();
    let recorded = launches.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].1, LaunchMode::Vanilla);
    assert_eq!(recorded[1].1, LaunchMode::Modded);
}

#[test]
fn in_app_log_viewer_parses_filters_and_opens_raw_log() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let logs_dir = game_dir.join("FableExtMods/_runtime/logs");
    fs::create_dir_all(&logs_dir).unwrap();
    let jsonl_path = logs_dir.join("fablex.jsonl");
    fs::write(
        &jsonl_path,
        concat!(
            r#"{"ts":"10:00:01","level":"info","message":"Runtime initialized"}"#,
            "\n",
            r#"{"ts":"10:00:02","level":"warn","mod_id":"mod_beta","message":"Slow script tick"}"#,
            "\n",
            r#"{"ts":"10:00:03","level":"error","mod_id":"mod_alpha","code":"FX-E012","message":"Missing init.lua"}"#,
            "\n"
        ),
    )
    .unwrap();

    let opened = Arc::new(Mutex::new(Vec::new()));
    let platform = MockPlatform {
        opened_paths: Arc::clone(&opened),
        ..Default::default()
    };

    let mut harness = make_harness(game_dir, platform);
    harness.run();

    open_fix(&mut harness, "Game logs");
    harness.get_by_label("Showing 3 of 3 recent entries");
    harness.get_by_label("Runtime initialized");
    harness.get_by_label("Missing init.lua");

    // Filter to ERROR level only.
    harness.get_by_label("Errors").click();
    harness.run();
    harness.get_by_label("Showing 1 of 3 recent entries");
    assert!(harness.query_by_label("Runtime initialized").is_none());
    harness.get_by_label("Missing init.lua");

    // Click mod badge to filter by mod_id and open raw log file.
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "mod_alpha")
        .click();
    harness.run();
    harness.get_by_label("Only mod_alpha");
    harness.get_by_label("Open log file").click();
    harness.run();
    assert_eq!(opened.lock().unwrap().as_slice(), &[jsonl_path]);

    harness.get_by_label("‹ Back to Fix a problem").click();
    harness.run();
    assert!(harness.query_by_label("Open log file").is_none());
}

#[test]
fn ipc_server_polling_queues_forwarded_archive_into_confirm_modal() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let ipc_dir = tmp.path().join("ipc_state");
    let server = IpcServer::start(ipc_dir.clone()).unwrap();

    let beta_zip = tmp.path().join("beta.zip");
    build_mod_zip(&beta_zip, "mod_beta", "Beta Mod", "2.0.0");

    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    app.set_ipc_server(server);

    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(960.0, 620.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();
    assert!(harness.query_by_label("Install").is_none());

    // Simulate a second process forwarding `beta.zip` to the running window over IPC.
    assert!(try_send_paths(&ipc_dir, &[beta_zip]).unwrap());
    harness.run();

    // Confirm modal opens automatically; confirming installs the mod.
    harness.get_by_label("Install").click();
    harness.run();
    assert!(mods_dir.join("mod_beta/manifest.json").is_file());
    click(&mut harness, "Mods");
    harness.get_by_label("Beta Mod (mod_beta)");
}

#[test]
fn updates_page_compares_a_version_and_checks_a_downloaded_file() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    fs::create_dir_all(game_dir.join("FableExtMods")).unwrap();

    let pkg_path = tmp.path().join("update.bin");
    let manifest_path = tmp.path().join("update.sha256");
    fs::write(&pkg_path, b"abc").unwrap();
    fs::write(
        &manifest_path,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  update.bin\n",
    )
    .unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    click(&mut harness, "Settings");
    click(&mut harness, "Updates");
    assert!(harness.query_by_label("Check file").is_none());
    click(&mut harness, "Advanced");

    let role = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(role, "Version")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Version")
        .type_text("0.2.0");
    harness.run();
    harness.get_by_label_contains("Update available");

    harness
        .get_by_role_and_label(role, "Downloaded file")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Downloaded file")
        .type_text(&pkg_path.display().to_string());
    harness.run();

    harness
        .get_by_role_and_label(role, "Checksum file")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Checksum file")
        .type_text(&manifest_path.display().to_string());
    harness.run();

    click(&mut harness, "Read checksum");
    click(&mut harness, "Check file");
    harness.get_by_label_contains("The file matches the checksum");

    assert!(harness.query_by_label_contains("Replace").is_none());
}

#[test]
fn master_detail_visual_toml_config_editor_saves_and_resets_overrides() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let mod_dir = mods_dir.join("mod_cfg");
    fs::create_dir_all(&mod_dir).unwrap();
    fs::write(
        mod_dir.join("manifest.json"),
        sample_manifest("mod_cfg", "Configurable Mod", "1.0.0"),
    )
    .unwrap();
    fs::write(
        mod_dir.join("config.defaults.toml"),
        "# Toggle god mode\ngod_mode = true\npotions = 3\n",
    )
    .unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    harness.get_by_label("Inspect mod_cfg").click();
    harness.run();
    click(&mut harness, "Mod settings");

    // Toggle god_mode off and save.
    harness.get_by_label("God mode").click();
    harness.run();
    harness.get_by_label("Save settings").click();
    harness.run();

    let saved = fs::read_to_string(mods_dir.join("_config/mod_cfg.toml")).unwrap();
    assert!(saved.contains("god_mode = false"), "{saved}");

    // Reset back to default and save.
    harness.get_by_label("Reset all to defaults").click();
    harness.run();
    harness.get_by_label("Save settings").click();
    harness.run();
    let reset = fs::read_to_string(mods_dir.join("_config/mod_cfg.toml")).unwrap();
    assert!(reset.contains("god_mode = true"), "{reset}");
}

#[test]
fn per_file_conflict_viewer_hides_restores_and_wins_via_load_order() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");

    for (id, name, bytes) in [
        ("mod_a", "Mod A", b"aaa".as_slice()),
        ("mod_b", "Mod B", b"bbb".as_slice()),
    ] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("manifest.json"), sample_manifest(id, name, "1.0.0")).unwrap();
        fs::write(dir.join("assets/hero.dds"), bytes).unwrap();
    }

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    // mod_b loads after mod_a alphabetically so mod_a is overridden by 1.
    harness.get_by_label("Overridden by 1").click();
    harness.run();
    harness.get_by_label("In use: Mod B");

    // Promote mod_a after mod_b in load order so mod_a wins.
    harness.get_by_label("Use this mod instead of Mod B").click();
    harness.run();
    harness.get_by_label("In use: this mod");
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_b".to_owned(), "mod_a".to_owned()]
    );

    // Hide mod_a's conflicting file -> conflict disappears.
    harness.get_by_label("Ignore assets/hero.dds").click();
    harness.run();
    harness.get_by_label("No other active mod changes the same files.");

    // Restore hidden file -> conflict returns.
    harness.get_by_label("Restore assets/hero.dds").click();
    harness.run();
    harness.get_by_label("In use: this mod");
}

#[test]
fn one_click_dependency_resolution_enables_disabled_deps() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");

    let core_dir = mods_dir.join("core_lib");
    let child_dir = mods_dir.join("child_mod");
    fs::create_dir_all(&core_dir).unwrap();
    fs::create_dir_all(&child_dir).unwrap();
    fs::write(
        core_dir.join("manifest.json"),
        sample_manifest("core_lib", "Core Lib", "1.0.0"),
    )
    .unwrap();
    fs::write(
        child_dir.join("manifest.json"),
        r#"{
  "schema_version": 1,
  "mod_id": "child_mod",
  "name": "Child Mod",
  "version": "1.0.0",
  "dependencies": { "core_lib": "*" }
}"#,
    )
    .unwrap();
    fablex_install::set_mod_enabled(&mods_dir, "core_lib", false).unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    harness.get_by_label("Switch on mods that child_mod needs (1)").click();
    harness.run();

    let (state, _) = load_mods_state(&mods_dir);
    assert!(!state.off.contains("core_lib"));
}

#[test]
fn guided_crash_bisector_wizard_isolates_culprit_and_restores_loadout() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    for (id, deps) in [
        ("core_lib", ""),
        ("good_mod", r#""core_lib": "*""#),
        ("bad_mod", r#""core_lib": "*""#),
    ] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0","dependencies":{{{deps}}}}}"#
            ),
        )
        .unwrap();
    }

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    open_fix(&mut harness, "Find a crashing mod");
    click(&mut harness, "Start");

    for _ in 0..8 {
        if harness
            .query_by_label_contains("This mod causes the crash: bad_mod")
            .is_some()
        {
            break;
        }
        let (state, _) = load_mods_state(&mods_dir);
        let bad_active = !state.off.contains("bad_mod");
        if bad_active {
            harness.get_by_label("It crashed").click();
        } else {
            harness.get_by_label("It worked").click();
        }
        harness.run();
    }

    harness.get_by_label_contains("This mod causes the crash: bad_mod");
    harness.get_by_label("Switch it off and restore the rest").click();
    harness.run();

    let (final_state, _) = load_mods_state(&mods_dir);
    assert!(final_state.off.contains("bad_mod"));
    assert!(!final_state.off.contains("good_mod"));
    assert!(!final_state.off.contains("core_lib"));
}

#[test]
fn game_update_shield_and_dry_run_update_diff_modal() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(game_dir.join("Fable.exe"), b"fable-build-1").unwrap();

    // Install managed v1.0.0 mod with config.defaults.toml
    let v1_zip = tmp.path().join("demo_v1.zip");
    {
        let file = File::create(&v1_zip).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("mod_demo/manifest.json", opts).unwrap();
        zip.write_all(sample_manifest("mod_demo", "Demo Mod", "1.0.0").as_bytes())
            .unwrap();
        zip.start_file("mod_demo/config.defaults.toml", opts)
            .unwrap();
        zip.write_all(b"speed = 1.0\n").unwrap();
        zip.finish().unwrap();
    }
    let plan = prepare_install(&mods_dir, &v1_zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();

    // Build v2.0.0 update zip adding a file and a new config key.
    let v2_zip = tmp.path().join("demo_v2.zip");
    {
        let file = File::create(&v2_zip).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("mod_demo/manifest.json", opts).unwrap();
        zip.write_all(sample_manifest("mod_demo", "Demo Mod", "2.0.0").as_bytes())
            .unwrap();
        zip.start_file("mod_demo/config.defaults.toml", opts)
            .unwrap();
        zip.write_all(b"speed = 1.0\nturbo = true\n").unwrap();
        zip.start_file("mod_demo/scripts/extra.lua", opts).unwrap();
        zip.write_all(b"-- extra\n").unwrap();
        zip.finish().unwrap();
    }

    let platform = MockPlatform {
        next_archive: Some(v2_zip),
        ..Default::default()
    };
    let mut harness = make_harness(game_dir.clone(), platform);
    harness.run();

    // Simulate Steam patching Fable.exe -> Game-Update Shield triggers on Refresh.
    fs::write(game_dir.join("Fable.exe"), b"fable-build-2-patched").unwrap();
    harness.get_by_label("Refresh").click();
    harness.run();
    click(&mut harness, "Fix a problem");
    harness.get_by_label_contains("The game was updated");
    click(&mut harness, "Hide this until the next update");
    assert!(harness.query_by_label_contains("The game was updated").is_none());

    // Open v2.0.0 update preview -> verify What changes lists new settings.
    add_mod(&mut harness, "From a file…");
    harness.get_by_label("What changes");
    harness.get_by_label("New settings: turbo");
    harness.get_by_label("Install").click();
    harness.run();
    assert!(mods_dir.join("mod_demo/scripts/extra.lua").is_file());
}

#[test]
fn p2_tools_hub_cosave_guard_mo2_import_f10_and_support_bundle() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    for (id, name) in [("mod_alpha", "Alpha Mod"), ("mod_beta", "Beta Mod")] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), sample_manifest(id, name, "1.0.0")).unwrap();
    }
    fablex_install::set_mod_enabled(&mods_dir, "mod_alpha", false).unwrap();

    // Create a co-save referencing mod_alpha.
    let vault = mods_dir.join("_cosave_vault");
    fs::create_dir_all(&vault).unwrap();
    let mut store = fablex_sdk::CoSaveStore::new();
    store.set_mod_schema_version("mod_alpha", 1).unwrap();
    store.save_to_file(&vault.join("slot1.fxcs")).unwrap();

    // Create an MO2 modlist.txt enabling mod_beta and disabling mod_alpha with a separator.
    let modlist = tmp.path().join("modlist.txt");
    fs::write(&modlist, "-Alpha Mod\n+Beta Mod\n-Gameplay_separator\n").unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    // 1. Save Guard restores mod_alpha.
    open_fix(&mut harness, "Saves");
    harness.get_by_label("1 off, 0 missing");
    harness
        .get_by_label("Use the mods of this save (slot1.fxcs)")
        .click();
    harness.run();
    assert!(!load_mods_state(&mods_dir).0.off.contains("mod_alpha"));

    // 2. MO2 / Vortex Import disables mod_alpha and sets load order.
    add_mod(&mut harness, "Import from MO2 or Vortex");
    let role = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(role, "File")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "File")
        .type_text(&modlist.display().to_string());
    harness.run();
    harness.get_by_label("Preview").click();
    harness.run();
    harness.get_by_label("Import").click();
    harness.run();
    assert!(load_mods_state(&mods_dir).0.off.contains("mod_alpha"));
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_beta".to_owned(), "mod_alpha".to_owned()]
    );

    // 3. The F10 page has the menu of the game. Mods are switched on the Mods page alone.
    open_fix(&mut harness, "In-game menu (F10)");
    harness.get_by_label("Show the FableExt menu in the game when you press F10");
    assert!(harness.query_by_label_contains("is off").is_none());

    // 4. Support Bundle generates & exports scrubbed bundle.
    open_fix(&mut harness, "Support report");
    harness.get_by_label("Create report").click();
    harness.run();
    harness.get_by_label("Save report").click();
    harness.run();
    let bundle_path = mods_dir.join("_runtime/fmm-support-bundle.txt");
    assert!(bundle_path.is_file());
    let bundle_text = fs::read_to_string(&bundle_path).unwrap();
    assert!(bundle_text.contains("Fable Mod Manager Support Bundle"));
}

#[test]
fn format_badges_config_quick_jump_favorites_and_personal_notes_persist() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");

    let lua_dir = mods_dir.join("mod_lua");
    fs::create_dir_all(lua_dir.join("scripts")).unwrap();
    fs::write(
        lua_dir.join("manifest.json"),
        sample_manifest("mod_lua", "Hero Script", "1.2.0"),
    )
    .unwrap();
    fs::write(lua_dir.join("scripts/init.lua"), "-- hello\n").unwrap();
    fs::write(
        lua_dir.join("config.defaults.toml"),
        "fast_travel = true\n",
    )
    .unwrap();

    let assets_dir = mods_dir.join("mod_assets");
    fs::create_dir_all(assets_dir.join("assets")).unwrap();
    fs::write(
        assets_dir.join("manifest.json"),
        sample_manifest("mod_assets", "HD Textures", "2.0.0"),
    )
    .unwrap();
    fs::write(assets_dir.join("assets/hero.dds"), b"dds").unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    // Counts are always visible; the View menu lists the types.
    harness.get_by_label("All (2)");
    harness.get_by_label("On (2)");
    harness.get_by_label("Off (0)");
    click(&mut harness, "View");
    harness.get_by_label("Lua (1)");
    harness.get_by_label("Config (1)");

    // Filter to Assets only -> mod_lua hidden, mod_assets shown.
    harness.get_by_label("Assets (1)").click();
    harness.run();
    assert!(harness.query_by_label("Hero Script (mod_lua)").is_none());
    harness.get_by_label("HD Textures (mod_assets)");
    harness.get_by_label("Only Assets ×").click();
    harness.run();
    harness.get_by_label("Hero Script (mod_lua)");

    // Clicking "Config" pill directly on mod card jumps straight into Settings tab.
    harness.get_by_label("Config").click();
    harness.run();
    harness.get_by_label("Fast travel");

    // Star favorite persists and enables the favorites filter.
    harness.get_by_label("Favorite mod_lua").click();
    harness.run();
    click(&mut harness, "View");
    click(&mut harness, "Favorites (1)");
    assert!(harness.query_by_label("HD Textures (mod_assets)").is_none());
    harness.get_by_label("Hero Script (mod_lua)");
    click(&mut harness, "Only favorites ×");

    // Add a personal note in Inspector Overview and verify persistence to fmm_layout.json.
    harness.get_by_label("Overview").click();
    harness.run();
    let role = egui::accesskit::Role::MultilineTextInput;
    harness.get_by_role_and_label(role, "Mod notes").click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Mod notes")
        .type_text("Keep above texture packs");
    harness.run();

    let saved_layout = fablex_install::load_layout(&mods_dir);
    assert!(saved_layout.favorites.contains("mod_lua"));
    assert_eq!(
        saved_layout.notes.get("mod_lua").map(String::as_str),
        Some("Keep above texture packs")
    );
    harness.get_by_label("Note");
}

#[test]
fn clean_vanilla_restore_nuclear_unmount_and_one_click_remount() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(game_dir.join("Fable.exe"), b"MZ").unwrap();
    put_fableext(&game_dir);
    fs::create_dir_all(mods_dir.join("_incoming/stale_stage")).unwrap();

    for (id, name) in [("mod_alpha", "Alpha Mod"), ("mod_beta", "Beta Mod")] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), sample_manifest(id, name, "1.0.0")).unwrap();
    }
    fablex_install::save_load_order(
        &mods_dir,
        &["mod_beta".to_owned(), "mod_alpha".to_owned()],
        None,
        None,
    )
    .unwrap();

    let mut harness = make_harness(game_dir.clone(), MockPlatform::default());
    harness.run();

    // Fix a problem -> Turn all mods off -> confirm dialog.
    open_fix(&mut harness, "Turn all mods off");
    click(&mut harness, "Turn all mods off…");
    assert!(!is_vanilla_bypassed(&game_dir));
    // The page title has the same text as the button of the dialog.
    reach(&mut harness, "Turn all mods off");

    assert!(is_vanilla_bypassed(&game_dir));
    assert!(vanilla_restore::is_unmounted(&mods_dir));
    assert!(fablex_install::read_load_order_ids(&mods_dir).is_none());
    assert!(!mods_dir.join("_incoming/stale_stage").exists());
    assert!(mods_dir.join("mod_alpha/manifest.json").is_file());

    // Return to Mods -> the attention line offers to turn mods back on.
    harness.get_by_label("Mods").click();
    harness.run();
    click(&mut harness, "Dismiss");
    harness.get_by_label_contains("All mods are turned off");
    click(&mut harness, "Turn mods back on");

    assert!(!is_vanilla_bypassed(&game_dir));
    assert!(!vanilla_restore::is_unmounted(&mods_dir));
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_beta".to_owned(), "mod_alpha".to_owned()]
    );
}

#[test]
fn dark_light_theme_toggle_command_palette_and_sidebar_navigation() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let alpha_dir = mods_dir.join("mod_alpha");
    fs::create_dir_all(&alpha_dir).unwrap();
    fs::write(
        alpha_dir.join("manifest.json"),
        sample_manifest("mod_alpha", "Alpha Mod", "1.0.0"),
    )
    .unwrap();

    let recorded_themes = Arc::new(Mutex::new(Vec::new()));
    let themes_sink = Arc::clone(&recorded_themes);

    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    app.set_on_theme_changed(move |mode| {
        themes_sink.lock().unwrap().push(mode);
    });

    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();

    // Toggle Dark -> Light -> Dark via sidebar button.
    assert_eq!(harness.state().theme_mode(), ThemeMode::Dark);
    harness.get_by_label("Light mode").click();
    harness.run();
    assert_eq!(harness.state().theme_mode(), ThemeMode::Light);
    harness.get_by_label("Dark mode").click();
    harness.run();
    assert_eq!(harness.state().theme_mode(), ThemeMode::Dark);
    assert_eq!(
        recorded_themes.lock().unwrap().as_slice(),
        &[ThemeMode::Light, ThemeMode::Dark]
    );

    // Open Command Palette -> jump to Game logs (full page hides Inspector).
    harness.get_by_label("Command palette").click();
    harness.run();
    let role = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(role, "Command search")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Command search")
        .type_text("Logs");
    harness.run();
    harness.get_by_label("Game logs").click();
    harness.run();
    harness.get_by_label("Open log file");
    assert!(harness.query_by_label("Alpha Mod (mod_alpha)").is_none());

    // Open Command Palette again -> jump straight back to Alpha Mod.
    harness.get_by_label("Command palette").click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Command search")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Command search")
        .type_text("Alpha");
    harness.run();
    harness.get_by_label("Inspect Alpha Mod (mod_alpha)").click();
    harness.run();
    harness.get_by_label("Alpha Mod (mod_alpha)");

    // Collapse & expand sidebar cleanly.
    harness.get_by_label("Toggle sidebar").click();
    harness.run();
    harness.get_by_label("Toggle sidebar").click();
    harness.run();
}

#[test]
fn floating_toast_undo_density_toggle_and_preferences_workspace() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let alpha_dir = mods_dir.join("mod_alpha");
    fs::create_dir_all(&alpha_dir).unwrap();
    fs::write(
        alpha_dir.join("manifest.json"),
        sample_manifest("mod_alpha", "Alpha Mod", "1.0.0"),
    )
    .unwrap();
    fs::create_dir_all(mods_dir.join("_incoming/stale_junk")).unwrap();
    fs::write(mods_dir.join("_incoming/stale_junk/a.tmp"), b"123").unwrap();

    let recorded_density = Arc::new(Mutex::new(Vec::new()));
    let density_sink = Arc::clone(&recorded_density);

    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    app.set_on_density_changed(move |d| {
        density_sink.lock().unwrap().push(d);
    });

    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();

    // Toggle mod OFF -> floating toast with Undo appears -> click Undo restores mod ON!
    click(&mut harness, "Alpha Mod (mod_alpha)");
    assert!(load_mods_state(&mods_dir).0.off.contains("mod_alpha"));
    click(&mut harness, "Undo");
    assert!(!load_mods_state(&mods_dir).0.off.contains("mod_alpha"));

    // Compact is the default. Toggle Compact -> Comfortable -> Compact.
    assert_eq!(harness.state().view_density(), ViewDensity::Compact);
    click(&mut harness, "View");
    click(&mut harness, "Comfortable view");
    assert_eq!(harness.state().view_density(), ViewDensity::Comfortable);
    click(&mut harness, "View");
    click(&mut harness, "Compact view");
    assert_eq!(
        recorded_density.lock().unwrap().as_slice(),
        &[ViewDensity::Comfortable, ViewDensity::Compact]
    );

    // Open Preferences workspace -> clean staging cache & create config backup ZIP.
    click(&mut harness, "Settings");
    harness.get_by_label("Keyboard shortcuts");
    click(&mut harness, "Clear unfinished installs");
    assert!(!mods_dir.join("_incoming/stale_junk").exists());

    click(&mut harness, "Back up settings");
    let backups: Vec<_> = fs::read_dir(mods_dir.join("_backups"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(backups.len(), 1);
}

#[test]
fn mo2_data_and_conflicts_explorer_promotes_winner_and_shows_virtual_tree() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    for (id, name, bytes) in [
        ("mod_a", "Mod A", b"aaa".as_slice()),
        ("mod_b", "Mod B", b"bbb".as_slice()),
    ] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("manifest.json"), sample_manifest(id, name, "1.0.0")).unwrap();
        fs::write(dir.join("assets/hero.dds"), bytes).unwrap();
    }
    fs::create_dir_all(mods_dir.join("mod_a/world")).unwrap();
    fs::write(mods_dir.join("mod_a/world/guild.dat"), b"world").unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    open_fix(&mut harness, "File conflicts");
    harness.get_by_label("Conflicts (1)");
    harness.get_by_label("In use: Mod B");

    // Promote mod_a directly from Global Conflicts Matrix!
    harness.get_by_label("Use the file from Mod A").click();
    harness.run();
    harness.get_by_label("In use: Mod A");
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_b".to_owned(), "mod_a".to_owned()]
    );

    // Switch to Virtual Data Tree and verify merged files are listed.
    harness.get_by_label("All mod files").click();
    harness.run();
    harness.get_by_label("world/guild.dat");
    harness.get_by_label("assets/hero.dds");
}

#[test]
fn safe_disable_guard_and_dependency_auto_sort_work_with_undo() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");

    let core_dir = mods_dir.join("core_lib");
    let child_dir = mods_dir.join("child_mod");
    fs::create_dir_all(&core_dir).unwrap();
    fs::create_dir_all(&child_dir).unwrap();
    fs::write(
        core_dir.join("manifest.json"),
        sample_manifest("core_lib", "Core Lib", "1.0.0"),
    )
    .unwrap();
    fs::write(
        child_dir.join("manifest.json"),
        r#"{
  "schema_version": 1,
  "mod_id": "child_mod",
  "name": "Child Mod",
  "version": "1.0.0",
  "dependencies": { "core_lib": "*" }
}"#,
    )
    .unwrap();
    // Deliberately put child_mod BEFORE core_lib in load order!
    fablex_install::save_load_order(
        &mods_dir,
        &["child_mod".to_owned(), "core_lib".to_owned()],
        None,
        None,
    )
    .unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    harness.get_by_label("Order warning");
    click(&mut harness, "Load order");
    // The attention line offers the same fix, so either button will do.
    harness.get_all_by_label("Fix load order").last().unwrap().click();
    harness.run();
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["core_lib".to_owned(), "child_mod".to_owned()]
    );

    // Clicking core_lib switch triggers Safe Disable Guard because child_mod is active!
    harness.get_by_label("Core Lib (core_lib)").click();
    harness.run();
    harness.get_by_label("Switch off all of them");
    assert!(!load_mods_state(&mods_dir).0.off.contains("core_lib"));

    // Confirm Disable with dependents -> both switched off, and Undo restores both!
    harness.get_by_label("Switch off all of them").click();
    harness.run();
    let off = load_mods_state(&mods_dir).0.off;
    assert!(off.contains("core_lib") && off.contains("child_mod"));

    harness.get_by_label("Undo").click();
    harness.run();
    let restored = load_mods_state(&mods_dir).0.off;
    assert!(!restored.contains("core_lib") && !restored.contains("child_mod"));
}

#[test]
fn prism_crash_triage_in_logs_and_launch_readiness_popover() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let logs_dir = mods_dir.join("_runtime/logs");
    fs::create_dir_all(&logs_dir).unwrap();
    fs::write(game_dir.join("Fable.exe"), b"MZ").unwrap();
    put_fableext(&game_dir);
    for (id, name) in [("mod_alpha", "Alpha Mod"), ("mod_beta", "Beta Mod")] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), sample_manifest(id, name, "1.0.0")).unwrap();
    }
    fs::write(
        logs_dir.join("fablex.jsonl"),
        concat!(
            r#"{"ts":"10:00:01","level":"error","mod_id":"mod_beta","code":"FX-E012","message":"Crash in beta"}"#,
            "\n"
        ),
    )
    .unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    // Fix a problem lists the logged error and links straight to the logs.
    click(&mut harness, "Fix a problem");
    harness.get_by_label("The last game log has 1 error.");
    click(&mut harness, "Open logs");

    // Prism-style Crash Triage offers one-click Switch off mod_beta!
    harness.get_by_label_contains("1 mod reported problems");
    harness.get_by_label("Switch off Beta Mod").click();
    harness.run();
    assert!(load_mods_state(&mods_dir).0.off.contains("mod_beta"));
}

#[test]
fn apple_polish_accent_colors_home_dashboard_and_spotlight_palette() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let alpha_dir = mods_dir.join("mod_alpha");
    fs::create_dir_all(alpha_dir.join("scripts")).unwrap();
    fs::write(
        alpha_dir.join("manifest.json"),
        sample_manifest("mod_alpha", "Alpha Mod", "1.0.0"),
    )
    .unwrap();
    fs::write(alpha_dir.join("scripts/init.lua"), "-- hello\n").unwrap();

    let recorded_accents = Arc::new(Mutex::new(Vec::new()));
    let accents_sink = Arc::clone(&recorded_accents);

    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    app.set_on_accent_changed(move |accent| {
        accents_sink.lock().unwrap().push(accent);
    });

    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();

    // 1. Home lists the mods; storage moved to Settings.
    harness.get_by_label("Home").click();
    harness.run();
    harness.get_by_label("Your mods");
    harness.get_by_label("Alpha Mod, On");
    harness.get_by_label("See all mods").click();
    harness.run();
    harness.get_by_label("Alpha Mod (mod_alpha)");

    // 2. Open Preferences -> switch Accent Color to Spire Sapphire and verify callback.
    assert_eq!(harness.state().accent_color(), AccentColor::Emerald);
    harness.get_by_label("Settings").click();
    harness.run();
    harness.get_by_label("Storage");
    harness.get_by_label("Spire Sapphire").click();
    harness.run();
    assert_eq!(harness.state().accent_color(), AccentColor::Sapphire);
    assert_eq!(
        recorded_accents.lock().unwrap().as_slice(),
        &[AccentColor::Sapphire]
    );

    // 3. Spotlight Command Palette -> toggle Alpha Mod directly from Spotlight!
    harness.get_by_label("Command palette").click();
    harness.run();
    let role = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(role, "Command search")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Command search")
        .type_text("Switch off Alpha");
    harness.run();
    harness.get_by_label("Switch off Alpha Mod (mod_alpha)").click();
    harness.run();
    assert!(load_mods_state(&mods_dir).0.off.contains("mod_alpha"));
}

#[test]
fn power_wave_history_global_config_diff_preview_security_downloads_and_scale() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");

    // Two mods sharing a JSON patch file + config defaults
    let mod_a = mods_dir.join("mod_a");
    let mod_b = mods_dir.join("mod_b");
    fs::create_dir_all(mod_a.join("patches")).unwrap();
    fs::create_dir_all(mod_b.join("patches")).unwrap();
    fs::write(mod_a.join("manifest.json"), sample_manifest("mod_a", "Mod A", "1.0.0")).unwrap();
    fs::write(mod_b.join("manifest.json"), sample_manifest("mod_b", "Mod B", "1.0.0")).unwrap();
    fs::write(mod_a.join("patches/shared.json"), "{\n  \"mode\": \"a\"\n}\n").unwrap();
    fs::write(mod_b.join("patches/shared.json"), "{\n  \"mode\": \"b\"\n}\n").unwrap();
    fs::write(mod_a.join("config.defaults.toml"), "stamina_cost = 0.75\n").unwrap();

    // Place a downloadable mod zip in FableExtMods/_downloads/
    let dl_dir = mods_dir.join("_downloads");
    fs::create_dir_all(&dl_dir).unwrap();
    build_mod_zip(&dl_dir.join("gamma.zip"), "mod_gamma", "Gamma Mod", "1.0.0");

    let recorded_scales = Arc::new(Mutex::new(Vec::new()));
    let scales_sink = Arc::clone(&recorded_scales);

    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    app.set_on_scale_changed(move |s| {
        scales_sink.lock().unwrap().push(s);
    });

    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();

    // 1. Global Config Search in Spotlight finds `stamina_cost` and jumps to Settings!
    click(&mut harness, "Command palette");
    let role = egui::accesskit::Role::TextInput;
    harness.get_by_role_and_label(role, "Command search").click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Command search")
        .type_text("stamina_cost");
    harness.run();
    harness
        .get_by_label_contains("Setting: Mod A › Stamina cost")
        .click();
    harness.run();
    harness.get_by_label("Stamina cost");

    // 2. Read-only File Preview inside Inspector -> Files & Logs
    click(&mut harness, "Files and logs");
    click(&mut harness, "Preview patches/shared.json");
    harness.get_by_label_contains("\"mode\": \"a\"");
    click(&mut harness, "Close");

    // 3. Built-in Conflict Diff Viewer in Data & Conflicts
    open_fix(&mut harness, "File conflicts");
    click(&mut harness, "Compare patches/shared.json");
    harness.get_by_label_contains("only in the file in use");
    click(&mut harness, "Close");

    // 4. Change History & Time Machine records toggles
    click(&mut harness, "Mods");
    click(&mut harness, "Mod A (mod_a)");
    open_fix(&mut harness, "Change history");
    harness.get_by_label("Switched Mod A off");

    // 5. Downloads Shelf scans _downloads/ and spots Gamma Mod as New
    add_mod(&mut harness, "Downloads");
    harness.get_by_label("Gamma Mod");
    harness.get_by_label("Install mod_gamma");

    // 6. Security Auditor records & verifies integrity baseline
    open_fix(&mut harness, "Mod safety");
    click(&mut harness, "Remember current files");
    click(&mut harness, "Check for changes");
    harness.get_by_label_contains("No changes since ");

    // 7. UI Scale switcher & ? Shortcuts sheet in Preferences
    click(&mut harness, "Settings");
    click(&mut harness, "110%");
    assert_eq!(harness.state().ui_scale(), UiScale::Comfort110);
    assert_eq!(
        recorded_scales.lock().unwrap().as_slice(),
        &[UiScale::Comfort110]
    );
    // Reset to 100% and open shortcuts sheet cleanly
    click(&mut harness, "100%");
    click(&mut harness, "Show all");
    click(&mut harness, "Close");
}

#[test]
fn performance_self_benchmark_runs_and_brand_icon_is_valid() {
    // 1. Verify embedded official Fable-Ext FX window icon is intact (128x128 RGBA)
    let icon = fablex_mods_app::app_window_icon();
    assert_eq!(icon.width, 128);
    assert_eq!(icon.height, 128);
    assert_eq!(icon.rgba.len(), 128 * 128 * 4);

    // 2. Build a 2-mod library (1 Lua mod with on_tick hook + 1 tiny patch mod)
    let tmp = tempfile::tempdir().unwrap();
    let game_dir = tmp.path().join("FableGame");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(mods_dir.join("_config")).unwrap();

    let heavy_dir = mods_dir.join("tick_heavy");
    fs::create_dir_all(heavy_dir.join("scripts")).unwrap();
    fs::write(
        heavy_dir.join("manifest.json"),
        r#"{
          "schema_version": 1,
          "mod_id": "tick_heavy",
          "name": "Tick Heavy AI",
          "version": "1.0.0",
          "tiers": { "scripts": ["scripts/main.lua"] }
        }"#,
    )
    .unwrap();
    fs::write(
        heavy_dir.join("scripts/main.lua"),
        "fablex.on_tick(function() fablex.actors.nearby(15) end)\n",
    )
    .unwrap();

    let light_dir = mods_dir.join("tiny_patch");
    fs::create_dir_all(&light_dir).unwrap();
    fs::write(
        light_dir.join("manifest.json"),
        r#"{
          "schema_version": 1,
          "mod_id": "tiny_patch",
          "name": "Tiny Patch",
          "version": "1.0.0"
        }"#,
    )
    .unwrap();

    let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();

    open_fix(&mut harness, "Load times");

    // Only measured times and counted facts are shown, never a grade or a prediction.
    harness.get_by_label("Measured on this PC");
    harness.get_by_label("Read mod files");
    harness.get_by_label_contains("1 script that runs on a timer");
    for claim in ["FPS", "VRAM", "Grade", "score", "/frame"] {
        assert!(harness.query_all_by_label_contains(claim).next().is_none());
    }

    // Re-run benchmark explicitly and verify completion toast
    harness.get_by_label("Measure again").click();
    harness.run();
    harness.get_by_label("Load times measured.");
    harness.get_by_label("Dismiss").click();
    harness.run();

    // Disable heavy mod directly from the Load times page and confirm live recalculation
    harness.get_by_label("Switch off tick_heavy").click();
    harness.run();
    harness.get_by_label("Switch on tick_heavy");
}

#[test]
fn github_auto_updater_checks_downloads_verifies_swaps_and_relaunches() {
    use fablex_mods_app::updater::{
        sha256_file_hex, RemoteRelease, UpdateBackend, UpdateCheckOutcome, Version,
    };

    let tmp = tempfile::tempdir().unwrap();
    let app_dir = tmp.path().join("install");
    fs::create_dir_all(&app_dir).unwrap();
    let fake_exe = app_dir.join("fable-mod-manager.exe");
    fs::write(&fake_exe, b"OLD_BINARY_0_1_0").unwrap();

    // Build a real portable release ZIP matching scripts/package.ps1
    let release_zip = tmp.path().join("fable-mod-manager-v0.2.0-win64.zip");
    fablex_install::write_zip_entries(
        &release_zip,
        &[("fable-mod-manager.exe".to_owned(), b"NEW_BINARY_0_2_0".to_vec())],
    )
    .unwrap();
    let expected_sha = sha256_file_hex(&release_zip).unwrap();
    let relaunched = Arc::new(Mutex::new(Vec::<PathBuf>::new()));

    struct MockUpdateBackend {
        zip_path: PathBuf,
        expected_sha: String,
        relaunched: Arc<Mutex<Vec<PathBuf>>>,
    }

    impl UpdateBackend for MockUpdateBackend {
        fn repo_slug(&self) -> &str {
            "fallenclocks/fable-mod-manager"
        }

        fn check_latest(&self, current: Version) -> Result<UpdateCheckOutcome, String> {
            let next = Version::parse("0.2.0").unwrap();
            assert!(next.is_newer_than(&current));
            let release = RemoteRelease {
                tag_name: "v0.2.0".to_owned(),
                version: next,
                test_build: false,
                title: "Fable Mod Manager 0.2.0".to_owned(),
                body: "Adds FM icon and Performance Benchmark.".to_owned(),
                html_url: "https://github.com/fallenclocks/fable-mod-manager/releases/tag/v0.2.0"
                    .to_owned(),
                asset_name: "fable-mod-manager-v0.2.0-win64.zip".to_owned(),
                asset_download_url:
                    "https://github.com/fallenclocks/fable-mod-manager/releases/download/v0.2.0/fable-mod-manager-v0.2.0-win64.zip"
                        .to_owned(),
                asset_size_bytes: 12_345,
                sha256_download_url: Some(
                    "https://github.com/fallenclocks/fable-mod-manager/releases/download/v0.2.0/fable-mod-manager-v0.2.0-win64.zip.sha256"
                        .to_owned(),
                ),
                published_at: Some("2026-12-20T20:00:00Z".to_owned()),
            };
            let test_build = RemoteRelease {
                version: Version::parse("0.3.0-alpha.1").unwrap(),
                title: "Fable Mod Manager 0.3.0-alpha.1".to_owned(),
                test_build: true,
                ..release.clone()
            };
            Ok(UpdateCheckOutcome::UpdateAvailable {
                release: Box::new(release),
                test_build: Some(Box::new(test_build)),
            })
        }

        fn download_release(
            &self,
            _release: &RemoteRelease,
            staging_dir: &Path,
        ) -> Result<(PathBuf, String), String> {
            let dest = staging_dir.join("fable-mod-manager-v0.2.0-win64.zip");
            fs::copy(&self.zip_path, &dest).map_err(|e| e.to_string())?;
            Ok((dest, self.expected_sha.clone()))
        }

        fn relaunch_exe(&self, exe_path: &Path) -> Result<(), String> {
            self.relaunched.lock().unwrap().push(exe_path.to_path_buf());
            Ok(())
        }
    }

    let auto_pref_events = Arc::new(Mutex::new(Vec::<bool>::new()));
    let auto_pref_sink = Arc::clone(&auto_pref_events);

    let mut app = ModsApp::new(None, Vec::new(), Box::new(MockPlatform::default()));
    app.set_auto_refresh(false);
    app.set_auto_check_updates(true);
    app.set_update_target_exe(fake_exe.clone());
    app.set_update_backend(Arc::new(MockUpdateBackend {
        zip_path: release_zip,
        expected_sha,
        relaunched: Arc::clone(&relaunched),
    }));
    app.set_on_auto_update_changed(move |enabled| {
        auto_pref_sink.lock().unwrap().push(enabled);
    });

    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1024.0, 680.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);

    // Startup background check completes and surfaces the update in the status bar!
    for _ in 0..40 {
        harness.step();
        if harness.query_by_label("See the update").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    harness.get_by_label("See the update").click();
    harness.run();

    // Verify GitHub repo badge + release title + install button
    harness.get_by_label("Checking contacts GitHub (fallenclocks/fable-mod-manager).");
    harness.get_by_label("Fable Mod Manager 0.2.0");
    // The newer test build is a choice of its own, and says what it is.
    harness.get_by_label("Install v0.3.0-alpha.1");
    harness.get_by_label("Test build");
    harness
        .get_by_label("Install v0.2.0")
        .click();

    for _ in 0..40 {
        harness.step();
        if harness.query_by_label("Restart now (v0.2.0)").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Confirm atomic swap wrote the verified binary and preserved the .old rollback copy
    assert_eq!(fs::read(&fake_exe).unwrap(), b"NEW_BINARY_0_2_0");
    let old_bak = app_dir.join("fable-mod-manager.exe.old");
    assert_eq!(fs::read(&old_bak).unwrap(), b"OLD_BINARY_0_1_0");

    // Click Restart & Launch and confirm backend relaunch hook was invoked
    harness.get_by_label("Restart now (v0.2.0)").click();
    harness.step();
    assert_eq!(relaunched.lock().unwrap().as_slice(), &[fake_exe]);

    // Toggle startup auto-check off and confirm preference callback fires
    harness
        .get_by_label("Check automatically on startup")
        .click();
    harness.step();
    assert_eq!(auto_pref_events.lock().unwrap().as_slice(), &[false]);
}

/// A game folder with FableExt, two mods that change the same file, and a copy of Fable.exe.
fn ready_game(tmp: &TempDir) -> PathBuf {
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(game_dir.join("Fable.exe"), b"MZ").unwrap();
    put_fableext(&game_dir);
    for (id, name) in [("mod_a", "Mod A"), ("mod_b", "Mod B")] {
        let dir = mods_dir.join(id);
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("manifest.json"), sample_manifest(id, name, "1.0.0")).unwrap();
        fs::write(dir.join("assets/hero.dds"), id).unwrap();
    }
    game_dir
}

fn harness_of(app: ModsApp, size: [f32; 2]) -> Harness<'static, ModsApp> {
    Harness::builder()
        .with_size(size)
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app)
}

fn smallest_text(shape: &egui::Shape, smallest: &mut Option<(f32, String)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| smallest_text(s, smallest)),
        egui::Shape::Text(text) => {
            for section in &text.galley.job.sections {
                let size = section.format.font_id.size;
                if smallest.as_ref().is_none_or(|(s, _)| size < *s) {
                    *smallest = Some((size, text.galley.text().to_owned()));
                }
            }
        }
        _ => {}
    }
}

/// Every text that was really drawn is at least 12 px at 100% scale.
fn assert_readable(h: &Harness<'_, ModsApp>, page: &str) {
    let mut smallest = None;
    for clipped in &h.output().shapes {
        smallest_text(&clipped.shape, &mut smallest);
    }
    let (size, text) = smallest.expect("a page draws text");
    assert!(size >= 12.0, "{page}: '{text}' is {size} px");
}

/// Scrolls to a control, checks that all of it is inside the window, and clicks it.
fn reach(h: &mut Harness<'_, ModsApp>, label: &str) {
    h.get_all_by_label(label).last().unwrap().scroll_to_me();
    h.run();
    let node = h.get_all_by_label(label).last().unwrap();
    let screen = h.ctx.content_rect();
    let rect = node.rect();
    assert!(
        screen.contains_rect(rect),
        "'{label}' at {rect:?} is outside {screen:?}"
    );
    node.click();
    h.run();
}

#[test]
fn every_feature_is_reachable_from_five_destinations_in_both_window_sizes() {
    for size in [[1024.0, 680.0], [640.0, 400.0]] {
        let tmp = TempDir::new().unwrap();
        let game_dir = ready_game(&tmp);
        let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
        app.set_auto_refresh(false);
        let mut h = harness_of(app, size);
        h.run();

        // Path to a page, and something only that page shows.
        let routes: [(&[&str], &str); 19] = [
            (&["Home"], "Your game"),
            (&["Mods"], "Mod A (mod_a)"),
            (&["Loadouts"], "Save loadout"),
            (&["Fix a problem"], "Find the cause"),
            (&["Settings"], "Appearance"),
            (&["Settings", "Updates"], "Check for updates"),
            (&["Fix a problem", "Check my setup"], "Check again"),
            (&["Fix a problem", "Find a crashing mod"], "Start"),
            (&["Fix a problem", "Game logs"], "Open log file"),
            (&["Fix a problem", "File conflicts"], "Conflicts (1)"),
            (&["Fix a problem", "Saves"], "Save backups"),
            (&["Fix a problem", "Turn all mods off"], "Turn all mods off…"),
            (&["Fix a problem", "Change history"], "What changed"),
            (&["Fix a problem", "Mod safety"], "Remember current files"),
            (&["Fix a problem", "Load times"], "Measured on this PC"),
            (&["Fix a problem", "In-game menu (F10)"], "Show the FableExt menu in the game when you press F10"),
            (&["Fix a problem", "Support report"], "Create report"),
            (&["Add mod", "Downloads"], "Downloaded mods"),
            (&["Add mod", "Create a mod"], "Your new mod"),
        ];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            h.state_mut().set_theme_mode(mode);
            for (path, landmark) in routes {
                for step in path {
                    reach(&mut h, step);
                }
                assert!(
                    h.query_all_by_label(landmark).next().is_some(),
                    "{path:?} at {size:?} does not show '{landmark}'"
                );
                assert_readable(&h, landmark);
            }
        }
        reach(&mut h, "Add mod");
        for source in ["From a file…", "From a folder…"] {
            h.get_by_label(source);
        }
        reach(&mut h, "Import from MO2 or Vortex");
        h.get_by_label("Preview");

        // Utilities and launching stay one click away on every page.
        for label in [
            "Toggle sidebar",
            "Light mode",
            "Dark mode",
            "Open mods folder",
            "Refresh",
            "Play with mods",
            "Play without mods",
            "Launch options",
            "Command palette",
        ] {
            if label.ends_with("mode") && h.query_by_label(label).is_none() {
                continue;
            }
            let rect = h.get_by_label(label).rect();
            assert!(h.ctx.content_rect().contains_rect(rect), "{label}: {rect:?}");
        }
    }
}

#[test]
fn escape_closes_each_dialog_and_enter_presses_the_focused_button() {
    let tmp = TempDir::new().unwrap();
    let game_dir = ready_game(&tmp);
    let mods_dir = game_dir.join("FableExtMods");
    let zip = tmp.path().join("gamma.zip");
    build_mod_zip(&zip, "mod_gamma", "Gamma Mod", "1.0.0");
    let platform = MockPlatform {
        next_archive: Some(zip),
        ..Default::default()
    };
    let mut h = make_harness(game_dir, platform);
    h.run();

    click(&mut h, "Launch options");
    h.get_by_label("Start through Steam");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Start through Steam").is_none());

    click(&mut h, "Command palette");
    h.get_by_label("Command search");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Command search").is_none());

    add_mod(&mut h, "From a file…");
    h.get_by_label("Install this mod?");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Install this mod?").is_none());
    assert!(!mods_dir.join("mod_gamma").exists());

    open_fix(&mut h, "Turn all mods off");
    click(&mut h, "Turn all mods off…");
    h.get_by_label("Turn all mods off?");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Turn all mods off?").is_none());
    assert!(!vanilla_restore::is_unmounted(&mods_dir));

    // Custom painted rows and buttons work from the keyboard too.
    click(&mut h, "Fix a problem");
    h.get_by_label("Game logs").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.get_by_label("Open log file");
}

/// Counts requests and never finds an update.
struct CountingBackend(Arc<Mutex<usize>>);

impl fablex_mods_app::updater::UpdateBackend for CountingBackend {
    fn repo_slug(&self) -> &str {
        "example/app"
    }

    fn check_latest(
        &self,
        current: fablex_mods_app::updater::Version,
    ) -> Result<fablex_mods_app::updater::UpdateCheckOutcome, String> {
        *self.0.lock().unwrap() += 1;
        Err(format!("no release after {current}"))
    }

    fn download_release(
        &self,
        _release: &fablex_mods_app::updater::RemoteRelease,
        _staging_dir: &Path,
    ) -> Result<(PathBuf, String), String> {
        panic!("nothing to download")
    }

    fn relaunch_exe(&self, _exe_path: &Path) -> Result<(), String> {
        panic!("nothing to start")
    }
}

#[test]
fn first_run_contacts_nobody_until_the_player_says_yes() {
    let start = |saved: Option<bool>| {
        let requests = Arc::new(Mutex::new(0));
        let answers = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&answers);
        let mut app = ModsApp::new(None, Vec::new(), Box::new(MockPlatform::default()));
        app.set_auto_refresh(false);
        app.set_update_backend(Arc::new(CountingBackend(Arc::clone(&requests))));
        app.set_on_auto_update_changed(move |enabled| sink.lock().unwrap().push(enabled));
        if let Some(enabled) = saved {
            app.set_auto_check_updates(enabled);
        }
        let mut h = harness_of(app, [640.0, 400.0]);
        for _ in 0..10 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        (h, requests, answers)
    };
    let settle = |h: &mut Harness<'_, ModsApp>, requests: &Arc<Mutex<usize>>| {
        for _ in 0..40 {
            h.step();
            if *requests.lock().unwrap() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let count = *requests.lock().unwrap();
        count
    };

    // Not asked yet: the question is on screen and nothing was sent.
    let (mut h, requests, answers) = start(None);
    assert_eq!(h.state().auto_check_updates(), None);
    assert_eq!(settle(&mut h, &requests), 0);
    reach(&mut h, "No thanks");
    assert_eq!(settle(&mut h, &requests), 0);
    assert_eq!(answers.lock().unwrap().as_slice(), &[false]);
    assert!(h.query_by_label("No thanks").is_none());

    let (mut h, requests, answers) = start(None);
    h.get_by_label("Yes, check").click();
    assert_eq!(settle(&mut h, &requests), 1);
    assert_eq!(answers.lock().unwrap().as_slice(), &[true]);

    // A saved choice is kept and the question does not return.
    let (mut h, requests, _) = start(Some(false));
    assert!(h.query_by_label("Yes, check").is_none());
    assert_eq!(settle(&mut h, &requests), 0);
    let (mut h, requests, _) = start(Some(true));
    assert!(h.query_by_label("Yes, check").is_none());
    assert_eq!(settle(&mut h, &requests), 1);
}

#[test]
fn messages_never_cover_controls_and_small_windows_keep_mod_actions() {
    for size in [[1024.0, 680.0], [640.0, 400.0]] {
        let tmp = TempDir::new().unwrap();
        let game_dir = ready_game(&tmp);
        let mods_dir = game_dir.join("FableExtMods");
        let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
        app.set_auto_refresh(false);
        assert_eq!(app.view_density(), ViewDensity::Compact);
        let mut h = harness_of(app, size);
        h.run();

        reach(&mut h, "Mod A (mod_a)");
        assert!(load_mods_state(&mods_dir).0.off.contains("mod_a"));
        for page in ["Mods", "Loadouts", "Fix a problem", "Settings", "Home"] {
            click(&mut h, page);
            // The message has a bar of its own across the bottom of the window.
            let dismiss = h.get_by_label("Dismiss").rect();
            let undo = h.get_by_label("Undo").rect();
            assert!(h.ctx.content_rect().contains_rect(dismiss));
            for label in ["Home", "Settings", "Refresh", "Add mod", "Command palette"] {
                for node in h.query_all_by_label(label) {
                    let rect = node.rect();
                    assert!(!rect.intersects(dismiss) && !rect.intersects(undo), "{label}");
                }
            }
            let bar_top = dismiss.top().min(undo.top());
            assert!(h.get_by_label("Refresh").rect().bottom() <= bar_top);
        }
        click(&mut h, "Undo");
        assert!(!load_mods_state(&mods_dir).0.off.contains("mod_a"));

        // Row actions of a compact row are behind one button.
        click(&mut h, "Mods");
        reach(&mut h, "More for mod_a");
        for action in [
            "Show details",
            "Show file conflicts",
            "Move down",
            "Open mod folder",
            "Copy mod ID",
        ] {
            // The details panel of a wide window repeats some of these, and the menu scrolls
            // when it is taller than the window.
            h.get_all_by_label(action).last().unwrap().scroll_to_me();
            h.run();
            let rect = h.get_all_by_label(action).last().unwrap().rect();
            assert!(h.ctx.content_rect().contains_rect(rect), "{action}: {rect:?}");
        }
        assert!(h
            .get_by_label("Move to Recycle Bin")
            .accesskit_node()
            .is_disabled());
        h.key_press(egui::Key::Escape);
        h.run();
        reach(&mut h, "More for mod_a");
        click(&mut h, "Show details");
        reach(&mut h, "Overview");
        h.get_by_label("Mod notes");
    }
}

/// A long warning once lay over the Remove button of a row and took its clicks.
#[cfg(windows)]
#[test]
fn a_long_message_leaves_every_mod_button_clickable() {
    for (size, density) in [
        ([960.0, 620.0], ViewDensity::Comfortable),
        ([960.0, 620.0], ViewDensity::Compact),
        ([640.0, 400.0], ViewDensity::Comfortable),
        ([640.0, 400.0], ViewDensity::Compact),
    ] {
        let tmp = TempDir::new().unwrap();
        let game_dir = tmp.path().join("Fable");
        let mods_dir = game_dir.join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();
        let ids = ["mod_a", "mod_b", "mod_c", "mod_d", "mod_e", "mod_f"];
        for id in ids {
            install_linked_mod(&tmp, &mods_dir, id, id);
        }
        let mut app = ModsApp::new(Some(game_dir), Vec::new(), Box::new(MockPlatform::default()));
        app.set_auto_refresh(false);
        app.set_view_density(density);
        let mut h = harness_of(app, size);
        h.run();
        click(&mut h, "Mods");
        // From the second removal on, a long message is on screen while the buttons are clicked.
        for id in ids {
            if density == ViewDensity::Compact {
                reach(&mut h, &format!("More for {id}"));
                reach(&mut h, "Move to Recycle Bin");
            } else {
                reach(&mut h, &format!("Remove {id}"));
            }
            reach(&mut h, "Move to Recycle Bin");
            assert!(!mods_dir.join(id).exists(), "{id} at {size:?}");
            let start = format!("Removed '{id}'. The old copy");
            let message = h.get_by_label_contains(&start);
            let screen = h.ctx.content_rect();
            assert!(message.rect().top() > screen.height() * 0.7);
            assert!(screen.contains_rect(h.get_by_label("Dismiss").rect()));
            // The sidebar's two groups of buttons stay apart when the message takes up height.
            let settings = h.get_all_by_label("Settings").next().unwrap().rect();
            let refresh = h.get_by_label("Refresh").rect();
            assert!(!settings.intersects(refresh), "{settings:?} {refresh:?}");
        }
    }
}

/// Opens Fix a problem > Saves in a window tall enough to show the whole tab.
fn save_guard_harness(game_dir: &Path, platform: MockPlatform) -> Harness<'static, ModsApp> {
    let mut app = ModsApp::new(Some(game_dir.to_path_buf()), Vec::new(), Box::new(platform));
    app.set_auto_refresh(false);
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1200.0, 1400.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();
    open_fix(&mut harness, "Saves");
    harness
}

fn wait_for_text(harness: &mut Harness<'static, ModsApp>, text: &str) {
    for _ in 0..500 {
        harness.step();
        if harness.query_all_by_label_contains(text).next().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("never showed: {text}");
}

#[test]
fn save_backups_say_what_is_missing_and_restore_only_to_a_confirmed_folder() {
    use std::os::windows::fs::OpenOptionsExt;

    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let vault = mods_dir.join("_cosave_vault");
    let saves = tmp.path().join("GameSaves");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&saves).unwrap();
    fs::write(vault.join("slot.bin"), b"mod-old").unwrap();
    fs::write(saves.join("hero.sav"), b"game-old").unwrap();
    fs::write(saves.join("busy.sav"), b"busy").unwrap();

    // 1. Without a chosen folder the player is told game saves are left out.
    let platform = MockPlatform {
        next_save_folder: Some(saves.clone()),
        ..Default::default()
    };
    let mut harness = save_guard_harness(&game_dir, platform);
    wait_for_text(&mut harness, "Game saves are not included. To include them");
    harness.get_by_label("Back up saves now").click();
    wait_for_text(&mut harness, "The game's own saves are not in this backup");

    // 2. A chosen folder is included, and an unreadable file is named.
    harness.get_by_label("Choose game saves folder…").click();
    wait_for_text(&mut harness, "Game saves folder you chose:");
    let busy = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(saves.join("busy.sav"))
        .unwrap();
    let field = harness.get_by_role_and_label(egui::Role::TextInput, "Name for the backup");
    field.focus();
    harness.run();
    let field = harness.get_by_role_and_label(egui::Role::TextInput, "Name for the backup");
    field.type_text("With game saves");
    harness.run();
    harness.get_by_label("Back up saves now").click();
    wait_for_text(&mut harness, "Missing from game saves: busy.sav");
    drop(busy);
    drop(harness);

    // 3. After reopening, the folder is remembered and the snapshot is still marked incomplete.
    let mut harness = save_guard_harness(&game_dir, MockPlatform::default());
    wait_for_text(&mut harness, "Game saves folder you chose:");
    wait_for_text(&mut harness, "Incomplete: 1 item could not be backed up");
    wait_for_text(&mut harness, "Missing from game saves: busy.sav");

    // 4. Restoring asks first, then puts back both folders and keeps what it replaced.
    let snapshot = fablex_mods_app::power_tools::list_save_snapshots(&mods_dir)
        .into_iter()
        .find(|s| s.game_save_files == 1)
        .unwrap();
    // The name and date are shown instead of the file name.
    assert!(harness.query_by_label_contains(&snapshot.file_name).is_none());

    fs::write(vault.join("slot.bin"), b"mod-new").unwrap();
    fs::write(saves.join("hero.sav"), b"game-new").unwrap();
    let restore = |h: &Harness<'static, ModsApp>| {
        h.get_by_label_contains("Restore With game saves, ").click();
    };
    restore(&harness);
    wait_for_text(&mut harness, "They will be restored to:");
    harness.get_by_label("Cancel restore").click();
    harness.run();
    assert_eq!(fs::read(saves.join("hero.sav")).unwrap(), b"game-new");

    restore(&harness);
    wait_for_text(&mut harness, "They will be restored to:");
    harness.get_by_label("Restore these files").click();
    wait_for_text(&mut harness, "The replaced files are in");
    assert_eq!(fs::read(vault.join("slot.bin")).unwrap(), b"mod-old");
    assert_eq!(fs::read(saves.join("hero.sav")).unwrap(), b"game-old");
    wait_for_text(&mut harness, "Safety copy of the files a restore replaced");
}

mod fableext_setup {
    use super::*;
    use fablex_mods_app::fableext_setup::{
        read_status, CancelFlag, FableExtBackend, InstalledState, FABLEEXT_REPO,
    };
    use fablex_mods_app::updater::sha256_file_hex;

    /// Serves one release from a local zip and records what was asked for.
    struct FakeGitHub {
        tag: &'static str,
        zip: PathBuf,
        sums: Mutex<String>,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl FableExtBackend for FakeGitHub {
        fn releases_json(&self, _: &CancelFlag) -> Result<String, String> {
            self.calls.lock().unwrap().push("list");
            let tag = self.tag;
            let base = format!("https://github.com/{FABLEEXT_REPO}/releases/download/{tag}");
            let zip = format!("fable-ext-{tag}-win64-runtime.zip");
            let size = fs::metadata(&self.zip).unwrap().len();
            Ok(format!(
                r#"[{{"tag_name":"selftest-latest","prerelease":true,"assets":[]}},
                    {{"tag_name":"{tag}","prerelease":true,"assets":[
                      {{"name":"{zip}","size":{size},"browser_download_url":"{base}/{zip}"}},
                      {{"name":"SHA256SUMS.txt","size":9,"browser_download_url":"{base}/SHA256SUMS.txt"}}]}}]"#
            ))
        }

        fn checksums(&self, _: &str, _: &CancelFlag) -> Result<String, String> {
            self.calls.lock().unwrap().push("sums");
            Ok(self.sums.lock().unwrap().clone())
        }

        fn download(&self, _: &str, _: u64, dest: &Path, _: &CancelFlag) -> Result<(), String> {
            self.calls.lock().unwrap().push("download");
            fs::copy(&self.zip, dest).map(|_| ()).map_err(|e| e.to_string())
        }
    }

    fn runtime_zip(dir: &Path, tag: &str) -> PathBuf {
        let mut entries: Vec<(String, Vec<u8>)> = [
            ("version.dll", format!("MZ FABLEX_PROXY_BOOT {tag}")),
            ("FableExtMods/_bin/fablex_core.dll", format!("MZ core {tag}")),
            ("FableExtMods/_bin/fablex-ids.bundled.json", "{}".to_owned()),
            ("fallback-winhttp/winhttp.dll", "MZ FABLEX_PROXY_BOOT".to_owned()),
            ("INSTALL.txt", format!("FableExt ({tag}) - Windows x64 Runtime Installation\n")),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text.into_bytes()))
        .collect();
        let mut sums = String::new();
        for (name, bytes) in &entries {
            if name.ends_with(".dll") || name.ends_with(".exe") {
                let mut hasher = fablex_mods_app::updater::Sha256::new();
                hasher.update(bytes);
                sums.push_str(&format!("{}  {name}\n", hasher.finalize_hex()));
            }
        }
        entries.push(("FableExtMods/SHA256SUMS.txt".to_owned(), sums.into_bytes()));
        let path = dir.join(format!("{tag}.zip"));
        fablex_install::write_zip_entries(&path, &entries).unwrap();
        path
    }

    #[derive(Debug)]
    struct ZipPicker(PathBuf);

    impl AppPlatform for ZipPicker {
        fn pick_mod_archive(&mut self) -> Option<PathBuf> {
            None
        }
        fn pick_mod_folder(&mut self) -> Option<PathBuf> {
            None
        }
        fn open_local_path(&mut self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn pick_any_file(&mut self, _: &str) -> Option<PathBuf> {
            Some(self.0.clone())
        }
    }

    struct Setup {
        _tmp: TempDir,
        game: PathBuf,
        calls: Arc<Mutex<Vec<&'static str>>>,
        backend: Arc<FakeGitHub>,
        harness: Harness<'static, ModsApp>,
    }

    fn start(tag: &'static str, prepare: impl FnOnce(&Path)) -> Setup {
        let tmp = TempDir::new().unwrap();
        let game = tmp.path().join("Fable");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("Fable.exe"), b"MZ").unwrap();
        prepare(&game);
        let zip = runtime_zip(tmp.path(), tag);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(FakeGitHub {
            tag,
            sums: Mutex::new(format!(
                "{}  fable-ext-{tag}-win64-runtime.zip\n",
                sha256_file_hex(&zip).unwrap()
            )),
            zip: zip.clone(),
            calls: Arc::clone(&calls),
        });
        let mut app = ModsApp::new(Some(game.clone()), Vec::new(), Box::new(ZipPicker(zip)));
        app.set_auto_refresh(false);
        app.set_fableext_backend(backend.clone());
        let harness = Harness::builder()
            .with_size(egui::Vec2::new(1024.0, 900.0))
            .with_context_setup(install_windows_fonts)
            .build_ui_state(|ui, app| app.render(ui), app);
        Setup {
            _tmp: tmp,
            game,
            calls,
            backend,
            harness,
        }
    }

    fn wait_for(harness: &mut Harness<'static, ModsApp>, text: &str) {
        for _ in 0..500 {
            harness.step();
            if harness.query_all_by_label_contains(text).next().is_some() {
                // The window is centred again once it knows its new height.
                harness.run_steps(3);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("'{text}' never appeared");
    }

    fn click(harness: &mut Harness<'static, ModsApp>, label: &str) {
        // Let the centred window settle first, as its height follows its contents.
        harness.run_steps(4);
        harness.get_by_label(label).click();
        harness.step();
        harness.step();
    }

    #[test]
    fn installs_from_github_only_after_the_player_confirms() {
        let mut s = start("v0.1.0-alpha.2", |_| {});
        s.harness.run();
        click(&mut s.harness, "Install FableExt…");
        wait_for(&mut s.harness, "FableExt is not installed.");
        assert!(s.calls.lock().unwrap().is_empty(), "opening the window stays offline");

        click(&mut s.harness, "Check GitHub for FableExt");
        wait_for(&mut s.harness, "Install FableExt v0.1.0-alpha.2?");
        for text in [
            "pre-release",
            "https://github.com/fallenclocks/fable-ext/releases/download/v0.1.0-alpha.2/",
            "same access to your PC as the game itself",
            "No existing files are replaced",
            "can't always tell that it is running",
        ] {
            s.harness.get_by_label_contains(text);
        }
        let folder = s.game.display().to_string();
        assert!(s.harness.query_all_by_label_contains(&folder).next().is_some());
        assert_eq!(*s.calls.lock().unwrap(), ["list"], "no download before confirming");
        assert_eq!(fs::read_dir(&s.game).unwrap().count(), 1, "nothing written before confirming");

        click(&mut s.harness, "Download and install v0.1.0-alpha.2");
        wait_for(&mut s.harness, "FableExt v0.1.0-alpha.2 is in place.");
        let status = s.harness.state().fableext_status();
        assert_eq!(status.state, InstalledState::Installed);
        assert_eq!(status.version.unwrap().to_string(), "v0.1.0-alpha.2");
        assert!(s.game.join("version.dll").is_file());
        click(&mut s.harness, "Close FableExt setup");
        assert!(s.harness.query_by_label("FableExt setup").is_none());
    }

    #[test]
    fn a_bad_checksum_is_shown_and_backing_out_changes_nothing() {
        let mut s = start("v0.1.0", |_| {});
        *s.backend.sums.lock().unwrap() =
            format!("{}  fable-ext-v0.1.0-win64-runtime.zip\n", "0".repeat(64));
        s.harness.run();
        click(&mut s.harness, "Install FableExt…");
        click(&mut s.harness, "Check GitHub for FableExt");
        wait_for(&mut s.harness, "Install FableExt v0.1.0?");
        click(&mut s.harness, "Back");
        click(&mut s.harness, "Check GitHub for FableExt");
        wait_for(&mut s.harness, "Install FableExt v0.1.0?");
        click(&mut s.harness, "Download and install v0.1.0");
        wait_for(&mut s.harness, "does not match the checksum published on GitHub");
        assert_eq!(fs::read_dir(&s.game).unwrap().count(), 1);
    }

    #[test]
    fn local_zip_says_it_is_unchecked_and_another_mods_file_needs_a_choice() {
        let mut s = start("v0.1.0", |game| {
            fs::write(game.join("version.dll"), b"MZ camera mod").unwrap();
        });
        s.harness.run();
        click(&mut s.harness, "Install FableExt…");
        click(&mut s.harness, "Install from a zip I already have…");
        wait_for(&mut s.harness, "This zip was not checked against GitHub.");
        s.harness.get_by_label_contains("is not from FableExt");
        assert!(s.calls.lock().unwrap().is_empty());
        let install = s.harness.get_by_label("Install v0.1.0");
        assert!(install.accesskit_node().is_disabled());

        click(&mut s.harness, "Compare with GitHub");
        wait_for(&mut s.harness, "This zip matches the checksum published on GitHub.");
        click(&mut s.harness, "Take the other mod's file out of use");
        click(&mut s.harness, "Install v0.1.0");
        wait_for(&mut s.harness, "The other mod's file was kept here");
        assert_eq!(read_status(&s.game).state, InstalledState::Installed);
        let kept = fs::read_dir(s.game.join("FableExtMods/_fableext/other-mods"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(kept.path()).unwrap(), b"MZ camera mod");
    }

    #[test]
    fn update_and_go_back_through_the_window() {
        let mut s = start("v0.1.0-alpha.1", |_| {});
        s.harness.run();
        click(&mut s.harness, "Install FableExt…");
        click(&mut s.harness, "Install from a zip I already have…");
        wait_for(&mut s.harness, "Install FableExt v0.1.0-alpha.1?");
        click(&mut s.harness, "Install v0.1.0-alpha.1");
        wait_for(&mut s.harness, "is in place.");

        // A newer release appears.
        let zip = runtime_zip(s.game.parent().unwrap(), "v0.1.0-alpha.2");
        let sums = format!(
            "{}  fable-ext-v0.1.0-alpha.2-win64-runtime.zip\n",
            sha256_file_hex(&zip).unwrap()
        );
        s.harness.state_mut().set_fableext_backend(Arc::new(FakeGitHub {
            tag: "v0.1.0-alpha.2",
            zip,
            sums: Mutex::new(sums),
            calls: Arc::clone(&s.calls),
        }));
        s.harness.state_mut().open_fableext_setup();
        s.harness.step();
        click(&mut s.harness, "Check GitHub for FableExt");
        wait_for(&mut s.harness, "You have v0.1.0-alpha.1 now.");
        let available = s.harness.state().fableext_status().update_available;
        assert_eq!(available.unwrap().to_string(), "v0.1.0-alpha.2");
        s.harness.get_by_label_contains("• version.dll");
        click(&mut s.harness, "Download and install v0.1.0-alpha.2");
        wait_for(&mut s.harness, "FableExt v0.1.0-alpha.2 is in place.");

        s.harness.state_mut().open_fableext_setup();
        s.harness.step();
        click(&mut s.harness, "Go back to the previous FableExt version…");
        s.harness.get_by_label("Go back to FableExt v0.1.0-alpha.1?");
        click(&mut s.harness, "Go back to this version");
        wait_for(&mut s.harness, "FableExt v0.1.0-alpha.1 is in place.");
        assert_eq!(
            read_status(&s.game).version.unwrap().to_string(),
            "v0.1.0-alpha.1"
        );
    }

    /// A clean first run at both window sizes: find the game, install FableExt, add a mod, switch
    /// it, play. Background scans are on, as in the real app. Every control is clicked where it is
    /// drawn, after checking that it is inside the window.
    #[test]
    fn a_new_player_can_go_from_first_run_to_playing_in_both_window_sizes() {
        for size in [[1024.0, 680.0], [640.0, 400.0]] {
            let tmp = TempDir::new().unwrap();
            let game = tmp.path().join("Fable");
            fs::create_dir_all(&game).unwrap();
            fs::write(game.join("Fable.exe"), b"MZ").unwrap();
            let archive = tmp.path().join("first.zip");
            build_mod_zip(&archive, "first_mod", "First Mod", "1.0.0");
            let platform = NewPlayer {
                game: game.clone(),
                archive,
                runtime: runtime_zip(tmp.path(), "v0.1.0"),
                launches: Arc::default(),
            };
            let launches = Arc::clone(&platform.launches);
            let requests = Arc::new(Mutex::new(0));
            let mut app = ModsApp::new(None, Vec::new(), Box::new(platform));
            app.set_update_backend(Arc::new(CountingBackend(Arc::clone(&requests))));
            let mut h = harness_of(app, size);

            wait_for(&mut h, "Welcome to Fable Mod Manager");
            press(&mut h, "No thanks");
            wait_for(&mut h, "Set up mods (0 of 4 done)");
            press(&mut h, "Choose game folder…");

            wait_for(&mut h, "Set up mods (1 of 4 done)");
            press(&mut h, "Install FableExt…");
            wait_for(&mut h, "FableExt is not installed.");
            press(&mut h, "Install from a zip I already have…");
            wait_for(&mut h, "Install FableExt v0.1.0?");
            press(&mut h, "Install v0.1.0");
            wait_for(&mut h, "FableExt v0.1.0 is in place.");
            press(&mut h, "Close FableExt setup");

            wait_for(&mut h, "Set up mods (2 of 4 done)");
            press(&mut h, "Add your first mod");
            if h.query_by_label("From a file…").is_none() {
                // The scan ended between press and release, and a new notice moved the button.
                press(&mut h, "Add your first mod");
            }
            // The menu stays open when the scan that is running ends and the page changes with it.
            wait_until_scanned(&mut h);
            press(&mut h, "From a file…");
            wait_for(&mut h, "First Mod (first_mod)");
            press(&mut h, "Install");
            wait_for(&mut h, "First Mod v1.0.0 installed");
            assert!(game.join("FableExtMods/first_mod/manifest.json").is_file());

            press(&mut h, "Home");
            wait_for(&mut h, "Set up mods (3 of 4 done)");
            press(&mut h, "Play now");
            assert_eq!(*launches.lock().unwrap(), [LaunchMode::Modded]);

            press(&mut h, "Mods");
            let off = || {
                fablex_install::load_mods_state(&game.join("FableExtMods"))
                    .0
                    .off
                    .contains("first_mod")
            };
            assert!(!off());
            press(&mut h, "First Mod (first_mod)");
            assert!(off(), "the switch is saved");
            press(&mut h, "Home");
            assert!(h.query_all_by_label_contains("Set up mods").next().is_none());
            assert_eq!(*requests.lock().unwrap(), 0, "nobody was contacted");
        }
    }

    fn wait_until_scanned(h: &mut Harness<'static, ModsApp>) {
        for _ in 0..500 {
            h.step();
            if !h.state().is_scanning() {
                h.run_steps(4);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the scan never ended");
    }

    /// Scrolls to a control, checks that all of it is inside the window, and clicks it.
    fn press(h: &mut Harness<'static, ModsApp>, label: &str) {
        h.run_steps(4);
        h.get_all_by_label(label).last().unwrap().scroll_to_me();
        h.run_steps(8);
        let node = h.get_all_by_label(label).last().unwrap();
        let (screen, rect) = (h.ctx.content_rect(), node.rect());
        assert!(screen.contains_rect(rect), "'{label}' at {rect:?} in {screen:?}");
        node.click();
        h.run_steps(4);
    }

    /// Picks the player's game folder, mod and FableExt zip, and notes how the game was started.
    #[derive(Debug)]
    struct NewPlayer {
        game: PathBuf,
        archive: PathBuf,
        runtime: PathBuf,
        launches: Arc<Mutex<Vec<LaunchMode>>>,
    }

    impl AppPlatform for NewPlayer {
        fn pick_mod_archive(&mut self) -> Option<PathBuf> {
            Some(self.archive.clone())
        }
        fn pick_mod_folder(&mut self) -> Option<PathBuf> {
            None
        }
        fn pick_game_folder(&mut self) -> Option<PathBuf> {
            Some(self.game.clone())
        }
        fn pick_any_file(&mut self, _: &str) -> Option<PathBuf> {
            Some(self.runtime.clone())
        }
        fn open_local_path(&mut self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn launch_game(
            &mut self,
            _: &Path,
            mode: LaunchMode,
            _: bool,
            _: &[String],
        ) -> Result<(), String> {
            self.launches.lock().unwrap().push(mode);
            Ok(())
        }
    }

    #[test]
    fn a_running_game_is_reported_in_the_window() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let mut s = start("v0.1.0", |_| {});
        s.harness.run();
        click(&mut s.harness, "Install FableExt…");
        click(&mut s.harness, "Check GitHub for FableExt");
        wait_for(&mut s.harness, "Install FableExt v0.1.0?");
        let _game = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(s.game.join("Fable.exe"))
            .unwrap();
        click(&mut s.harness, "Download and install v0.1.0");
        wait_for(&mut s.harness, "Fable is running.");
        assert_eq!(*s.calls.lock().unwrap(), ["list"]);
        assert_eq!(fs::read_dir(&s.game).unwrap().count(), 1);
    }
}

fn install_managed(tmp: &Path, mods_dir: &Path, mod_id: &str, name: &str) {
    let zip = tmp.join(format!("{mod_id}-setup.zip"));
    build_mod_zip(&zip, mod_id, name, "1.0.0");
    let plan = prepare_install(mods_dir, &zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();
}

fn saved_link(mods_dir: &Path, mod_id: &str) -> Option<String> {
    let marker = read_install_marker(&mods_dir.join(mod_id)).unwrap();
    marker.source_url.map(|url| url.to_string())
}

/// `{"name":"Friend's setup", pinned good_mod/bad_mod/plain_mod, source_links: one good, one bad}`.
const CODE_WITH_GOOD_AND_BAD_LINK: &str = "FMM1:eyJzY2hlbWFfdmVyc2lvbiI6MSwibmFtZSI6IkZyaWVuZCdzIHNldHVwIiwib2ZmIjpbXSwicGlubmVkX3ZlcnNpb25zIjp7Imdvb2RfbW9kIjoiMS4wLjAiLCJiYWRfbW9kIjoiMi4wLjAiLCJwbGFpbl9tb2QiOiIzLjAuMCJ9LCJzb3VyY2VfbGlua3MiOnsiZ29vZF9tb2QiOiJodHRwczovL21vZHMuZXhhbXBsZS5jb20vZ29vZD9maWxlPTEiLCJiYWRfbW9kIjoiZmlsZTovLy9DOi9XaW5kb3dzL1N5c3RlbTMyL2NhbGMuZXhlIn19";

#[test]
fn imported_code_shows_missing_mods_and_opens_a_link_only_after_confirmation() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    fs::create_dir_all(game_dir.join("FableExtMods")).unwrap();
    let platform = MockPlatform::default();
    let opened = platform.opened_addresses.clone();
    let mut harness = make_harness(game_dir, platform);
    harness.run();
    harness.get_by_label("Loadouts").click();
    harness.run();
    let field = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Import share code");
    field.focus();
    field.type_text(CODE_WITH_GOOD_AND_BAD_LINK);
    harness.run();
    harness.get_by_label("Add loadout").click();
    harness.run();

    // The import went through; the bad link is left out with a reason and never shown.
    harness.get_by_label("Preview: Friend's setup");
    harness.get_by_label("Mods you don't have (3)");
    harness.get_by_label("plain_mod (v3.0.0)");
    harness.get_by_label("https://mods.example.com/good?file=1");
    harness.get_by_label("1 link in the code left out");
    harness.get_by_label("Link for bad_mod: the address must start with https://");
    assert!(harness.query_by_label_contains("calc.exe").is_none());
    assert!(harness.query_by_label("Open link for bad_mod…").is_none());
    assert!(harness.query_by_label("Open link for plain_mod…").is_none());
    harness.get_by_label_contains("They haven't been checked.");

    click(&mut harness, "Open link for good_mod…");
    harness.get_by_label("Site: mods.example.com");
    harness.get_by_label_contains("Only open it if you trust the site.");
    assert_eq!(
        harness
            .get_all_by_label("https://mods.example.com/good?file=1")
            .count(),
        2,
        "the dialog repeats the full address"
    );
    assert!(opened.lock().unwrap().is_empty());
    harness.get_by_label("Don't open").click();
    harness.run();
    assert!(harness.query_by_label("Site: mods.example.com").is_none());
    assert!(opened.lock().unwrap().is_empty());

    click(&mut harness, "Open link for good_mod…");
    harness.get_by_label("Open in browser").click();
    harness.run();
    assert_eq!(
        *opened.lock().unwrap(),
        ["https://mods.example.com/good?file=1"]
    );
    assert!(harness.query_by_label("Site: mods.example.com").is_none());
}

#[test]
fn link_typed_at_install_survives_an_update_and_can_be_edited_and_removed() {
    use egui::accesskit::Role;

    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    let v1 = tmp.path().join("v1.zip");
    build_mod_zip(&v1, "mod_alpha", "Alpha Mod", "1.0.0");
    let v2 = tmp.path().join("v2.zip");
    build_mod_zip(&v2, "mod_alpha", "Alpha Mod", "2.0.0");

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.state_mut().queue_install_path(v1);
    harness.run();
    let label = "Link to where you got Alpha Mod (optional)";
    let field = harness.get_by_role_and_label(Role::TextInput, label);
    field.focus();
    field.type_text("example.com/alpha");
    harness.run();
    harness.get_by_label_contains("the address must start with https://");
    assert!(harness
        .get_by_label("Install")
        .accesskit_node()
        .is_disabled());
    let field = harness.get_by_role_and_label(Role::TextInput, label);
    field.focus();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness
        .get_by_role_and_label(Role::TextInput, label)
        .type_text("https://example.com/alpha");
    harness.run();
    harness.get_by_label("Install").click();
    harness.run();
    let link = Some("https://example.com/alpha".to_owned());
    assert_eq!(saved_link(&mods_dir, "mod_alpha"), link);

    // The update dialog already holds the link, and confirming keeps it.
    harness.state_mut().queue_install_path(v2);
    harness.run();
    assert_eq!(
        harness
            .get_by_role_and_label(Role::TextInput, label)
            .value()
            .as_deref(),
        link.as_deref()
    );
    harness.get_by_label("Install").click();
    harness.run();
    let report = harness.state().report().unwrap();
    assert_eq!(report.mods[0].version, "2.0.0");
    assert_eq!(saved_link(&mods_dir, "mod_alpha"), link);

    // Edit and remove it in the inspector.
    harness.state_mut().set_view_density(ViewDensity::Compact);
    harness.run();
    click(&mut harness, "Mods");
    click(&mut harness, "More for mod_alpha");
    click(&mut harness, "Show details");
    harness.get_by_label("https://example.com/alpha");
    harness.get_by_label("Edit link").click();
    harness.run();
    let label = "Link to where you got this mod (optional)";
    harness.get_by_role_and_label(Role::TextInput, label).focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run();
    harness
        .get_by_role_and_label(Role::TextInput, label)
        .type_text("https://example.org/new");
    harness.run();
    harness.get_by_label("Save link").click();
    harness.run();
    assert_eq!(
        saved_link(&mods_dir, "mod_alpha").as_deref(),
        Some("https://example.org/new")
    );
    harness.get_by_label("Edit link").click();
    harness.run();
    harness.get_by_label("Remove link").click();
    harness.run();
    assert_eq!(saved_link(&mods_dir, "mod_alpha"), None);
    harness.get_by_label("Add link");
}

#[test]
fn sharing_shows_the_links_and_can_leave_them_out() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    install_managed(tmp.path(), &mods_dir, "mod_alpha", "Alpha Mod");
    let url = SourceUrl::parse("https://example.com/alpha").unwrap();
    set_source_url(&mods_dir.join("mod_alpha"), Some(url)).unwrap();
    save_loadout(&mods_dir, "Mine").unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();
    harness.get_by_label("Loadouts").click();
    harness.run();
    let shared_links = |harness: &Harness<'static, ModsApp>| {
        let code = harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Share code:")
            .value()
            .unwrap();
        decode_loadout_code(&code).unwrap().source_links.len()
    };

    harness.get_by_label("Share").click();
    harness.run();
    harness.get_by_label("https://example.com/alpha");
    assert!(harness
        .query_by_label("Share code:")
        .is_none());
    harness.get_by_label("Copy code with links").click();
    harness.run();
    assert_eq!(shared_links(&harness), 1);

    harness.get_by_label("Share").click();
    harness.run();
    harness.get_by_label("Include 1 link").click();
    harness.run();
    harness.get_by_label("Copy code without links").click();
    harness.run();
    assert_eq!(shared_links(&harness), 0);
}

#[test]
fn copy_stranded_by_a_crash_is_explained_and_can_be_put_back_or_left() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    for (id, name) in [("mod_alpha", "Alpha Mod"), ("mod_beta", "Beta Mod")] {
        install_managed(tmp.path(), &mods_dir, id, name);
    }
    // What a crash leaves: both old copies set aside, neither new version placed.
    let kept = mods_dir.join("_kept_mods").join("2026-01-01T00-00-00Z-1-0");
    fs::create_dir_all(&kept).unwrap();
    fs::write(
        kept.join(".fablex-installing.json"),
        r#"{"schema_version":1,"mods":["mod_alpha","mod_beta"]}"#,
    )
    .unwrap();
    for id in ["mod_alpha", "mod_beta"] {
        fs::rename(mods_dir.join(id), kept.join(id)).unwrap();
    }

    fs::write(game_dir.join("Fable.exe"), b"MZ").unwrap();
    put_fableext(&game_dir);
    let mut harness = make_harness(game_dir.clone(), MockPlatform::default());
    harness.run();
    click(&mut harness, "Mods");
    // The status bar says it on every page, and leads to the whole notice.
    click(&mut harness, "Get it back…");
    assert_eq!(harness.query_all_by_label_contains("so Alpha Mod is not installed right now.").count(), 2);
    let place = kept.join("mod_alpha").display().to_string();
    harness.get_by_label_contains(&place);
    harness.get_by_label("Put Alpha Mod back").click();
    harness.run();
    assert!(mods_dir.join("mod_alpha/manifest.json").is_file());
    harness.get_by_label("Alpha Mod (mod_alpha)");
    assert!(harness.query_by_label_contains("so Alpha Mod is not").is_none());

    assert!(harness.query_all_by_label_contains("so Beta Mod is not").next().is_some());
    harness.get_by_label("Leave it there").click();
    harness.run();
    assert!(harness.query_by_label_contains("so Beta Mod is not").is_none());
    assert!(kept.join("mod_beta/manifest.json").is_file());

    // Reopening the library does not bring it up again.
    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();
    assert!(harness.query_by_label_contains("An install didn't finish").is_none());
}

#[test]
fn a_loadout_without_an_order_says_that_yours_stays() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    for id in ["mod_a", "mod_b"] {
        install_managed(tmp.path(), &mods_dir, id, id);
    }
    let mut old = save_loadout(&mods_dir, "New").unwrap();
    old.name = "Old".to_owned();
    old.load_order.clear();
    fablex_install::write_loadout_file(&mods_dir, &old).unwrap();
    let order = ["mod_b".to_owned(), "mod_a".to_owned()];
    fablex_install::save_load_order(&mods_dir, &order, None, None).unwrap();
    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();
    click(&mut harness, "Loadouts");

    let note = "This loadout has no saved load order, so your order stays as it is.";
    click(&mut harness, "Preview New");
    harness.get_by_label("Load order changes (2 mods)");
    assert!(harness.query_by_label(note).is_none());
    click(&mut harness, "Preview Old");
    harness.get_by_label(note);
    assert!(harness.query_by_label_contains("Load order changes").is_none());
}

#[test]
fn link_dialogs_fit_a_small_window_and_escape_opens_nothing() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    let address = format!("https://mods.example.com/{}", "long/".repeat(100));
    for id in ["mod_a", "mod_b", "mod_c", "mod_d"] {
        install_managed(tmp.path(), &mods_dir, id, id);
        let url = SourceUrl::parse(&address).unwrap();
        set_source_url(&mods_dir.join(id), Some(url)).unwrap();
    }
    save_loadout(&mods_dir, "Mine").unwrap();
    let platform = MockPlatform::default();
    let opened = platform.opened_addresses.clone();
    let mut harness = make_harness(game_dir, platform);
    harness.state_mut().set_view_density(ViewDensity::Compact);
    let size = egui::Vec2::new(640.0, 400.0);
    harness.set_size(size);
    harness.run();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let all_visible = |harness: &Harness<'static, ModsApp>, labels: &[&str]| {
        for label in labels {
            let rect = harness.get_by_label(label).rect();
            assert!(screen.contains_rect(rect), "{label}: {rect:?}");
        }
    };

    click(&mut harness, "Loadouts");
    click(&mut harness, "Share");
    all_visible(
        &harness,
        &["Include 4 links", "Copy code with links", "Cancel sharing"],
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Cancel sharing").is_none());

    click(&mut harness, "Mods");
    click(&mut harness, "More for mod_a");
    click(&mut harness, "Show details");
    click(&mut harness, "Open link…");
    all_visible(
        &harness,
        &["Site: mods.example.com", "Open in browser", "Copy address", "Don't open"],
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Open in browser").is_none());
    assert!(opened.lock().unwrap().is_empty());
}

#[test]
fn importing_a_code_with_a_name_in_use_keeps_both_loadouts_and_says_the_new_name() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    let mine = fablex_install::save_loadout(&mods_dir, "Friend's setup").unwrap();
    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();
    harness.get_by_label("Loadouts").click();
    harness.run();
    let field = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Import share code");
    field.focus();
    field.type_text(CODE_WITH_GOOD_AND_BAD_LINK);
    harness.run();
    harness.get_by_label("Add loadout").click();
    harness.run();

    harness.get_by_label_contains(
        "You already have a loadout named 'Friend's setup', so this one was saved as 'Friend's setup (2)'.",
    );
    harness.get_by_label("Preview: Friend's setup (2)");

    // The long message is cut in a small window, and all of it is one click away.
    let size = egui::Vec2::new(640.0, 400.0);
    harness.set_size(size);
    harness.run();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let dismiss = harness.get_by_label("Dismiss").rect();
    click(&mut harness, "Read all");
    let message = harness
        .query_all_by_label_contains("this one was saved as 'Friend's setup (2)'")
        .last()
        .unwrap()
        .rect();
    assert!(screen.contains_rect(message), "{message:?}");
    assert!(!message.intersects(dismiss), "{message:?} {dismiss:?}");
    assert!(message.height() > 20.0, "wrapped: {message:?}");

    let saved = fablex_install::list_loadouts(&mods_dir);
    assert_eq!(saved.len(), 2);
    assert!(saved.contains(&mine));
}

/// Checks that each control can be seen without scrolling, and that nothing covers it.
fn assert_in_view(h: &Harness<'_, ModsApp>, labels: &[&str]) {
    let screen = h.ctx.content_rect().shrink(12.0);
    for label in labels {
        let rect = h.get_by_label(label).rect();
        assert!(screen.contains_rect(rect), "'{label}' at {rect:?}");
    }
}

#[test]
fn install_buttons_and_dll_warning_stay_in_view_while_details_scroll() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    fs::create_dir_all(game_dir.join("FableExtMods")).unwrap();
    let archive = tmp.path().join("pack.zip");
    let mut zip = ZipWriter::new(File::create(&archive).unwrap());
    let opts = SimpleFileOptions::default();
    for n in 1..=8 {
        let id = format!("pack_mod_{n}");
        zip.start_file(format!("{id}/manifest.json"), opts).unwrap();
        let mut manifest = sample_manifest(&id, &format!("Pack mod {n}"), "1.0.0");
        if n == 7 {
            let plugin = r#""tiers": { "plugins": ["plugins/plugin.dll"] }, "mod_id""#;
            manifest = manifest.replacen(r#""mod_id""#, plugin, 1);
        }
        zip.write_all(manifest.as_bytes()).unwrap();
    }
    // Only the last mods have program files, far below what fits on screen.
    for file in ["pack_mod_7/plugins/plugin.dll", "pack_mod_8/tools/setup.exe"] {
        zip.start_file(file, opts).unwrap();
        zip.write_all(b"MZ").unwrap();
    }
    zip.finish().unwrap();

    let platform = MockPlatform::default();
    let mut app = ModsApp::new(Some(game_dir.clone()), Vec::new(), Box::new(platform));
    app.set_auto_refresh(false);
    app.queue_install_path(archive);
    let mut h = harness_of(app, [640.0, 400.0]);
    h.run();
    let dll = "1 of these 8 mods contain DLLs that FableExt loads. They can do anything on your PC that the game can. Install them only if you trust the authors.";
    let exe = "1 of these 8 mods contain program files that FableExt does not normally load. They can still do harm if something starts them. Install them only if you trust the authors.";
    assert_in_view(&h, &["Install", "Cancel", dll, exe]);
    let before = h.get_by_label("Install").rect();

    let last = h.get_by_label("Pack mod 8 (pack_mod_8)");
    assert!(last.rect().top() > before.top(), "the details are longer than the window");
    last.scroll_to_me();
    h.run();
    assert!(h.get_by_label("Pack mod 8 (pack_mod_8)").rect().bottom() < before.top());
    assert_in_view(&h, &["Install", "Cancel", dll, exe]);
    assert_eq!(h.get_by_label("Install").rect(), before);

    h.get_by_label("Install").click();
    h.run();
    assert!(game_dir.join("FableExtMods/pack_mod_8/manifest.json").is_file());
}

#[test]
fn confirmation_buttons_stay_in_view_when_many_mods_are_listed() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    let write = |id: &str, needs: &str| {
        fs::create_dir_all(mods_dir.join(id)).unwrap();
        let manifest = sample_manifest(id, id, "1.0.0");
        let manifest = manifest.replacen('{', &format!("{{{needs}"), 1);
        fs::write(mods_dir.join(id).join("manifest.json"), manifest).unwrap();
    };
    write("core_lib", "");
    for n in 0..60 {
        write(
            &format!("needs_core_with_a_long_name_{n:02}"),
            r#""dependencies": { "core_lib": "*" },"#,
        );
    }
    let mut h = make_harness(game_dir, MockPlatform::default());
    h.set_size(egui::Vec2::new(640.0, 400.0));
    h.run();
    click(&mut h, "core_lib (core_lib)");
    h.get_by_label("Other mods need this one");
    assert_in_view(&h, &["Switch off all of them", "Switch off only core_lib", "Cancel"]);
}
