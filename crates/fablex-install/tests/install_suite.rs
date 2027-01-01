//! Comprehensive test suite for `fablex-install` covering every `#286` requirement.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use fablex_install::{
    commit_install, core_dll_path, is_game_running, list_mods, load_mods_state, mods_state_path,
    prepare_install, read_install_marker, remove_mod, set_mod_enabled, set_mods_enabled, ArchiveLimits,
    CommitOptions, InstallError, InstallOutcome, ModLoadState, PlannedPayload, INSTALL_MARKER_FILE,
};
use fablex_scene::ModTrustLevel;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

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

fn build_zip(path: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
    let file = File::create(path).expect("create zip");
    let mut zip = ZipWriter::new(file);
    for &(name, data, unix_mode) in entries {
        let mut opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        if let Some(mode) = unix_mode {
            if (mode & 0o170000) == 0o120000 {
                let target = std::str::from_utf8(data).expect("utf8 symlink target");
                zip.add_symlink(name, target, opts).expect("add_symlink");
                continue;
            }
            opts = opts.unix_permissions(mode);
        }
        zip.start_file(name, opts).expect("start_file");
        zip.write_all(data).expect("write_all");
    }
    zip.finish().expect("finish zip");
}

fn non_internal_entries(mods_dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(mods_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('_') {
            out.push(name);
        }
    }
    out.sort();
    out
}

#[test]
fn all_accepted_archive_layouts_install_to_mod_id() {
    let layouts: &[(&str, &str)] = &[
        ("standard", "layout_mod/manifest.json"),
        ("fableextmods", "FableExtMods/layout_mod/manifest.json"),
        ("root_manifest", "manifest.json"),
        ("one_wrapper_mod", "outer/layout_mod/manifest.json"),
        ("two_wrappers_mod", "w1/w2/layout_mod/manifest.json"),
        (
            "two_wrappers_fableextmods",
            "w1/w2/FableExtMods/layout_mod/manifest.json",
        ),
        ("two_wrappers_root", "w1/w2/manifest.json"),
        ("renamed_folder", "DifferentFolderName/manifest.json"),
    ];

    let mf = sample_manifest("layout_mod", "Layout Mod", "1.0.0");

    for (case, manifest_entry) in layouts {
        let tmp = TempDir::new().expect("tempdir");
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();
        let zip_path = tmp.path().join(format!("{case}.zip"));
        build_zip(&zip_path, &[(manifest_entry, mf.as_bytes(), None)]);

        let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).expect(case);
        let outcome = commit_install(plan, CommitOptions::default()).expect(case);
        match outcome {
            InstallOutcome::Mods(mods) => {
                assert_eq!(mods.len(), 1, "case {case}");
                assert_eq!(mods[0].mod_id, "layout_mod", "case {case}");
            }
            other => panic!("expected Mods outcome for {case}, got {other:?}"),
        }
        let target = mods_dir.join("layout_mod");
        assert!(target.join("manifest.json").is_file(), "case {case}");
        assert!(target.join(INSTALL_MARKER_FILE).is_file(), "case {case}");
    }
}

#[test]
fn two_mod_archive_and_layout_only_fomod_install_both() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let mf_a = sample_manifest("mod_alpha", "Alpha", "1.0.0");
    let mf_b = sample_manifest("mod_beta", "Beta", "2.1.0");
    let layout_fomod = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <moduleName>Bundle</moduleName>
  <requiredInstallFiles>
    <folder source="mod_alpha" destination="mod_alpha" priority="0"/>
  </requiredInstallFiles>
</config>"#;

    let zip_path = tmp.path().join("bundle.zip");
    build_zip(
        &zip_path,
        &[
            ("mod_alpha/manifest.json", mf_a.as_bytes(), None),
            ("mod_beta/manifest.json", mf_b.as_bytes(), None),
            (
                "fomod/info.xml",
                b"<fomod><Name>Bundle</Name></fomod>",
                None,
            ),
            ("fomod/ModuleConfig.xml", layout_fomod.as_bytes(), None),
        ],
    );

    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    let outcome = commit_install(plan, CommitOptions::default()).unwrap();
    let InstallOutcome::Mods(mods) = outcome else {
        panic!("expected Mods");
    };
    assert_eq!(mods.len(), 2);
    assert!(mods_dir.join("mod_alpha/manifest.json").is_file());
    assert!(mods_dir.join("mod_beta/manifest.json").is_file());
    assert!(!mods_dir.join("fomod").exists());
}

