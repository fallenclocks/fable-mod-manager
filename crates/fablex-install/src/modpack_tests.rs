//! Tests for opening modpacks.

use tempfile::TempDir;

use super::*;
use crate::{
    apply_full_loadout, export_portable_modpack_zip, export_setup_backup, read_load_order_ids,
    restore_full_snapshot, save_load_order, set_source_url, write_install_marker, ModsState,
    InstallMarker, INCOMING_DIR,
};

fn library(tmp: &TempDir, name: &str) -> PathBuf {
    let mods_dir = tmp.path().join(name).join("FableExtMods");
    fs::create_dir_all(mods_dir.join("_config")).unwrap();
    mods_dir
}

/// Adds a mod that this app installed.
fn add_mod(mods_dir: &Path, id: &str, version: &str, needs: &[&str]) -> PathBuf {
    let dir = mods_dir.join(id);
    fs::create_dir_all(dir.join("assets")).unwrap();
    let needs: BTreeMap<&str, &str> = needs.iter().map(|n| (*n, "*")).collect();
    let manifest = serde_json::json!({
        "schema_version": 1,
        "mod_id": id,
        "name": format!("Name of {id}"),
        "version": version,
        "dependencies": needs,
    });
    fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    fs::write(dir.join("assets/a.txt"), format!("{id} {version}")).unwrap();
    write_install_marker(&dir, &InstallMarker::new(id, "x.zip", "0")).unwrap();
    dir
}

fn turn_off(mods_dir: &Path, ids: &[&str]) {
    let off = ids.iter().map(|id| (*id).to_owned()).collect();
    save_mods_state(mods_dir, &ModsState { off, ..ModsState::default() }).unwrap();
}

fn open(mods_dir: &Path, pack: &Path) -> Result<ModpackPlan, InstallError> {
    prepare_modpack(mods_dir, pack, &ArchiveLimits::default())
}

fn add(plan: ModpackPlan) -> AddedModpack {
    commit_modpack(plan, false, CommitOptions::default()).unwrap()
}

fn off(mods_dir: &Path) -> Vec<String> {
    load_mods_state(mods_dir).0.off.into_iter().collect()
}

fn states(plan: &ModpackPlan) -> Vec<(&str, PackModState)> {
    plan.mods.iter().map(|m| (m.mod_id.as_str(), m.state.clone())).collect()
}

fn ids(library: &Path) -> Vec<String> {
    installed_mods(library).into_keys().collect()
}

/// Everything in the library except the folder for unpacking.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if path.is_dir() && !path.ends_with(INCOMING_DIR) {
            found.extend(snapshot(&path));
        } else if path.is_file() {
            found.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    found
}

/// A pack written by hand.
fn pack(tmp: &TempDir, description: &serde_json::Value, files: &[(&str, &str)]) -> PathBuf {
    let path = tmp.path().join("hand.fmmpack.zip");
    let mut entries = vec![(MODPACK_FILE.to_owned(), description.to_string().into_bytes())];
    entries.extend(files.iter().map(|(n, t)| ((*n).to_owned(), t.as_bytes().to_vec())));
    let _ = fs::remove_file(&path);
    crate::write_zip_entries(&path, &entries).unwrap();
    path
}

/// The friend has `alpha` (off), `bravo` and `charlie`, in their own order and with settings.
fn friend(tmp: &TempDir) -> PathBuf {
    let mods_dir = library(tmp, "friend");
    for id in ["alpha", "bravo", "charlie"] {
        add_mod(&mods_dir, id, "2.0.0", &[]);
    }
    turn_off(&mods_dir, &["alpha", "removed_long_ago"]);
    let order: Vec<String> = ["charlie", "alpha", "bravo"].map(str::to_owned).to_vec();
    save_load_order(&mods_dir, &order, None, None).unwrap();
    fs::write(mods_dir.join("_config/bravo.toml"), "speed = 3\n").unwrap();
    let link = SourceUrl::parse("https://www.example.com/charlie").unwrap();
    set_source_url(&mods_dir.join("charlie"), Some(link)).unwrap();
    mods_dir
}

