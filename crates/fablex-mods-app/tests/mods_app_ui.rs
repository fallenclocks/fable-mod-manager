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
    install_windows_fonts, vanilla_restore, AccentColor, AppPlatform, ModsApp, ThemeMode, UiScale,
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

    fn discover_installs(&mut self) -> Vec<DiscoveredInstall> {
        self.discovered.clone()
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
    Harness::builder()
        .with_size(egui::Vec2::new(960.0, 620.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app)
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

    // Install flow: click "Install mod…" -> Confirm modal opens -> NOT installed yet!
    harness.get_by_label("Install mod…").click();
    harness.run();
    assert!(
        !mods_dir.join("mod_beta").exists(),
        "mod_beta must not be installed before clicking Confirm install"
    );
    let confirm_btn = harness.get_by_label("Confirm install");
    assert!(!confirm_btn.accesskit_node().is_disabled());

    // Confirm install -> mod_beta is installed and appears in the list!
    harness.get_by_label("Confirm install").click();
    harness.run();
    assert!(
        mods_dir.join("mod_beta/manifest.json").is_file(),
        "mod_beta must be installed after confirming"
    );
    let _beta_switch = harness.get_by_label("Beta Mod (mod_beta)");
}

/// A linked mod folder is never recycled, which reaches the "old copy kept" path without injection.
#[cfg(windows)]
#[test]
fn update_and_removal_say_where_an_old_copy_that_was_not_recycled_is() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    let mods_dir = game_dir.join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    for (id, name) in [("mod_alpha", "Alpha Mod"), ("mod_beta", "Beta Mod")] {
        let zip = tmp.path().join(format!("{id}.zip"));
        build_mod_zip(&zip, id, name, "1.0.0");
        let plan = prepare_install(&mods_dir, &zip, &ArchiveLimits::default()).unwrap();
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
    let alpha_v2 = tmp.path().join("alpha2.zip");
    build_mod_zip(&alpha_v2, "mod_alpha", "Alpha Mod", "2.0.0");

    let platform = MockPlatform {
        next_archive: Some(alpha_v2),
        ..Default::default()
    };
    let mut harness = make_harness(game_dir, platform);
    harness.run();

    harness.get_by_label("Remove mod_beta").click();
    harness.run();
    harness.get_by_label("Confirm remove").click();
    harness.run();
    harness.get_by_label_contains("Removed 'mod_beta'. The old copy of 'mod_beta' could not go to the Recycle Bin, so it was kept at");
    assert!(!mods_dir.join("mod_beta").exists());

    harness.get_by_label("Install mod…").click();
    harness.run();
    harness.get_by_label("Confirm install").click();
    harness.run();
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
        .get_by_label("Install mod…")
        .accesskit_node()
        .is_disabled());
    assert!(harness
        .get_by_label("Install folder…")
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
    fs::write(game_dir.join("version.dll"), b"proxy").unwrap();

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
    harness.get_by_label("[Steam]");
    harness.get_by_label("[Vanilla]");
    harness
        .get_by_label(&format!("Open {}", game_dir.display()))
        .click();
    harness.run();

    // Vanilla card shown: Play Modded and Install mod are disabled; Play Vanilla works.
    harness.get_by_label("Vanilla Fable installation detected");
    assert!(harness
        .get_by_label("Play Modded")
        .accesskit_node()
        .is_disabled());
    assert!(harness
        .get_by_label("Install mod…")
        .accesskit_node()
        .is_disabled());
    assert!(!harness
        .get_by_label("Play Vanilla")
        .accesskit_node()
        .is_disabled());

    // One-click bootstrap creates FableExtMods/ layout and enables Play Modded & Install.
    harness.get_by_label("Set up FableExtMods").click();
    harness.run();
    assert!(game_dir.join("FableExtMods/_runtime/logs").is_dir());
    assert!(!harness
        .get_by_label("Play Modded")
        .accesskit_node()
        .is_disabled());
    assert!(!harness
        .get_by_label("Install mod…")
        .accesskit_node()
        .is_disabled());

    // Play Vanilla parks version.dll -> version.dll.fmm-disabled and surfaces restore button.
    harness.get_by_label("Play Vanilla").click();
    harness.run();
    assert!(is_vanilla_bypassed(&game_dir));
    harness.get_by_label_contains("Vanilla bypass is active");

    // Restore version.dll and launch Modded.
    harness.get_by_label("Restore version.dll").click();
    harness.run();
    assert!(!is_vanilla_bypassed(&game_dir));

    harness.get_by_label("Play Modded").click();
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

    harness.get_by_label("Logs").click();
    harness.run();
    harness.get_by_label("Showing 3 of 3 recent entries");
    harness.get_by_label("Runtime initialized");
    harness.get_by_label("Missing init.lua");

    // Filter to ERROR level only.
    harness.get_by_label("ERROR").click();
    harness.run();
    harness.get_by_label("Showing 1 of 3 recent entries");
    assert!(harness.query_by_label("Runtime initialized").is_none());
    harness.get_by_label("Missing init.lua");

    // Click mod badge to filter by mod_id and open raw log file.
    harness.get_by_label("mod: mod_alpha").click();
    harness.run();
    harness.get_by_label("Mod: mod_alpha");
    harness.get_by_label("Open raw log").click();
    harness.run();
    assert_eq!(opened.lock().unwrap().as_slice(), &[jsonl_path]);

    harness.get_by_label("Close logs").click();
    harness.run();
    assert!(harness.query_by_label("Open raw log").is_none());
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
    assert!(harness.query_by_label("Confirm install").is_none());

    // Simulate a second process forwarding `beta.zip` to the running window over IPC.
    assert!(try_send_paths(&ipc_dir, &[beta_zip]).unwrap());
    harness.run();

    // Confirm modal opens automatically; confirming installs the mod.
    harness.get_by_label("Confirm install").click();
    harness.run();
    assert!(mods_dir.join("mod_beta/manifest.json").is_file());
    harness.get_by_label("Beta Mod (mod_beta)");
}

#[test]
fn updater_modal_verifies_semver_sha256_manifest_and_applies_backup() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    fs::create_dir_all(game_dir.join("FableExtMods")).unwrap();

    let pkg_path = tmp.path().join("update.bin");
    let manifest_path = tmp.path().join("update.sha256");
    let target_path = tmp.path().join("target.bin");
    fs::write(&pkg_path, b"abc").unwrap();
    fs::write(
        &manifest_path,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  update.bin\n",
    )
    .unwrap();
    fs::write(&target_path, b"old").unwrap();

    let mut harness = make_harness(game_dir, MockPlatform::default());
    harness.run();

    harness.get_by_label("Updates").click();
    harness.run();

    let role = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(role, "Candidate version")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Candidate version")
        .type_text("0.2.0");
    harness.run();
    harness.get_by_label_contains("Update available");

    harness
        .get_by_role_and_label(role, "Update package path")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Update package path")
        .type_text(&pkg_path.display().to_string());
    harness.run();

    harness
        .get_by_role_and_label(role, "Checksum manifest path")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Checksum manifest path")
        .type_text(&manifest_path.display().to_string());
    harness.run();

    harness.get_by_label("Load manifest").click();
    harness.run();
    harness.get_by_label("Verify SHA-256").click();
    harness.run();
    harness.get_by_label_contains("SHA-256 verified");

    harness
        .get_by_role_and_label(role, "Target file path")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Target file path")
        .type_text(&target_path.display().to_string());
    harness.run();

    harness.get_by_label("Apply verified update").click();
    harness.run();

    assert_eq!(fs::read(&target_path).unwrap(), b"abc");
    assert_eq!(fs::read(target_path.with_extension("bak")).unwrap(), b"old");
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
    harness.get_by_label("Settings").click();
    harness.run();

    // Toggle god_mode off and save.
    harness.get_by_label("god_mode").click();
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
    harness.get_by_label("Overridden by winner: mod_b");

    // Promote mod_a after mod_b in load order so mod_a wins.
    harness.get_by_label("Win over mod_b").click();
    harness.run();
    harness.get_by_label("Winner: mod_a (this mod)");
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_b".to_owned(), "mod_a".to_owned()]
    );

    // Hide mod_a's conflicting file -> conflict disappears.
    harness.get_by_label("Hide assets/hero.dds").click();
    harness.run();
    harness.get_by_label("No active file conflicts with other enabled mods.");

    // Restore hidden file -> conflict returns.
    harness.get_by_label("Restore assets/hero.dds").click();
    harness.run();
    harness.get_by_label("Winner: mod_a (this mod)");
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

    harness.get_by_label("Enable deps for child_mod (1)").click();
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

    harness.get_by_label("Bisector").click();
    harness.run();
    harness.get_by_label("Start Crash Bisector").click();
    harness.run();

    for _ in 0..8 {
        if harness
            .query_by_label_contains("Isolated culprit: bad_mod")
            .is_some()
        {
            break;
        }
        let (state, _) = load_mods_state(&mods_dir);
        let bad_active = !state.off.contains("bad_mod");
        if bad_active {
            harness.get_by_label("Crashed / Reproduced").click();
        } else {
            harness.get_by_label("Worked (No Crash)").click();
        }
        harness.run();
    }

    harness.get_by_label_contains("Isolated culprit: bad_mod");
    harness.get_by_label("Disable culprit & restore rest").click();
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
    harness.get_by_label_contains("Fable updated");

    harness.get_by_label("Acknowledge new build").click();
    harness.run();
    assert!(harness.query_by_label_contains("Fable updated").is_none());

    // Open v2.0.0 update preview -> verify Dry-run update diff displays new config keys.
    harness.get_by_label("Install mod…").click();
    harness.run();
    harness.get_by_label("Dry-run update diff");
    harness.get_by_label("New config keys: turbo");
    harness.get_by_label("Confirm install").click();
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
    harness.get_by_label("Tools").click();
    harness.run();
    harness.get_by_label("1 disabled, 0 missing");
    harness
        .get_by_label("Restore save loadout (slot1.fxcs)")
        .click();
    harness.run();
    assert!(!load_mods_state(&mods_dir).0.off.contains("mod_alpha"));

    // 2. MO2 / Vortex Import disables mod_alpha and sets load order.
    harness.get_by_label("MO2 / Vortex Import").click();
    harness.run();
    let role = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(role, "Profile file path")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Profile file path")
        .type_text(&modlist.display().to_string());
    harness.run();
    harness.get_by_label("Preview import").click();
    harness.run();
    harness.get_by_label("Apply profile import").click();
    harness.run();
    assert!(load_mods_state(&mods_dir).0.off.contains("mod_alpha"));
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_beta".to_owned(), "mod_alpha".to_owned()]
    );

    // 3. The F10 page edits the same list as the library switches.
    harness.get_by_label("Runtime & F10 Bridge").click();
    harness.run();
    harness.get_by_label("F10 exclude mod_beta").click();
    harness.run();
    let off = load_mods_state(&mods_dir).0.off;
    assert!(off.contains("mod_alpha") && off.contains("mod_beta"));

    // 4. Support Bundle generates & exports scrubbed bundle.
    harness.get_by_label("Support Bundle").click();
    harness.run();
    harness.get_by_label("Generate support bundle").click();
    harness.run();
    harness.get_by_label("Export support bundle").click();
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

    // Live Health Summary Strip & format filter chips appear.
    harness.get_by_label("Active mods");
    harness.get_by_label("2 / 2");
    harness.get_by_label("Lua (1)");
    harness.get_by_label("Assets (1)");
    harness.get_by_label("Config (1)");

    // Filter to Assets only -> mod_lua hidden, mod_assets shown.
    harness.get_by_label("Assets (1)").click();
    harness.run();
    assert!(harness.query_by_label("Hero Script (mod_lua)").is_none());
    harness.get_by_label("HD Textures (mod_assets)");
    harness.get_by_label("All types").click();
    harness.run();
    harness.get_by_label("Hero Script (mod_lua)");

    // Clicking "Config" pill directly on mod card jumps straight into Settings tab.
    harness.get_by_label("Config").click();
    harness.run();
    harness.get_by_label("fast_travel");

    // Star favorite persists and enables Favorites filter.
    harness.get_by_label("Favorite mod_lua").click();
    harness.run();
    harness.get_by_label("Favorites (1)").click();
    harness.run();
    assert!(harness.query_by_label("HD Textures (mod_assets)").is_none());
    harness.get_by_label("Hero Script (mod_lua)");
    harness.get_by_label("Favorites (1)").click();
    harness.run();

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
    fs::write(game_dir.join("version.dll"), b"proxy").unwrap();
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

    // Tools -> Clean Vanilla -> Clean Vanilla Restore -> Confirm modal.
    harness.get_by_label("Tools").click();
    harness.run();
    harness.get_by_label("Clean Vanilla").click();
    harness.run();
    harness.get_by_label("Clean Vanilla Restore").click();
    harness.run();
    harness.get_by_label("Confirm Clean Vanilla Restore").click();
    harness.run();

    assert!(is_vanilla_bypassed(&game_dir));
    assert!(vanilla_restore::is_unmounted(&mods_dir));
    assert!(fablex_install::read_load_order_ids(&mods_dir).is_none());
    assert!(!mods_dir.join("_incoming/stale_stage").exists());
    assert!(mods_dir.join("mod_alpha/manifest.json").is_file());

    // Return to Mods -> prominent Clean Vanilla banner offers one-click Re-mount.
    harness.get_by_label("Mods").click();
    harness.run();
    harness.get_by_label_contains("Clean Vanilla Restore is active");
    harness.get_by_label("Re-mount modded setup").click();
    harness.run();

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

    // Open Command Palette -> jump to Runtime Logs (full page hides Inspector).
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
    harness.get_by_label("Go to Runtime Logs").click();
    harness.run();
    harness.get_by_label("Close logs");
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
    harness.get_by_label("Alpha Mod (mod_alpha)").click();
    harness.run();
    assert!(load_mods_state(&mods_dir).0.off.contains("mod_alpha"));
    harness.get_by_label("Undo").click();
    harness.run();
    assert!(!load_mods_state(&mods_dir).0.off.contains("mod_alpha"));

    // Toggle density Comfortable -> Compact -> Comfortable.
    assert_eq!(harness.state().view_density(), ViewDensity::Comfortable);
    harness.get_by_label("Compact view").click();
    harness.run();
    assert_eq!(harness.state().view_density(), ViewDensity::Compact);
    harness.get_by_label("Comfortable view").click();
    harness.run();
    assert_eq!(
        recorded_density.lock().unwrap().as_slice(),
        &[ViewDensity::Compact, ViewDensity::Comfortable]
    );

    // Open Preferences workspace -> clean staging cache & create config backup ZIP.
    harness.get_by_label("Preferences").click();
    harness.run();
    harness.get_by_label("Keyboard Shortcuts");
    harness.get_by_label("Clean staging cache").click();
    harness.run();
    assert!(!mods_dir.join("_incoming/stale_junk").exists());

    harness.get_by_label("Backup configs (.zip)").click();
    harness.run();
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

    harness.get_by_label("Data & Conflicts").click();
    harness.run();
    harness.get_by_label("Global Conflicts (1)");
    harness.get_by_label("Winner: mod_b");

    // Promote mod_a directly from Global Conflicts Matrix!
    harness.get_by_label("Make mod_a win").click();
    harness.run();
    harness.get_by_label("Winner: mod_a");
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["mod_b".to_owned(), "mod_a".to_owned()]
    );

    // Switch to Virtual Data Tree and verify merged files are listed.
    harness.get_by_label("Virtual Data Tree").click();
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
    harness.get_by_label("Auto-sort").click();
    harness.run();
    assert_eq!(
        fablex_install::read_load_order_ids(&mods_dir).unwrap(),
        vec!["core_lib".to_owned(), "child_mod".to_owned()]
    );

    // Clicking core_lib switch triggers Safe Disable Guard because child_mod is active!
    harness.get_by_label("Core Lib (core_lib)").click();
    harness.run();
    harness.get_by_label("Disable with dependents");
    assert!(!load_mods_state(&mods_dir).0.off.contains("core_lib"));

    // Confirm Disable with dependents -> both switched off, and Undo restores both!
    harness.get_by_label("Disable with dependents").click();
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
    fs::write(game_dir.join("version.dll"), b"proxy").unwrap();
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

    // Pre-flight Readiness surfaces the runtime error and links straight to Logs!
    harness.get_by_label("Readiness (1)").click();
    harness.run();
    harness.get_by_label("Inspect logs").click();
    harness.run();

    // Prism-style Crash Triage offers one-click Disable mod_beta!
    harness.get_by_label_contains("Crash & Error Triage");
    harness.get_by_label("Disable mod_beta").click();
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

    // 1. Navigate to Home Dashboard -> verify Hero, Storage Breakdown, Featured Mods, and Browse button.
    harness.get_by_label("Home").click();
    harness.run();
    harness.get_by_label("STORAGE BREAKDOWN");
    harness.get_by_label("YOUR MODS");
    harness.get_by_label("Browse Mod Library").click();
    harness.run();
    harness.get_by_label("Alpha Mod (mod_alpha)");

    // 2. Open Preferences -> switch Accent Color to Spire Sapphire and verify callback.
    assert_eq!(harness.state().accent_color(), AccentColor::Emerald);
    harness.get_by_label("Preferences").click();
    harness.run();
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
        .type_text("Disable Alpha");
    harness.run();
    harness.get_by_label("Disable Alpha Mod (mod_alpha)").click();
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
    harness.get_by_label("Command palette").click();
    harness.run();
    let role = egui::accesskit::Role::TextInput;
    harness.get_by_role_and_label(role, "Command search").click();
    harness.run();
    harness
        .get_by_role_and_label(role, "Command search")
        .type_text("stamina_cost");
    harness.run();
    harness
        .get_by_label_contains("Setting: Mod A › stamina_cost")
        .click();
    harness.run();
    harness.get_by_label("stamina_cost");

    // 2. Read-only File Preview inside Inspector -> Files & Logs
    harness.get_by_label("Files & Logs").click();
    harness.run();
    harness.get_by_label("Preview patches/shared.json").click();
    harness.run();
    harness.get_by_label_contains("\"mode\": \"a\"");
    harness.get_by_label("Close file preview").click();
    harness.run();

    // 3. Built-in Conflict Diff Viewer in Data & Conflicts
    harness.get_by_label("Data & Conflicts").click();
    harness.run();
    harness
        .get_by_label("Compare diff (patches/shared.json)")
        .click();
    harness.run();
    harness.get_by_label_contains("added in winner");
    harness.get_by_label("Close diff viewer").click();
    harness.run();

    // 4. Change History & Time Machine records toggles
    harness.get_by_label("Mods").click();
    harness.run();
    harness.get_by_label("Mod A (mod_a)").click();
    harness.run();
    harness.get_by_label("Tools").click();
    harness.run();
    harness.get_by_label("History").click();
    harness.run();
    harness.get_by_label("Switched 'mod_a' OFF");

    // 5. Downloads Shelf scans _downloads/ and spots Gamma Mod as New
    harness.get_by_label("Downloads").click();
    harness.run();
    harness.get_by_label("Gamma Mod");
    harness.get_by_label("Install mod_gamma");

    // 6. Security Auditor records & verifies integrity baseline
    harness.get_by_label("Security").click();
    harness.run();
    harness.get_by_label("Record integrity baseline").click();
    harness.run();
    harness.get_by_label("Verify mod integrity").click();
    harness.run();
    harness.get_by_label_contains("Integrity verified");

    // 7. UI Scale switcher & ? Shortcuts sheet in Preferences
    harness.get_by_label("Preferences").click();
    harness.run();
    harness.get_by_label("110%").click();
    harness.run();
    assert_eq!(harness.state().ui_scale(), UiScale::Comfort110);
    assert_eq!(
        recorded_scales.lock().unwrap().as_slice(),
        &[UiScale::Comfort110]
    );
    // Reset to 100% and open shortcuts sheet cleanly
    harness.get_by_label("100%").click();
    harness.run();
    harness.get_by_label("Open ? cheat-sheet").click();
    harness.run();
    harness.get_by_label("Close shortcuts").click();
    harness.run();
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

    // Open Performance Benchmark straight from Home Dashboard
    harness.get_by_label("Home").click();
    harness.run();
    harness.get_by_label("Performance Benchmark").click();
    harness.run();

    // Verify self-benchmark ran and surfaced measured timings + hot-tick hook
    harness.get_by_label("Performance Self-Benchmark & Expected Game Impact");
    harness.get_by_label("MEASURED LOCAL STARTUP PIPELINE");
    harness.get_by_label_contains("1 tick hook(s)");

    // Re-run benchmark explicitly and verify completion toast
    harness.get_by_label("Run Self-Benchmark").click();
    harness.run();
    harness.get_by_label("Completed local performance self-benchmark.");
    harness.get_by_label("Dismiss").click();
    harness.run();

    // Disable heavy mod directly from the Performance tab and confirm live recalculation
    harness.get_by_label("Disable tick_heavy").click();
    harness.run();
    harness.get_by_label("Enable tick_heavy");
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
            assert!(next.is_newer_than(current));
            Ok(UpdateCheckOutcome::UpdateAvailable(RemoteRelease {
                tag_name: "v0.2.0".to_owned(),
                version: next,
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
            }))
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

    // Startup background check completes and surfaces the header "Update v0.2.0" pill!
    for _ in 0..40 {
        harness.step();
        if harness.query_by_label("Update v0.2.0").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    harness.get_by_label("Update v0.2.0").click();
    harness.run();

    // Verify GitHub repo badge + release title + Download, Verify & Install button
    harness.get_by_label("github.com/fallenclocks/fable-mod-manager");
    harness.get_by_label("Fable Mod Manager 0.2.0");
    harness
        .get_by_label("Download, Verify & Install v0.2.0")
        .click();

    for _ in 0..40 {
        harness.step();
        if harness.query_by_label("Restart & Launch v0.2.0").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // Confirm atomic swap wrote the verified binary and preserved the .old rollback copy
    assert_eq!(fs::read(&fake_exe).unwrap(), b"NEW_BINARY_0_2_0");
    let old_bak = app_dir.join("fable-mod-manager.exe.old");
    assert_eq!(fs::read(&old_bak).unwrap(), b"OLD_BINARY_0_1_0");

    // Click Restart & Launch and confirm backend relaunch hook was invoked
    harness.get_by_label("Restart & Launch v0.2.0").click();
    harness.step();
    assert_eq!(relaunched.lock().unwrap().as_slice(), &[fake_exe]);

    // Toggle startup auto-check off and confirm preference callback fires
    harness
        .get_by_label("Check automatically on startup")
        .click();
    harness.step();
    assert_eq!(auto_pref_events.lock().unwrap().as_slice(), &[false]);
}

/// Opens Tools > Save Guard in a window tall enough to show the whole tab.
fn save_guard_harness(game_dir: &Path, platform: MockPlatform) -> Harness<'static, ModsApp> {
    let mut app = ModsApp::new(Some(game_dir.to_path_buf()), Vec::new(), Box::new(platform));
    app.set_auto_refresh(false);
    let mut harness = Harness::builder()
        .with_size(egui::Vec2::new(1200.0, 1400.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(|ui, app| app.render(ui), app);
    harness.run();
    harness.get_by_label("Tools").click();
    harness.run();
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
    harness.get_by_label("Create save snapshot").click();
    wait_for_text(&mut harness, "The game's own saves are not in this snapshot");

    // 2. A chosen folder is included, and an unreadable file is named.
    harness.get_by_label("Choose game saves folder…").click();
    wait_for_text(&mut harness, "Game saves folder you chose:");
    let busy = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(saves.join("busy.sav"))
        .unwrap();
    harness.get_by_label("Create save snapshot").click();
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
    fs::write(vault.join("slot.bin"), b"mod-new").unwrap();
    fs::write(saves.join("hero.sav"), b"game-new").unwrap();
    harness
        .get_by_label(&format!("Restore {}", snapshot.file_name))
        .click();
    wait_for_text(&mut harness, "They will be restored to:");
    harness.get_by_label("Cancel restore").click();
    harness.run();
    assert_eq!(fs::read(saves.join("hero.sav")).unwrap(), b"game-new");

    harness
        .get_by_label(&format!("Restore {}", snapshot.file_name))
        .click();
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
            ("FableExtMods/_bin/fablex-crashwatch.exe", "MZ watch".to_owned()),
            ("FableExtMods/_bin/fablex.exe", "MZ cli".to_owned()),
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
            "native code",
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
    harness.get_by_label("Import code").click();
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

    harness.get_by_label("Open link for good_mod…").click();
    harness.run();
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

    harness.get_by_label("Open link for good_mod…").click();
    harness.run();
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
        .get_by_label("Confirm install")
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
    harness.get_by_label("Confirm install").click();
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
    harness.get_by_label("Confirm install").click();
    harness.run();
    let report = harness.state().report().unwrap();
    assert_eq!(report.mods[0].version, "2.0.0");
    assert_eq!(saved_link(&mods_dir, "mod_alpha"), link);

    // Edit and remove it in the inspector.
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
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Exported code:")
            .value()
            .unwrap();
        decode_loadout_code(&code).unwrap().source_links.len()
    };

    harness.get_by_label("Share").click();
    harness.run();
    harness.get_by_label("https://example.com/alpha");
    assert!(harness
        .query_by_label("Exported code:")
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

    let mut harness = make_harness(game_dir.clone(), MockPlatform::default());
    harness.run();
    harness.get_by_label("An install didn't finish, so Alpha Mod is not installed right now.");
    let place = kept.join("mod_alpha").display().to_string();
    harness.get_by_label_contains(&place);
    harness.get_by_label("Put Alpha Mod back").click();
    harness.run();
    assert!(mods_dir.join("mod_alpha/manifest.json").is_file());
    harness.get_by_label("Alpha Mod (mod_alpha)");
    assert!(harness.query_by_label_contains("so Alpha Mod is not").is_none());

    harness.get_by_label_contains("so Beta Mod is not");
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
    harness.get_by_label("Import code").click();
    harness.run();

    harness.get_by_label_contains(
        "You already have a loadout named 'Friend's setup', so this one was saved as 'Friend's setup (2)'.",
    );
    harness.get_by_label("Preview: Friend's setup (2)");
    let saved = fablex_install::list_loadouts(&mods_dir);
    assert_eq!(saved.len(), 2);
    assert!(saved.contains(&mine));
}