#[test]
fn choice_fomod_runtime_zip_and_7z_rar_are_refused() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    // 1. Choice FOMOD
    let choice_fomod = r#"<config>
  <moduleName>Choices</moduleName>
  <installSteps>
    <installStep name="Pick">
      <optionalFileGroups>
        <group name="Opt" type="SelectExactlyOne">
          <plugins><plugin name="Option A"/></plugins>
        </group>
      </optionalFileGroups>
    </installStep>
  </installSteps>
</config>"#;
    let mf = sample_manifest("choice_mod", "Choice", "1.0.0");
    let fomod_zip = tmp.path().join("fomod_choice.zip");
    build_zip(
        &fomod_zip,
        &[
            ("choice_mod/manifest.json", mf.as_bytes(), None),
            ("fomod/ModuleConfig.xml", choice_fomod.as_bytes(), None),
        ],
    );
    let err = prepare_install(&mods_dir, &fomod_zip, &ArchiveLimits::default()).unwrap_err();
    assert!(matches!(err, InstallError::FomodWithChoices(_)), "{err}");

    // 2. Runtime zip
    let rt_zip = tmp.path().join("FableExt-0.1.0-win64.zip");
    build_zip(
        &rt_zip,
        &[
            ("version.dll", b"MZ", None),
            ("FableExtMods/_bin/fablex_core.dll", b"MZ", None),
        ],
    );
    let err = prepare_install(&mods_dir, &rt_zip, &ArchiveLimits::default()).unwrap_err();
    assert!(matches!(err, InstallError::RuntimeArchive(_)), "{err}");

    // 3. .7z and .rar files that end after their first bytes
    let seven_z = tmp.path().join("mod.7z");
    fs::write(&seven_z, [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]).unwrap();
    let err = prepare_install(&mods_dir, &seven_z, &ArchiveLimits::default()).unwrap_err();
    assert!(
        matches!(
            err,
            InstallError::DamagedArchive { .. }
        ),
        "{err}"
    );

    let rar = tmp.path().join("mod.rar");
    fs::write(&rar, [0x52, 0x61, 0x72, 0x21, 0x1A, 0x07]).unwrap();
    let err = prepare_install(&mods_dir, &rar, &ArchiveLimits::default()).unwrap_err();
    assert!(
        matches!(
            err,
            InstallError::DamagedArchive { .. }
        ),
        "{err}"
    );

    assert!(non_internal_entries(&mods_dir).is_empty());
}