#[test]
fn a_pack_with_mods_changes_the_setup_only_when_its_loadout_is_applied() {
    let tmp = TempDir::new().unwrap();
    let pack = export_portable_modpack_zip(&friend(&tmp), "Friends", true, true).unwrap();
    assert!(is_modpack(&pack));
    let mine = library(&tmp, "mine");
    add_mod(&mine, "own", "1.0.0", &[]);
    add_mod(&mine, "bravo", "1.0.0", &[]);
    fs::write(mine.join("_config/bravo.toml"), "speed = 1\n").unwrap();
    let before = snapshot(&mine);

    let plan = open(&mine, &pack).unwrap();
    assert_eq!(plan.name, "Friends");
    let other = PackModState::OtherVersion { installed: Some("1.0.0".into()), can_replace: true };
    assert_eq!(
        states(&plan),
        [("alpha", PackModState::New), ("bravo", other), ("charlie", PackModState::New)]
    );
    assert_eq!(plan.mods[0].name, "Name of alpha");
    assert!(plan.problems.is_empty(), "{:?}", plan.problems);
    assert_eq!(snapshot(&mine), before, "looking changes nothing");

    let added = add(plan);
    assert_eq!(added.installed.len(), 2);
    assert_eq!(off(&mine), ["alpha", "charlie"], "new mods wait switched off");
    assert_eq!(fs::read_to_string(mine.join("_config/bravo.toml")).unwrap(), "speed = 1\n");
    assert_eq!(fs::read_to_string(mine.join("bravo/assets/a.txt")).unwrap(), "bravo 1.0.0");
    assert!(read_load_order_ids(&mine).is_none());
    let marker = read_install_marker(&mine.join("charlie")).unwrap();
    assert_eq!(marker.source_url.unwrap().as_str(), "https://www.example.com/charlie");

    let saved = &list_loadouts(&mine)[0];
    assert_eq!(saved.name, "Friends");
    assert_eq!(saved.off.iter().collect::<Vec<_>>(), ["alpha", "own"]);
    let undo = apply_full_loadout(&mine, saved, &ids(&mine)).unwrap();
    assert_eq!(off(&mine), ["alpha", "own"]);
    assert_eq!(read_load_order_ids(&mine).unwrap(), ["charlie", "alpha", "bravo", "own"]);
    assert_eq!(fs::read_to_string(mine.join("_config/bravo.toml")).unwrap(), "speed = 3\n");

    restore_full_snapshot(&mine, &undo).unwrap();
    assert_eq!(off(&mine), ["alpha", "charlie"]);
    assert_eq!(fs::read_to_string(mine.join("_config/bravo.toml")).unwrap(), "speed = 1\n");
}

#[test]
fn versions_are_replaced_only_when_asked_and_only_for_mods_of_this_app() {
    let tmp = TempDir::new().unwrap();
    let pack = export_portable_modpack_zip(&friend(&tmp), "Friends", true, true).unwrap();
    let mine = library(&tmp, "mine");
    add_mod(&mine, "bravo", "1.0.0", &[]);
    let by_hand = add_mod(&mine, "charlie", "1.0.0", &[]);
    fs::remove_file(by_hand.join(INSTALL_MARKER_FILE)).unwrap();
    add_mod(&mine, "alpha", "2.0.0", &[]);

    let plan = open(&mine, &pack).unwrap();
    let can_replace: Vec<bool> = plan
        .mods
        .iter()
        .map(|m| matches!(m.state, PackModState::OtherVersion { can_replace: true, .. }))
        .collect();
    assert_eq!(can_replace, [false, true, false]);
    commit_modpack(plan, true, CommitOptions::default()).unwrap();
    assert_eq!(fs::read_to_string(mine.join("bravo/assets/a.txt")).unwrap(), "bravo 2.0.0");
    assert_eq!(fs::read_to_string(mine.join("charlie/assets/a.txt")).unwrap(), "charlie 1.0.0");
    assert!(off(&mine).is_empty(), "a mod that was on stays on");
}