#[test]
fn hostile_archives_refused_and_write_nothing_outside_incoming() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    let mf = sample_manifest("evil_mod", "Evil", "1.0.0");

    type ZipEntry<'a> = (&'a str, &'a [u8], Option<u32>);
    let cases: Vec<(&str, Vec<ZipEntry<'_>>)> = vec![
        (
            "dotdot",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("../escape.txt", b"boom", None),
            ],
        ),
        (
            "abs_posix",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("/etc/evil.txt", b"boom", None),
            ],
        ),
        (
            "abs_win",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                (r"\Windows\evil.dll", b"boom", None),
            ],
        ),
        (
            "drive_letter",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("C:/evil.txt", b"boom", None),
            ],
        ),
        (
            "ads_stream",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("evil_mod/readme.txt:hidden", b"boom", None),
            ],
        ),
        (
            "reserved_nul",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("evil_mod/NUL.txt", b"boom", None),
            ],
        ),
        (
            "trailing_dot",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("evil_mod/file.", b"boom", None),
            ],
        ),
        (
            "symlink",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("evil_mod/link", b"target", Some(0o120777)),
            ],
        ),
        (
            "case_collision_file",
            vec![
                ("evil_mod/manifest.json", mf.as_bytes(), None),
                ("evil_mod/Readme.txt", b"a", None),
                ("evil_mod/readme.txt", b"b", None),
            ],
        ),
        (
            "case_collision_dir",
            vec![
                ("Evil_Mod/manifest.json", mf.as_bytes(), None),
                ("evil_mod/extra.txt", b"b", None),
            ],
        ),
    ];

    for (name, entries) in cases {
        let zip_path = tmp.path().join(format!("{name}.zip"));
        build_zip(&zip_path, &entries);
        let err = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default())
            .expect_err(&format!("case {name} must fail"));
        assert!(
            matches!(err, InstallError::UnsafeArchive { .. }),
            "case {name}: unexpected error {err}"
        );
        assert!(
            non_internal_entries(&mods_dir).is_empty(),
            "case {name} wrote files outside _incoming"
        );
    }

    // Entry-count bomb
    let count_zip = tmp.path().join("count_bomb.zip");
    {
        let file = File::create(&count_zip).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for i in 0..12 {
            zip.start_file(format!("m/f{i}.txt"), opts).unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.finish().unwrap();
    }
    let small_limits = ArchiveLimits {
        max_entries: 10,
        max_unpacked_bytes: 1024 * 1024,
        max_compression_ratio: 100.0,
        ratio_min_bytes: 64 * 1024,
    };
    let err = prepare_install(&mods_dir, &count_zip, &small_limits).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("12") && msg.contains("10"),
        "count bomb msg: {msg}"
    );
    assert!(non_internal_entries(&mods_dir).is_empty());

    // Size bomb
    let size_zip = tmp.path().join("size_bomb.zip");
    let big_payload = vec![b'A'; 4096];
    build_zip(&size_zip, &[("m/big.bin", &big_payload, None)]);
    let tiny_size_limits = ArchiveLimits {
        max_entries: 100,
        max_unpacked_bytes: 2048,
        max_compression_ratio: 1000.0,
        ratio_min_bytes: 64 * 1024,
    };
    let err = prepare_install(&mods_dir, &size_zip, &tiny_size_limits).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("4096") && msg.contains("2048"),
        "size bomb msg: {msg}"
    );
    assert!(non_internal_entries(&mods_dir).is_empty());

    // Compression-ratio bomb (256 KiB of zeroes compresses > 500x under deflate)
    let ratio_zip = tmp.path().join("ratio_bomb.zip");
    let zeroes = vec![0u8; 256 * 1024];
    build_zip(&ratio_zip, &[("m/zeros.bin", &zeroes, None)]);
    let err = prepare_install(&mods_dir, &ratio_zip, &ArchiveLimits::default()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("100.0x"), "ratio bomb msg: {msg}");
    assert!(non_internal_entries(&mods_dir).is_empty());
}

#[test]
fn injected_failure_before_rename_preserves_old_version() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    // Install v1.0.0 first.
    let v1_zip = tmp.path().join("v1.zip");
    build_zip(
        &v1_zip,
        &[
            (
                "my_mod/manifest.json",
                sample_manifest("my_mod", "My Mod", "1.0.0").as_bytes(),
                None,
            ),
            ("my_mod/data.txt", b"v1-content", None),
        ],
    );
    let plan1 = prepare_install(&mods_dir, &v1_zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan1, CommitOptions::default()).unwrap();

    // Try updating to v2.0.0 with injected failure before rename.
    let v2_zip = tmp.path().join("v2.zip");
    build_zip(
        &v2_zip,
        &[
            (
                "my_mod/manifest.json",
                sample_manifest("my_mod", "My Mod", "2.0.0").as_bytes(),
                None,
            ),
            ("my_mod/data.txt", b"v2-content", None),
        ],
    );
    let plan2 = prepare_install(&mods_dir, &v2_zip, &ArchiveLimits::default()).unwrap();
    let err = commit_install(
        plan2,
        CommitOptions {
            force: false,
            fail_before_rename_for_test: true,
        },
    )
    .unwrap_err();
    assert!(matches!(err, InstallError::InjectedBeforeRename));

    // Old version untouched and no extra folder created.
    assert_eq!(
        fs::read_to_string(mods_dir.join("my_mod/data.txt")).unwrap(),
        "v1-content"
    );
    assert_eq!(non_internal_entries(&mods_dir), vec!["my_mod"]);
    // Incoming staging dir cleaned up.
    let incoming_entries: Vec<_> = fs::read_dir(mods_dir.join("_incoming")).unwrap().collect();
    assert!(incoming_entries.is_empty());
}

#[test]
fn update_preserves_user_config_and_marker_guards_unmanaged_mods() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(mods_dir.join("_config")).unwrap();
    let cfg_path = mods_dir.join("_config/my_mod.toml");
    fs::write(&cfg_path, "difficulty = 3\n").unwrap();

    // Install v1 via built-in installer.
    let v1_zip = tmp.path().join("v1.zip");
    build_zip(
        &v1_zip,
        &[(
            "my_mod/manifest.json",
            sample_manifest("my_mod", "My Mod", "1.0.0").as_bytes(),
            None,
        )],
    );
    let plan1 = prepare_install(&mods_dir, &v1_zip, &ArchiveLimits::default()).unwrap();
    commit_install(plan1, CommitOptions::default()).unwrap();
    assert!(read_install_marker(&mods_dir.join("my_mod")).is_some());

    // Update to v2 succeeds and keeps _config/my_mod.toml.
    let v2_zip = tmp.path().join("v2.zip");
    build_zip(
        &v2_zip,
        &[(
            "my_mod/manifest.json",
            sample_manifest("my_mod", "My Mod", "2.0.0").as_bytes(),
            None,
        )],
    );
    let plan2 = prepare_install(&mods_dir, &v2_zip, &ArchiveLimits::default()).unwrap();
    if let PlannedPayload::Mods { mods, .. } = &plan2.payload {
        assert_eq!(mods[0].existing_version.as_deref(), Some("1.0.0"));
        assert!(mods[0].existing_has_marker);
    } else {
        panic!("expected Mods");
    }
    let outcome = commit_install(plan2, CommitOptions::default()).unwrap();
    let InstallOutcome::Mods(recs) = outcome else {
        panic!("expected Mods");
    };
    assert_eq!(recs[0].replaced_version.as_deref(), Some("1.0.0"));
    assert_eq!(fs::read_to_string(&cfg_path).unwrap(), "difficulty = 3\n");

    // Now simulate an unmanaged (hand-copied or MO2-deployed) mod without .fablex-install.json.
    let unmanaged_dir = mods_dir.join("manual_mod");
    fs::create_dir_all(&unmanaged_dir).unwrap();
    fs::write(
        unmanaged_dir.join("manifest.json"),
        sample_manifest("manual_mod", "Manual", "1.0.0"),
    )
    .unwrap();

    // Refused to remove without --force.
    let err = remove_mod(&mods_dir, "manual_mod", false).unwrap_err();
    assert!(matches!(err, InstallError::UnmanagedMod { .. }), "{err}");
    assert!(unmanaged_dir.is_dir());

    // Refused to replace without --force.
    let manual_v2 = tmp.path().join("manual_v2.zip");
    build_zip(
        &manual_v2,
        &[(
            "manual_mod/manifest.json",
            sample_manifest("manual_mod", "Manual", "2.0.0").as_bytes(),
            None,
        )],
    );
    let plan_m = prepare_install(&mods_dir, &manual_v2, &ArchiveLimits::default()).unwrap();
    let err = commit_install(plan_m, CommitOptions::default()).unwrap_err();
    assert!(matches!(err, InstallError::UnmanagedMod { .. }), "{err}");

    // Allowed with --force.
    let plan_m2 = prepare_install(&mods_dir, &manual_v2, &ArchiveLimits::default()).unwrap();
    commit_install(
        plan_m2,
        CommitOptions {
            force: true,
            fail_before_rename_for_test: false,
        },
    )
    .unwrap();
    assert!(read_install_marker(&unmanaged_dir).is_some());
    remove_mod(&mods_dir, "manual_mod", false).unwrap();
    assert!(!unmanaged_dir.exists());
}

/// Runs a copy of this test program from `_bin/fablex_core.dll`, so Windows maps that file as a
/// loaded image exactly as it does for the game. Kill the child to simulate a crash.
fn spawn_fake_game(mods_dir: &Path) -> std::process::Child {
    use std::io::BufRead as _;
    let dll = core_dll_path(mods_dir);
    fs::create_dir_all(dll.parent().unwrap()).unwrap();
    fs::copy(std::env::current_exe().unwrap(), &dll).unwrap();
    let mut child = std::process::Command::new(&dll)
        .args(["--exact", "fake_game_process", "--nocapture"])
        .env("FABLEX_TEST_FAKE_GAME", "1")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn fake game");
    let reader = std::io::BufReader::new(child.stdout.take().unwrap());
    let started = reader
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains("GAME RUNNING"));
    assert!(started, "fake game exited before it started");
    child
}