#[test]
fn a_list_only_pack_names_the_missing_mods_and_keeps_an_existing_loadout() {
    let tmp = TempDir::new().unwrap();
    let pack = export_portable_modpack_zip(&friend(&tmp), "Friends", false, true).unwrap();
    let mine = library(&tmp, "mine");
    crate::save_loadout(&mine, "Friends").unwrap();
    let plan = open(&mine, &pack).unwrap();
    assert!(plan.mods.iter().all(|m| m.state == PackModState::Missing));
    assert_eq!(plan.mods[2].name, "Name of charlie");
    assert_eq!(plan.mods[2].link.as_ref().unwrap().host(), "www.example.com");
    let added = add(plan);
    assert_eq!(added.renamed_from.as_deref(), Some("Friends"));
    assert_eq!(added.loadout.name, "Friends (2)");
    assert_eq!(list_loadouts(&mine).len(), 2);
    assert!(ids(&mine).is_empty());
}

#[test]
fn a_failed_install_leaves_no_trace() {
    let tmp = TempDir::new().unwrap();
    let pack = export_portable_modpack_zip(&friend(&tmp), "Friends", true, true).unwrap();
    let mine = library(&tmp, "mine");
    add_mod(&mine, "own", "1.0.0", &[]);
    for switches in [&["own"][..], &[]] {
        if switches.is_empty() {
            fs::remove_file(mods_state_path(&mine)).unwrap();
        } else {
            turn_off(&mine, switches);
        }
        let before = snapshot(&mine);
        let plan = open(&mine, &pack).unwrap();
        let broken = CommitOptions { fail_before_rename_for_test: true, ..Default::default() };
        commit_modpack(plan, false, broken).unwrap_err();
        assert_eq!(snapshot(&mine), before);
        assert_eq!(fs::read_dir(mine.join(INCOMING_DIR)).unwrap().count(), 0);
    }
}

#[test]
fn problems_are_those_of_the_setup_in_the_pack() {
    let tmp = TempDir::new().unwrap();
    let theirs = library(&tmp, "friend");
    add_mod(&theirs, "needy", "1.0.0", &["base"]);
    let base = add_mod(&theirs, "base", "1.0.0", &[]);
    // Left out of the pack because it has a program in it.
    fs::write(base.join("tool.dll"), b"MZ").unwrap();
    let pack = export_portable_modpack_zip(&theirs, "Friends", true, true).unwrap();
    let mine = library(&tmp, "mine");
    let plan = open(&mine, &pack).unwrap();
    assert_eq!(plan.in_state(|s| *s == PackModState::Missing).count(), 1);
    assert_eq!(plan.problems.len(), 1, "{:?}", plan.problems);
    assert!(plan.problems[0].mods.contains(&"needy".to_owned()));
}

#[test]
fn nothing_in_a_pack_is_trusted() {
    let tmp = TempDir::new().unwrap();
    let mine = library(&tmp, "mine");
    let description = serde_json::json!({
        "schema_version": 1,
        "loadout": {
            "name": "Nice\u{202e}\n pack",
            "pinned_versions": { "good": "1.0.0\u{200b}", "../evil": "1.0.0", "bad_link": "1" },
            "mod_names": { "good": "\u{202e}Good\u{7} mod", "bad_link": "" },
            "configs": { "good": "not [ toml" },
            "source_links": { "good": "https://example.com/a", "bad_link": "http://example.com" },
        },
    });
    let plan = open(&mine, &pack(&tmp, &description, &[])).unwrap();
    assert_eq!(plan.name, "Nice pack");
    assert_eq!(plan.mods.len(), 2);
    assert_eq!((plan.mods[0].name.as_str(), &plan.mods[0].link), ("bad_link", &None));
    assert_eq!((plan.mods[1].name.as_str(), plan.mods[1].version.as_str()), ("Good mod", "1.0.0"));
    assert_eq!((plan.dropped_settings, plan.dropped_links.len()), (1, 1));

    // Program files are shown, whatever the pack says about itself.
    let manifest = r#"{"schema_version":1,"mod_id":"prog","name":"Prog","version":"1.0.0"}"#;
    let files = [("mods/x/manifest.json", manifest), ("mods/x/run.exe", "MZ")];
    let plan = open(&mine, &pack(&tmp, &description, &files)).unwrap();
    let prog = plan.mods.iter().find(|m| m.mod_id == "prog").unwrap();
    assert_eq!((&prog.state, prog.program_files.others.len()), (&PackModState::New, 1));
}