/// Helper process body for [`spawn_fake_game`]; does nothing in a normal test run.
#[test]
fn fake_game_process() {
    if std::env::var_os("FABLEX_TEST_FAKE_GAME").is_some() {
        println!("GAME RUNNING");
        let _ = std::io::stdout().flush();
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}

#[test]
fn running_game_refuses_install_update_and_remove_until_it_dies() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    let zip_path = tmp.path().join("m.zip");
    build_zip(
        &zip_path,
        &[(
            "locked_mod/manifest.json",
            sample_manifest("locked_mod", "Locked", "1.0.0").as_bytes(),
            None,
        )],
    );
    // No runtime DLL yet: not running.
    assert!(!is_game_running(&mods_dir));
    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();
    let staged_update = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();

    let mut game = spawn_fake_game(&mods_dir);
    let running = is_game_running(&mods_dir);
    let install = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default());
    let update = commit_install(staged_update, CommitOptions::default());
    let remove = remove_mod(&mods_dir, "locked_mod", false);
    let switched = set_mod_enabled(&mods_dir, "locked_mod", false);
    let report = list_mods(&mods_dir).unwrap();
    // End the process abruptly, as a crash would, before asserting so it never outlives the test.
    game.kill().expect("kill fake game");
    let _ = game.wait();

    assert!(running);
    assert!(matches!(install, Err(InstallError::GameRunning)));
    assert!(matches!(update, Err(InstallError::GameRunning)));
    assert!(matches!(remove, Err(InstallError::GameRunning)));
    // Switching still works while the game runs.
    assert!(switched.unwrap());
    assert!(report.game_running);
    assert_eq!(report.mods[0].state, ModLoadState::OffByPlayer);

    assert!(!is_game_running(&mods_dir));
    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();
    remove_mod(&mods_dir, "locked_mod", false).unwrap();
    assert!(!mods_dir.join("locked_mod").exists());
}

/// Play Vanilla starts the game without FableExt, so only the game program itself is in use.
#[cfg(windows)]
#[test]
fn game_started_without_fableext_also_refuses_install_update_and_remove() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();
    let zip_path = tmp.path().join("m.zip");
    build_zip(
        &zip_path,
        &[(
            "locked_mod/manifest.json",
            sample_manifest("locked_mod", "Locked", "1.0.0").as_bytes(),
            None,
        )],
    );
    let exe = tmp.path().join("Fable.exe");
    let ping = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/PING.EXE");
    fs::copy(ping, &exe).unwrap();
    // The game is installed but closed.
    assert!(!is_game_running(&mods_dir));
    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();
    let staged_update = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();

    let mut game = std::process::Command::new(&exe)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let running = is_game_running(&mods_dir);
    let install = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default());
    let update = commit_install(staged_update, CommitOptions::default());
    let remove = remove_mod(&mods_dir, "locked_mod", false);
    let report = list_mods(&mods_dir).unwrap();
    game.kill().expect("kill fake game");
    let _ = game.wait();

    assert!(running);
    assert!(matches!(install, Err(InstallError::GameRunning)));
    assert!(matches!(update, Err(InstallError::GameRunning)));
    assert!(matches!(remove, Err(InstallError::GameRunning)));
    assert!(report.game_running);

    assert!(!is_game_running(&mods_dir));
    remove_mod(&mods_dir, "locked_mod", false).unwrap();
}

#[test]
fn switches_use_the_list_fableext_reads_and_removal_cleans_it() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    let zip_path = tmp.path().join("m.zip");
    fs::create_dir_all(mods_dir.join("_config")).unwrap();
    build_zip(
        &zip_path,
        &[(
            "mod_a/manifest.json",
            sample_manifest("mod_a", "A", "1.0.0").as_bytes(),
            None,
        )],
    );
    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();

    // A list as the in-game F10 page writes it shows up in the library.
    let list = mods_dir.join("_config/disabled_mods.toml");
    fs::write(
        &list,
        "# Managed by FableExt Mod Settings (F10). Mods listed here stay disabled at boot.\ndisabled = [\n    \"mod_a\",\n    \"other_mod\",\n]\n",
    )
    .unwrap();
    assert_eq!(
        list_mods(&mods_dir).unwrap().mods[0].state,
        ModLoadState::OffByPlayer
    );

    let disabled = || -> Vec<String> {
        let doc: toml::Table = toml::from_str(&fs::read_to_string(&list).unwrap()).unwrap();
        doc["disabled"].clone().try_into().unwrap()
    };
    assert!(set_mod_enabled(&mods_dir, "mod_a", true).unwrap());
    // Several at once: what is not installed is skipped, the rest is saved.
    let ids = ["mod_a", "not_there", "../escape"].map(str::to_owned);
    assert_eq!(set_mods_enabled(&mods_dir, &ids, false).unwrap(), 1);
    assert_eq!(disabled(), ["mod_a", "other_mod"]);
    assert_eq!(set_mods_enabled(&mods_dir, &ids, true).unwrap(), 1);
    assert_eq!(disabled(), ["other_mod"]);
    assert!(set_mod_enabled(&mods_dir, "mod_a", false).unwrap());
    assert_eq!(disabled(), ["mod_a", "other_mod"]);

    remove_mod(&mods_dir, "mod_a", false).unwrap();
    assert_eq!(disabled(), ["other_mod"]);
    assert!(!mods_dir.join("_config/fablex_mods.json").exists());
}

#[test]
fn spaces_and_non_ascii_paths_install_cleanly() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp
        .path()
        .join("My Fable Game — 日本語")
        .join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let zip_dir = tmp.path().join("Downloads — héllo world");
    fs::create_dir_all(&zip_dir).unwrap();
    let zip_path = zip_dir.join("Über Mod v1.0 (test).zip");
    build_zip(
        &zip_path,
        &[
            (
                "unicode_mod/manifest.json",
                sample_manifest("unicode_mod", "Über Mod 日本語", "1.0.0").as_bytes(),
                None,
            ),
            (
                "unicode_mod/assets/readme — café.txt",
                "hello café".as_bytes(),
                None,
            ),
        ],
    );

    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();
    assert!(mods_dir.join("unicode_mod/manifest.json").is_file());
    assert!(mods_dir
        .join("unicode_mod/assets/readme — café.txt")
        .is_file());

    // Also test folder install with spaces & non-ASCII.
    let src_folder = zip_dir.join("Folder Mod — élan");
    fs::create_dir_all(&src_folder).unwrap();
    fs::write(
        src_folder.join("manifest.json"),
        sample_manifest("folder_mod", "Folder Mod", "1.2.3"),
    )
    .unwrap();
    let plan_f = prepare_install(&mods_dir, &src_folder, &ArchiveLimits::default()).unwrap();
    commit_install(plan_f, CommitOptions::default()).unwrap();
    assert!(mods_dir.join("folder_mod/manifest.json").is_file());
}

#[test]
fn id_table_zip_validated_and_installed_and_invalid_refused() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let valid_table = fablex_addrlib::testing::sample_table_json();
    let valid_zip = tmp.path().join("fablex-ids-v1.zip");
    build_zip(
        &valid_zip,
        &[(
            "FableExtMods/_bin/fablex-ids.json",
            valid_table.as_bytes(),
            None,
        )],
    );

    let plan = prepare_install(&mods_dir, &valid_zip, &ArchiveLimits::default()).unwrap();
    assert!(matches!(plan.payload, PlannedPayload::IdTable(_)));
    let outcome = commit_install(plan, CommitOptions::default()).unwrap();
    assert!(matches!(outcome, InstallOutcome::IdTable { .. }));
    assert!(mods_dir.join("_bin/fablex-ids.json").is_file());

    // Invalid ID table JSON refused.
    let bad_zip = tmp.path().join("bad-ids.zip");
    build_zip(
        &bad_zip,
        &[(
            "FableExtMods/_bin/fablex-ids.json",
            b"{ \"format\": 999 }",
            None,
        )],
    );
    let err = prepare_install(&mods_dir, &bad_zip, &ArchiveLimits::default()).unwrap_err();
    assert!(matches!(err, InstallError::InvalidIdTable { .. }), "{err}");
}