#[test]
fn damaged_and_newer_packs_say_what_to_do() {
    let tmp = TempDir::new().unwrap();
    let mine = library(&tmp, "mine");
    let good = export_portable_modpack_zip(&friend(&tmp), "Friends", true, true).unwrap();
    let before = snapshot(&mine);

    let half = tmp.path().join("half.fmmpack.zip");
    let bytes = fs::read(&good).unwrap();
    fs::write(&half, &bytes[..bytes.len() / 2]).unwrap();
    assert!(is_modpack(&half), "its name says what it is");
    let list = |text: serde_json::Value, files: &[(&str, &str)]| {
        open(&mine, &pack(&tmp, &text, files)).unwrap_err().to_string()
    };
    let empty = serde_json::json!({ "schema_version": 1, "loadout": {} });
    let many: BTreeMap<String, &str> = (0..=MAX_PACK_MODS).map(|n| (format!("m{n}"), "1")).collect();
    let manifest = r#"{"schema_version":1,"mod_id":"twin","name":"Twin","version":"1.0.0"}"#;
    for (message, expected) in [
        (open(&mine, &half).unwrap_err().to_string(), "not downloaded completely"),
        (list(serde_json::json!({ "schema_version": 2 }), &[]), "Update the app"),
        (list(serde_json::json!([1]), &[]), "list of its mods is damaged"),
        (list(serde_json::json!({ "schema_version": 1, "loadout": 4 }), &[]), "is damaged"),
        (list(empty.clone(), &[("mods/a/readme.txt", "")]), "folder 'a' is damaged"),
        (
            list(empty, &[("mods/a/manifest.json", manifest), ("mods/b/manifest.json", manifest)]),
            "same mod twice",
        ),
        (
            list(serde_json::json!({ "schema_version": 1, "loadout": { "pinned_versions": many } }), &[]),
            "more than 2000",
        ),
    ] {
        assert!(message.contains(expected), "{message}");
    }
    assert_eq!(snapshot(&mine), before);
}

#[test]
fn a_pack_of_200_mods_with_large_settings_can_be_made_and_opened() {
    let tmp = TempDir::new().unwrap();
    let theirs = library(&tmp, "friend");
    for n in 0..200 {
        let id = format!("mod_{n:03}");
        add_mod(&theirs, &id, "1.0.0", &[]);
        let settings = format!("note = \"{}\"\n", "x".repeat(2_000));
        fs::write(theirs.join("_config").join(format!("{id}.toml")), settings).unwrap();
    }
    let pack = export_portable_modpack_zip(&theirs, "Big", true, true).unwrap();
    let mine = library(&tmp, "mine");
    let plan = open(&mine, &pack).unwrap();
    assert_eq!(plan.mods.len(), 200);
    assert_eq!(add(plan).installed.len(), 200);
    assert_eq!((ids(&mine).len(), off(&mine).len()), (200, 200));
}

#[test]
fn large_and_empty_files_survive_the_trip() {
    let tmp = TempDir::new().unwrap();
    let theirs = library(&tmp, "friend");
    let dir = add_mod(&theirs, "heavy", "1.0.0", &[]);
    // Zeros shrink a thousandfold, which opening would refuse as an attack.
    fs::write(dir.join("zeros.bin"), vec![0; 300_000]).unwrap();
    fs::write(dir.join("large.bin"), vec![7; 25 * 1024 * 1024]).unwrap();
    fs::write(dir.join("empty.txt"), b"").unwrap();
    let pack = export_portable_modpack_zip(&theirs, "Heavy", true, true).unwrap();
    let mine = library(&tmp, "mine");
    add(open(&mine, &pack).unwrap());
    let size = |name: &str| fs::metadata(mine.join("heavy").join(name)).unwrap().len();
    assert_eq!((size("zeros.bin"), size("empty.txt")), (300_000, 0));
    assert_eq!(size("large.bin"), 25 * 1024 * 1024);
}