#[test]
fn id_table_from_a_later_fableext_installs_with_its_own_signature_only() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    let bin = mods_dir.join("_bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("fablex-ids.json.sig"), "of the table before").unwrap();
    let table = fablex_addrlib::testing::sample_table_json().replacen('{', r#"{"later": 1,"#, 1);

    let install = |files: &[(&str, &[u8], Option<u32>)]| {
        let zip = tmp.path().join("ids.zip");
        build_zip(&zip, files);
        let plan = prepare_install(&mods_dir, &zip, &ArchiveLimits::default()).unwrap();
        commit_install(plan, CommitOptions::default()).unwrap();
    };
    let json = "FableExtMods/_bin/fablex-ids.json";
    install(&[(json, table.as_bytes(), None)]);
    assert_eq!(fs::read_to_string(bin.join("fablex-ids.json")).unwrap(), table);
    assert!(!bin.join("fablex-ids.json.sig").exists(), "the old signature is not kept");

    install(&[
        (json, table.as_bytes(), None),
        ("FableExtMods/_bin/fablex-ids.json.sig", b"its own", None),
    ]);
    assert_eq!(fs::read(bin.join("fablex-ids.json.sig")).unwrap(), b"its own");
}

#[test]
fn mods_state_unknown_keys_and_truncated_file_handled_gracefully() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(mods_dir.join("_config")).unwrap();

    // Unknown key + unknown mod ID: no warning, valid state.
    fs::write(
        mods_state_path(&mods_dir),
        "disabled = [\"ghost_mod\"]\nfuture_flag = true\n",
    )
    .unwrap();
    let (state, warn) = load_mods_state(&mods_dir);
    assert!(warn.is_none(), "unexpected warning: {warn:?}");
    assert!(state.off.contains("ghost_mod"));

    // Truncated / corrupt TOML: warning + empty state.
    fs::write(mods_state_path(&mods_dir), "disabled = [").unwrap();
    let (state, warn) = load_mods_state(&mods_dir);
    assert!(warn.is_some());
    assert!(state.off.is_empty());
}

#[test]
fn only_plugins_in_the_manifest_count_as_loaded_code() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let zip_path = tmp.path().join("native.zip");
    build_zip(
        &zip_path,
        &[
            (
                "native_mod/manifest.json",
                br#"{"schema_version":1,"mod_id":"native_mod","name":"Native","version":"1.0.0","tiers":{"plugins":["plugins/main.dll"]}}"#,
                None,
            ),
            ("native_mod/plugins/main.dll", b"MZ-stub", None),
            ("native_mod/plugins/helper.dll", b"MZ-stub", None),
            (
                "quiet_mod/manifest.json",
                sample_manifest("quiet_mod", "Quiet", "1.0.0").as_bytes(),
                None,
            ),
            ("quiet_mod/plugins/lone.dll", b"MZ-stub", None),
            ("quiet_mod/plugins/readme.txt", b"text", None),
            ("quiet_mod/tools/deep/Setup.EXE", b"MZ-stub", None),
            ("quiet_mod/hook.asi", b"MZ-stub", None),
        ],
    );

    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    let PlannedPayload::Mods { mods, .. } = &plan.payload else {
        panic!("expected Mods");
    };
    let find = |id: &str| mods.iter().find(|m| m.manifest.mod_id == id).unwrap();
    let native = find("native_mod");
    assert!(native.has_native_files);
    assert_eq!(native.trust_level, ModTrustLevel::Native);
    assert_eq!(native.program_files.loaded, ["plugins/main.dll"]);
    assert_eq!(native.program_files.others, ["plugins/helper.dll"]);
    let quiet = find("quiet_mod");
    assert!(!quiet.has_native_files);
    assert_eq!(quiet.trust_level, ModTrustLevel::Sandboxed);
    assert!(quiet.program_files.loaded.is_empty());
    let others = ["hook.asi", "plugins/lone.dll", "tools/deep/Setup.EXE"];
    assert_eq!(quiet.program_files.others, others);

    // The installed mods say the same.
    commit_install(plan, CommitOptions::default()).unwrap();
    let report = list_mods(&mods_dir).unwrap();
    let quiet = report.mods.iter().find(|m| m.mod_id == "quiet_mod").unwrap();
    assert_eq!(quiet.trust_level, ModTrustLevel::Sandboxed);
    assert_eq!(quiet.program_files.others, others);
}

#[cfg(windows)]
#[test]
fn motw_propagated_from_zip_to_extracted_dll_on_windows() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    fs::create_dir_all(&mods_dir).unwrap();

    let zip_path = tmp.path().join("downloaded_native.zip");
    build_zip(
        &zip_path,
        &[
            (
                "motw_mod/manifest.json",
                sample_manifest("motw_mod", "MOTW", "1.0.0").as_bytes(),
                None,
            ),
            ("motw_mod/plugins/test.dll", b"MZ-stub", None),
        ],
    );

    let mut ads_src = zip_path.as_os_str().to_os_string();
    ads_src.push(":Zone.Identifier");
    let zone_bytes = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    if fs::write(PathBuf::from(&ads_src), zone_bytes).is_err() {
        // Non-NTFS test volume: skip gracefully.
        return;
    }

    let plan = prepare_install(&mods_dir, &zip_path, &ArchiveLimits::default()).unwrap();
    commit_install(plan, CommitOptions::default()).unwrap();

    let dll_path = mods_dir.join("motw_mod/plugins/test.dll");
    let mut ads_dst = dll_path.as_os_str().to_os_string();
    ads_dst.push(":Zone.Identifier");
    let propagated = fs::read(PathBuf::from(ads_dst)).expect("Zone.Identifier on extracted DLL");
    assert_eq!(propagated, zone_bytes);
}

/// Writes a mod whose manifest has `extra` in it, such as `"conflicts":{"b":"*"}`.
fn write_mod(mods_dir: &Path, id: &str, extra: &str) {
    let dir = mods_dir.join(id);
    fs::create_dir_all(&dir).unwrap();
    let manifest =
        format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0"{extra}}}"#);
    fs::write(dir.join("manifest.json"), manifest).unwrap();
}

/// FableExt keeps the first of two mods that cannot be used together, so the list must too.
#[test]
fn of_two_mods_that_do_not_work_together_only_the_later_is_left_out() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = tmp.path().join("FableExtMods");
    write_mod(&mods_dir, "summer", r#","conflicts":{"winter":"*"}"#);
    write_mod(&mods_dir, "winter", "");
    write_mod(&mods_dir, "needs_winter", r#","dependencies":{"winter":"*"}"#);
    let states = || -> BTreeMap<String, String> {
        let mods = list_mods(&mods_dir).unwrap().mods;
        mods.into_iter()
            .map(|m| match m.state {
                ModLoadState::NotLoaded { code, .. } => (m.mod_id, code),
                other => (m.mod_id, other.short_label().to_owned()),
            })
            .collect()
    };
    let expect = |all: [(&str, &str); 3]| all.map(|(a, b)| (a.to_owned(), b.to_owned())).into();

    assert_eq!(states(), expect([("needs_winter", "FX-E102"), ("summer", "on"), ("winter", "FX-E209")]));
    let mods = list_mods(&mods_dir).unwrap().mods;
    let summer = mods.iter().find(|m| m.mod_id == "summer").unwrap();
    assert_eq!(summer.diagnostics[0].severity, "warning", "it still says what it does not work with");

    // The order decides which one stays.
    let order: Vec<String> = ["winter", "needs_winter", "summer"].map(str::to_owned).to_vec();
    fablex_install::save_load_order(&mods_dir, &order, None, None).unwrap();
    assert_eq!(states(), expect([("needs_winter", "on"), ("summer", "FX-E209"), ("winter", "on")]));

    // Without the first, the other one loads.
    set_mod_enabled(&mods_dir, "winter", false).unwrap();
    set_mod_enabled(&mods_dir, "needs_winter", false).unwrap();
    assert_eq!(states()["summer"], "on");
}

#[test]
fn switching_a_mod_on_lets_it_load_again_after_its_plugin_crashed_the_game() {
    use fablex_scene::plugin_crashes::{PluginCrash, PluginCrashes};

    let game = TempDir::new().unwrap();
    let mods_dir = game.path().join("FableExtMods");
    let ids = ["mod_a", "mod_b", "mod_c"].map(str::to_owned);
    let mut crashes = PluginCrashes::default();
    for id in &ids {
        fs::create_dir_all(mods_dir.join(id)).unwrap();
        let crash = PluginCrash {
            digest: "1".to_owned(),
            report: "crash_report_1.zip".to_owned(),
            site: "on_tick".to_owned(),
        };
        crashes.set_aside.insert(id.clone(), crash);
    }
    crashes.save(&mods_dir).unwrap();
    let left_out = || -> Vec<String> {
        PluginCrashes::load(&mods_dir).set_aside.into_keys().collect()
    };

    assert!(set_mod_enabled(&mods_dir, "mod_a", false).unwrap());
    assert_eq!(left_out(), ids);
    assert!(set_mod_enabled(&mods_dir, "mod_a", true).unwrap());
    assert_eq!(left_out(), ["mod_b", "mod_c"]);

    // Of several at once, only the one that was off is tried again.
    assert!(set_mod_enabled(&mods_dir, "mod_b", false).unwrap());
    assert_eq!(set_mods_enabled(&mods_dir, &ids, true).unwrap(), 3);
    assert_eq!(left_out(), ["mod_c"]);
}