#[test]
fn an_order_file_here_gets_the_mods_of_a_pack_without_one() {
    let tmp = TempDir::new().unwrap();
    let theirs = library(&tmp, "friend");
    add_mod(&theirs, "alpha", "1.0.0", &[]);
    let pack = export_portable_modpack_zip(&theirs, "Plain", true, true).unwrap();
    let mine = library(&tmp, "mine");
    add_mod(&mine, "own", "1.0.0", &[]);
    save_load_order(&mine, &["own".to_owned()], None, None).unwrap();
    let added = add(open(&mine, &pack).unwrap());
    apply_full_loadout(&mine, &added.loadout, &ids(&mine)).unwrap();
    assert_eq!(read_load_order_ids(&mine).unwrap(), ["alpha", "own"]);
}

/// A library with everything a backup has to keep.
fn whole_setup(tmp: &TempDir) -> PathBuf {
    let mods_dir = friend(tmp);
    let native = add_mod(&mods_dir, "native", "3.0.0", &[]);
    fs::create_dir_all(native.join("plugins")).unwrap();
    fs::write(native.join("plugins/native.dll"), b"MZ native").unwrap();
    crate::save_loadout(&mods_dir, "Evening").unwrap();
    turn_off(&mods_dir, &["bravo"]);
    crate::save_loadout(&mods_dir, "Morning").unwrap();
    mods_dir
}

#[test]
fn a_whole_setup_survives_the_trip_to_an_empty_pc() {
    let tmp = TempDir::new().unwrap();
    let old = whole_setup(&tmp);
    fs::create_dir_all(old.join("broken")).unwrap();
    fs::write(old.join("broken/manifest.json"), "{").unwrap();
    let backup = export_setup_backup(&old).unwrap();
    assert_eq!(backup.left_out, ["broken"]);
    let name = backup.path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("private-setup-") && name.ends_with(SETUP_BACKUP_ENDING), "{name}");
    assert!(is_modpack(&backup.path) && zip_has(&backup.path, BACKUP_NOTE_FILE));
    assert_eq!(fs::read_dir(old.join("_backups")).unwrap().count(), 1, "nothing half made");

    let new = library(&tmp, "new");
    let before = snapshot(&new);
    let plan = open(&new, &backup.path).unwrap();
    assert!(plan.is_backup() && plan.saved_loadouts() == 2 && plan.damaged_loadouts == 0);
    assert!(plan.mods.iter().all(|m| m.state == PackModState::New));
    assert!(plan.mods.iter().any(|m| m.mod_id == "native" && !m.program_files.is_empty()));
    assert_eq!(snapshot(&new), before, "looking changes nothing");
    let added = add(plan);
    assert_eq!(off(&new), ["alpha", "bravo", "charlie", "native"], "nothing starts by itself");

    apply_full_loadout(&new, &added.loadout, &ids(&new)).unwrap();
    assert_eq!(off(&new), off(&old));
    assert_eq!(read_load_order_ids(&new).unwrap()[..3], ["charlie", "alpha", "bravo"]);
    for file in [
        "native/plugins/native.dll",
        "native/manifest.json",
        "charlie/assets/a.txt",
        "_config/bravo.toml",
    ] {
        assert_eq!(fs::read(new.join(file)).unwrap(), fs::read(old.join(file)).unwrap(), "{file}");
    }
    let link = |dir: &Path| read_install_marker(&dir.join("charlie")).unwrap().source_url;
    assert_eq!(link(&new), link(&old));
    let theirs = list_loadouts(&new);
    for saved in list_loadouts(&old) {
        assert!(theirs.contains(&saved), "{} is back as it was", saved.name);
    }

    // Once more, over the restored setup: no copies of the loadouts.
    add(open(&new, &backup.path).unwrap());
    assert_eq!(list_loadouts(&new).len(), 4, "the two saved ones and one for each restore");
}

#[test]
fn a_backup_brings_back_an_order_that_was_never_changed_by_hand() {
    let tmp = TempDir::new().unwrap();
    let old = library(&tmp, "old");
    add_mod(&old, "alpha", "1.0.0", &[]);
    add_mod(&old, "bravo", "1.0.0", &[]);
    let backup = export_setup_backup(&old).unwrap().path;

    let new = library(&tmp, "new");
    let added = add(open(&new, &backup).unwrap());
    assert_eq!(added.loadout.load_order, ["alpha", "bravo"]);
    apply_full_loadout(&new, &added.loadout, &ids(&new)).unwrap();
    assert!(off(&new).is_empty() && read_load_order_ids(&new).is_none(), "still automatic");

    save_load_order(&old, &["bravo".to_owned(), "alpha".to_owned()], None, None).unwrap();
    let added = add(open(&old, &backup).unwrap());
    apply_full_loadout(&old, &added.loadout, &ids(&old)).unwrap();
    assert_eq!(read_load_order_ids(&old).unwrap(), ["alpha", "bravo"]);
}

#[test]
fn restoring_a_backup_never_replaces_a_newer_mod_unasked_and_keeps_other_loadouts() {
    let tmp = TempDir::new().unwrap();
    let backup = export_setup_backup(&whole_setup(&tmp)).unwrap().path;
    let mine = library(&tmp, "mine");
    add_mod(&mine, "bravo", "9.0.0", &[]);
    crate::save_loadout(&mine, "Evening").unwrap();
    let evening = list_loadouts(&mine).remove(0);
    let before = snapshot(&mine);

    let broken = CommitOptions { fail_before_rename_for_test: true, ..Default::default() };
    commit_modpack(open(&mine, &backup).unwrap(), false, broken).unwrap_err();
    assert_eq!(snapshot(&mine), before, "all or nothing");

    add(open(&mine, &backup).unwrap());
    assert_eq!(fs::read_to_string(mine.join("bravo/assets/a.txt")).unwrap(), "bravo 9.0.0");
    let all = list_loadouts(&mine);
    assert!(all.contains(&evening));
    let names: Vec<&str> = all.iter().map(|l| l.name.as_str()).collect();
    assert!(names.contains(&"Evening (2)") && names.contains(&"Morning"), "{names:?}");
}

#[test]
fn a_damaged_backup_says_so_and_a_pack_brings_no_other_loadouts() {
    let tmp = TempDir::new().unwrap();
    let theirs = whole_setup(&tmp);
    let backup = export_setup_backup(&theirs).unwrap().path;
    let bytes = fs::read(&backup).unwrap();
    let half = tmp.path().join("half.fmmbackup.zip");
    fs::write(&half, &bytes[..bytes.len() / 2]).unwrap();
    let mine = library(&tmp, "mine");
    let said = open(&mine, &half).unwrap_err().to_string();
    assert!(said.contains("This backup can't be opened") && !said.contains("Ask"), "{said}");

    let pack = export_portable_modpack_zip(&theirs, "Friends", true, true).unwrap();
    let plan = open(&mine, &pack).unwrap();
    assert!(!plan.is_backup() && plan.saved_loadouts() == 0);
    assert!(plan.mods.iter().any(|m| m.mod_id == "native" && m.state == PackModState::Missing));
}

#[test]
fn a_share_code_holds_only_the_chosen_loadout() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = whole_setup(&tmp);
    let chosen = list_loadouts(&mods_dir).into_iter().find(|l| l.name == "Morning").unwrap();
    let code = crate::encode_loadout_code(&chosen).unwrap();
    assert_eq!(crate::decode_loadout_code(&code).unwrap(), chosen);
    let text = serde_json::to_string(&crate::decode_loadout_code(&code).unwrap()).unwrap();
    for private in ["Evening", "FableExtMods", tmp.path().file_name().unwrap().to_str().unwrap()] {
        assert!(!text.contains(private), "{private}");
    }
}
