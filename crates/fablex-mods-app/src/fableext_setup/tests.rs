use super::*;
use crate::launcher::{is_vanilla_bypassed, prepare_launch_mode, LaunchMode};
use crate::updater::Sha256;
use std::os::windows::fs::OpenOptionsExt;
use std::sync::Mutex;
use tempfile::TempDir;

const OLD: &str = "v0.1.0-alpha.1";
const NEW: &str = "v0.1.0-alpha.2";

fn sha(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize_hex()
}

type Entries = Vec<(String, Vec<u8>)>;

/// The layout `release.yml` in fable-ext asserts for the runtime zip.
fn runtime_entries(tag: &str) -> Entries {
    let mut entries: Entries = [
        ("version.dll", format!("MZ FABLEX_PROXY_BOOT {tag}")),
        ("FableExtMods/_bin/fablex_core.dll", format!("MZ core {tag}")),
        ("FableExtMods/_bin/fablex-crashwatch.exe", format!("MZ watch {tag}")),
        ("FableExtMods/_bin/fablex.exe", format!("MZ cli {tag}")),
        ("FableExtMods/_bin/fablex-ids.bundled.json", format!("{{\"for\":\"{tag}\"}}")),
        ("FableExtMods/Run-FableExt-Doctor.cmd", format!("rem {tag}")),
        ("FableExtMods/Start-FableExt-SafeMode.cmd", format!("rem safe {tag}")),
        ("FableExtMods/_config/fablex.example.toml", format!("# {tag}")),
        ("FableExtMods/licenses/LICENSE-MPL-2.0", "license".to_owned()),
        ("FableExtMods/licenses/THIRD-PARTY-NOTICES.html", format!("<p>{tag}</p>")),
        ("fallback-winhttp/winhttp.dll", format!("MZ FABLEX_PROXY_BOOT http {tag}")),
        ("INSTALL.txt", format!("FableExt ({tag}) - Windows x64 Runtime Installation\n====\n")),
    ]
    .into_iter()
    .map(|(name, text)| (name.to_owned(), text.into_bytes()))
    .collect();
    resum(&mut entries);
    entries
}

fn resum(entries: &mut Entries) {
    entries.retain(|(name, _)| name != SUMS_FILE);
    let sums: String = entries
        .iter()
        .filter(|(name, _)| name.ends_with(".dll") || name.ends_with(".exe"))
        .map(|(name, bytes)| format!("{}  {name}\n", sha(bytes)))
        .collect();
    entries.push((SUMS_FILE.to_owned(), sums.into_bytes()));
}

fn write_zip(path: &Path, entries: &Entries) {
    fablex_install::write_zip_entries(path, entries).unwrap();
}

struct Fake {
    zips: BTreeMap<String, Vec<u8>>,
    json: String,
    sums: Mutex<String>,
    calls: Mutex<Vec<String>>,
    on_download: Box<dyn Fn() + Send + Sync>,
}

fn release_json(tag: &str, prerelease: bool, size: usize) -> serde_json::Value {
    let base = format!("https://github.com/{FABLEEXT_REPO}/releases/download/{tag}");
    let zip = format!("fable-ext-{tag}-win64-runtime.zip");
    serde_json::json!({
        "tag_name": tag, "draft": false, "prerelease": prerelease,
        "assets": [
            {"name": zip, "size": size, "browser_download_url": format!("{base}/{zip}")},
            {"name": "SHA256SUMS.txt", "size": 500, "browser_download_url": format!("{base}/SHA256SUMS.txt")},
        ],
    })
}

impl Fake {
    fn new(dir: &Path, tags: &[&str]) -> Self {
        let mut zips = BTreeMap::new();
        let mut releases = Vec::new();
        let mut sums = String::new();
        for tag in tags {
            let path = dir.join(format!("{tag}.zip"));
            write_zip(&path, &runtime_entries(tag));
            let bytes = fs::read(&path).unwrap();
            sums.push_str(&format!("{}  fable-ext-{tag}-win64-runtime.zip\n", sha(&bytes)));
            releases.push(release_json(tag, tag.contains('-'), bytes.len()));
            zips.insert((*tag).to_owned(), bytes);
        }
        Self {
            zips,
            json: serde_json::Value::from(releases).to_string(),
            sums: Mutex::new(sums),
            calls: Mutex::default(),
            on_download: Box::new(|| {}),
        }
    }

    fn release(&self, tag: &str) -> InstallSource {
        InstallSource::GitHub(
            parse_releases(&self.json)
                .unwrap()
                .into_iter()
                .find(|r| r.version.to_string() == tag)
                .unwrap(),
        )
    }
}

impl FableExtBackend for Fake {
    fn releases_json(&self, _: &CancelFlag) -> Result<String, String> {
        self.calls.lock().unwrap().push("list".to_owned());
        Ok(self.json.clone())
    }
    fn checksums(&self, _: &str, _: &CancelFlag) -> Result<String, String> {
        self.calls.lock().unwrap().push("sums".to_owned());
        Ok(self.sums.lock().unwrap().clone())
    }
    fn download(&self, url: &str, _: u64, dest: &Path, _: &CancelFlag) -> Result<(), String> {
        self.calls.lock().unwrap().push("download".to_owned());
        (self.on_download)();
        let (_, bytes) = self.zips.iter().find(|(tag, _)| url.contains(&format!("/{tag}/"))).unwrap();
        fs::write(dest, bytes).map_err(|e| e.to_string())
    }
}

/// A game folder with a mod, settings, a save guard file and a loadout.
fn game() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("Fable");
    for (rel, text) in PLAYER_FILES {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    (tmp, root)
}

const PLAYER_FILES: &[(&str, &str)] = &[
    ("Fable.exe", "MZ game"),
    ("FableExtMods/my_mod/manifest.json", "{}"),
    ("FableExtMods/_config/fablex.toml", "[ui]\noverlay_enabled = true\n"),
    ("FableExtMods/_config/fablex.example.toml", "# the player's edited example"),
    ("FableExtMods/_config/my_mod.toml", "a = 1"),
    ("FableExtMods/_loadouts/one.json", "{}"),
    ("FableExtMods/_cosave_vault/save.fxcs", "save"),
    ("FableExtMods/_bin/fablex-ids.json", "{\"mine\":true}"),
];

fn assert_player_files(root: &Path) {
    for (rel, text) in PLAYER_FILES {
        assert_eq!(&read(root, rel), text, "{rel}");
    }
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// Every file (with contents) and folder below `root`.
fn tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                out.insert(rel, None);
                walk(root, &path, out);
            } else {
                out.insert(rel, Some(fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn quiet<T>(run: impl FnOnce(&JobControl<'_>) -> T) -> T {
    run(&JobControl {
        cancel: &CancelFlag::default(),
        progress: &|_| {},
    })
}

fn install_tag(fake: &Fake, root: &Path, tag: &str) -> Result<SetupOutcome, String> {
    quiet(|job| install(Some(fake), root, &fake.release(tag), None, job))
}

fn version(tag: &str) -> ReleaseVersion {
    ReleaseVersion::parse_tag(tag).unwrap()
}

#[test]
fn versions_order_prereleases_and_reject_other_tags() {
    let order = [
        "v0.1.0-alpha", "v0.1.0-alpha.1", "v0.1.0-alpha.2", "v0.1.0-alpha.10",
        "v0.1.0-alpha.beta", "v0.1.0-beta.1", "v0.1.0-rc.1", "v0.1.0", "v0.1.1-alpha.1", "v0.2.0",
        "v0.10.0", "v1.0.0",
    ];
    for pair in order.windows(2) {
        assert!(version(pair[0]) < version(pair[1]), "{pair:?}");
        assert_eq!(version(pair[0]).to_string(), pair[0]);
    }
    for bad in [
        "selftest-latest", "0.1.0", "v0.1", "v0.1.0.0", "v0.1.0-", "v01.0.0", "v0.1.0-a..b",
        "v0.1.0-01", "v0.1.0/x", "v0.1.0-../x", "v", "",
    ] {
        assert!(ReleaseVersion::parse_tag(bad).is_none(), "{bad}");
    }
}

#[test]
fn only_real_releases_with_a_trusted_runtime_zip_are_offered() {
    let mut selftest = release_json("selftest-latest", true, 10);
    selftest["assets"][0]["name"] = "fable-ext-selftest-latest-win64-runtime.zip".into();
    let mut draft = release_json("v9.0.0", false, 10);
    draft["draft"] = true.into();
    let mut elsewhere = release_json("v8.0.0", false, 10);
    elsewhere["assets"][0]["browser_download_url"] = "https://evil.example/a.zip".into();
    let mut other_repo = release_json("v7.0.0", false, 10);
    other_repo["assets"][0]["browser_download_url"] =
        "https://github.com/someone/else/releases/download/v7.0.0/fable-ext-v7.0.0-win64-runtime.zip".into();
    let huge = release_json("v6.0.0", false, usize::MAX >> 1);
    let json = serde_json::Value::from(vec![
        selftest, draft, elsewhere, other_repo, huge,
        release_json(OLD, true, 10), release_json("v0.1.0-alpha.10", true, 10), release_json(NEW, true, 10),
    ]);
    let found = parse_releases(&json.to_string()).unwrap();
    assert_eq!(found.len(), 3);
    let offered = pick_release(&found, None).unwrap();
    assert_eq!(offered.version, version("v0.1.0-alpha.10"));
    assert!(offered.prerelease);

    // A finished release wins over a newer pre-release, except for players already past it.
    let json = serde_json::Value::from(vec![
        release_json("v0.1.0", false, 10), release_json("v0.2.0-alpha.2", true, 10),
    ]);
    let found = parse_releases(&json.to_string()).unwrap();
    let pick = |installed: Option<&str>| {
        pick_release(&found, installed.map(version).as_ref()).unwrap().version.to_string()
    };
    assert_eq!(pick(None), "v0.1.0");
    assert_eq!(pick(Some(OLD)), "v0.1.0");
    assert_eq!(pick(Some("v0.2.0-alpha.1")), "v0.2.0-alpha.2");
}

#[test]
fn fresh_install_update_and_go_back_keep_the_players_files() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD, NEW]);
    assert_eq!(read_status(&root).state, InstalledState::NotInstalled);

    let done = install_tag(&fake, &root, OLD).unwrap();
    assert_eq!(done.version, Some(version(OLD)));
    assert_eq!(*fake.calls.lock().unwrap(), ["sums", "download"]);
    let status = read_status(&root);
    assert_eq!((status.state, status.version), (InstalledState::Installed, Some(version(OLD))));
    assert!(read(&root, LOADER).ends_with(OLD));
    assert!(!root.join("fallback-winhttp").exists() && !root.join("winhttp.dll").exists());
    assert_player_files(&root);
    assert!(previous_version(&root).is_none(), "there was no FableExt before");

    install_tag(&fake, &root, NEW).unwrap();
    assert_eq!(read_status(&root).version, Some(version(NEW)));
    assert!(read(&root, CORE_DLL).ends_with(NEW));
    assert!(read(&root, INSTALL_NOTES).contains(NEW));
    assert_player_files(&root);

    // Reinstalling the same version keeps the older one available.
    install_tag(&fake, &root, NEW).unwrap();
    assert_eq!(previous_version(&root).unwrap().version, Some(version(OLD)));

    quiet(|job| go_back(&root, job)).unwrap();
    assert_eq!(read_status(&root).version, Some(version(OLD)));
    for rel in [LOADER, CORE_DLL, SUMS_FILE, INSTALL_NOTES] {
        let expected = runtime_entries(OLD).into_iter().find(|(n, _)| n == rel).unwrap().1;
        assert_eq!(fs::read(root.join(rel)).unwrap(), expected, "{rel}");
    }
    assert_eq!(previous_version(&root).unwrap().version, Some(version(NEW)));
    assert_player_files(&root);
}

#[test]
fn an_install_made_by_hand_is_recognised_by_its_own_files() {
    let (tmp, root) = game();
    for (rel, bytes) in runtime_entries(OLD) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    assert_eq!(read_status(&root).version, Some(version(OLD)));
    let fake = Fake::new(tmp.path(), &[NEW]);
    install_tag(&fake, &root, NEW).unwrap();
    assert_eq!(previous_version(&root).unwrap().version, Some(version(OLD)));

    // A core file from somewhere else: installed, but the version is not known.
    fs::write(root.join(CORE_DLL), "MZ custom").unwrap();
    let status = read_status(&root);
    assert_eq!((status.state, status.version), (InstalledState::Installed, None));
}

#[test]
fn bad_or_missing_checksums_install_nothing() {
    let (tmp, root) = game();
    let before = tree(&root);
    let fake = Fake::new(tmp.path(), &[OLD]);

    *fake.sums.lock().unwrap() = format!("{}  fable-ext-{OLD}-win64-runtime.zip\n", "0".repeat(64));
    let err = install_tag(&fake, &root, OLD).unwrap_err();
    assert!(err.contains("does not match the checksum published"), "{err}");

    fake.calls.lock().unwrap().clear();
    *fake.sums.lock().unwrap() = format!("{}  something-else.zip\n", "0".repeat(64));
    let err = install_tag(&fake, &root, OLD).unwrap_err();
    assert!(err.contains("no published checksum"), "{err}");
    let InstallSource::GitHub(mut release) = fake.release(OLD) else { unreachable!() };
    release.checksums_url = None;
    let err = quiet(|job| install(Some(&fake), &root, &InstallSource::GitHub(release), None, job)).unwrap_err();
    assert!(err.contains("no published checksum"), "{err}");
    assert_eq!(*fake.calls.lock().unwrap(), ["sums"], "nothing is downloaded without a checksum");
    assert_eq!(tree(&root), before);
}

#[test]
fn unexpected_zip_contents_are_refused() {
    let tmp = TempDir::new().unwrap();
    let zip = tmp.path().join("runtime.zip");
    let check = |change: &dyn Fn(&mut Entries), needle: &str| {
        let mut entries = runtime_entries(OLD);
        change(&mut entries);
        write_zip(&zip, &entries);
        let err = inspect_local_zip(&zip, &CancelFlag::default()).unwrap_err();
        assert!(err.contains(needle), "wanted '{needle}' in: {err}");
    };
    let add = |name: &'static str| move |e: &mut Entries| e.push((name.to_owned(), b"x".to_vec()));
    check(&add("../evil.dll"), "traversal");
    check(&add("FableExtMods/..\\..\\evil.dll"), "traversal");
    check(&add("/evil.dll"), "absolute path");
    check(&add("C:\\evil.dll"), "drive-letter");
    check(&add("VERSION.dll"), "case-only");
    check(&add("FableExtMods\\_bin\\fablex.exe"), "duplicate");
    for extra in [
        "winhttp.dll", "Fable.exe", "FableExtMods/my_mod/manifest.json",
        "FableExtMods/_config/fablex.toml", "FableExtMods/_bin/fablex-ids.json",
        "FableExtMods/_loadouts/a.json", "FableExtMods/licenses/run.exe", "FableExtMods/_fableext/installed.json",
    ] {
        check(&add(extra), "does not ship");
    }
    check(&|e| e.retain(|(n, _)| n != CORE_DLL), "fablex_core.dll is missing");
    check(&|e| e.retain(|(n, _)| n != SUMS_FILE), "SHA256SUMS.txt is missing");
    check(
        &|e| e.iter_mut().find(|(n, _)| n == CORE_DLL).unwrap().1.push(b'!'),
        "does not match its checksum",
    );
    check(
        &|e| e.push(("FableExtMods/_bin/extra.dll".to_owned(), b"MZ".to_vec())),
        "has no checksum",
    );
    check(
        &|e| {
            e.iter_mut().find(|(n, _)| n == LOADER).unwrap().1 = b"MZ other".to_vec();
            resum(e);
        },
        "not FableExt's",
    );
    check(
        &|e| e.iter_mut().find(|(n, _)| n == INSTALL_NOTES).unwrap().1 = b"hello".to_vec(),
        "does not say which FableExt version",
    );
}

#[test]
fn zip_with_backslash_names_installs() {
    let (tmp, root) = game();
    let zip = tmp.path().join("backslash.zip");
    let entries = runtime_entries(OLD)
        .into_iter()
        .map(|(n, b)| (n.replace('/', "\\"), b))
        .collect();
    write_zip(&zip, &entries);
    let local = inspect_local_zip(&zip, &CancelFlag::default()).unwrap();
    assert_eq!(local.github, GitHubCheck::NotChecked);
    quiet(|job| install(None, &root, &InstallSource::LocalZip(local), None, job)).unwrap();
    assert_eq!(read_status(&root).version, Some(version(OLD)));
    assert!(read(&root, RECORD_FILE).contains("\"checked_against_github\": false"));
}

#[test]
fn local_zip_can_be_compared_with_github_and_must_not_change_afterwards() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD]);
    let zip = tmp.path().join(format!("{OLD}.zip"));
    let cancel = CancelFlag::default();
    let local = inspect_local_zip(&zip, &cancel).unwrap();
    assert!(fake.calls.lock().unwrap().is_empty(), "looking at a zip stays offline");
    let compared = compare_with_github(&fake, &local, &cancel).unwrap();
    assert_eq!(compared.github, GitHubCheck::Matches);

    let mut entries = runtime_entries(OLD);
    entries.iter_mut().find(|(n, _)| n == INSTALL_NOTES).unwrap().1.push(b'!');
    write_zip(&zip, &entries);
    let changed = inspect_local_zip(&zip, &cancel).unwrap();
    let changed = compare_with_github(&fake, &changed, &cancel).unwrap();
    assert_eq!(changed.github, GitHubCheck::Differs);

    let before = tree(&root);
    let err = quiet(|job| install(None, &root, &InstallSource::LocalZip(changed), None, job)).unwrap_err();
    assert!(err.contains("not the file published"), "{err}");
    let err = quiet(|job| install(None, &root, &InstallSource::LocalZip(local), None, job)).unwrap_err();
    assert!(err.contains("changed since"), "{err}");
    assert_eq!(tree(&root), before);
}

#[test]
fn bypassed_fableext_is_updated_in_place_and_stays_off() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD, NEW]);
    install_tag(&fake, &root, OLD).unwrap();
    prepare_launch_mode(&root, LaunchMode::Vanilla).unwrap();
    assert!(read_status(&root).bypassed);

    assert!(install_tag(&fake, &root, NEW).unwrap().bypassed);
    assert!(is_vanilla_bypassed(&root) && read(&root, LOADER_PARKED).ends_with(NEW));
    prepare_launch_mode(&root, LaunchMode::Modded).unwrap();
    assert!(read(&root, LOADER).ends_with(NEW));

    // Going back also follows the current on/off state, not the one from back then.
    quiet(|job| go_back(&root, job)).unwrap();
    assert!(read(&root, LOADER).ends_with(OLD) && !root.join(LOADER_PARKED).exists());

    // Two FableExt loaders (say, a hand-made copy while bypassed): the stale one goes away.
    fs::write(root.join(LOADER_PARKED), "MZ FABLEX_PROXY_BOOT stale").unwrap();
    assert!(!install_tag(&fake, &root, NEW).unwrap().bypassed);
    assert!(read(&root, LOADER).ends_with(NEW) && !root.join(LOADER_PARKED).exists());
}

#[test]
fn install_during_clean_vanilla_restore_waits_in_the_parked_slot() {
    let (tmp, root) = game();
    let mods = root.join("FableExtMods");
    vanilla_restore::clean_vanilla_restore(&root, &mods).unwrap();
    let fake = Fake::new(tmp.path(), &[OLD]);
    assert!(install_tag(&fake, &root, OLD).unwrap().bypassed);
    assert!(!root.join(LOADER).exists());
    vanilla_restore::remount_modded_setup(&root, &mods).unwrap();
    assert!(read(&root, LOADER).ends_with(OLD));
}

#[test]
fn another_mods_loader_needs_a_choice_and_is_kept() {
    for (slot, choice) in [
        (LOADER, OtherModChoice::KeepWorking),
        (LOADER, OtherModChoice::Replace),
        (LOADER_PARKED, OtherModChoice::Replace),
    ] {
        let (tmp, root) = game();
        fs::write(root.join(slot), "MZ camera mod").unwrap();
        let before = tree(&root);
        let fake = Fake::new(tmp.path(), &[OLD]);
        let preview = preview_install(&root, None).unwrap();
        assert_eq!(preview.other_mod_files, [slot]);
        assert!(preview.can_keep_other_mod);
        let err = install_tag(&fake, &root, OLD).unwrap_err();
        assert!(err.contains("belongs to another mod"), "{err}");
        assert_eq!(tree(&root), before);

        let done = quiet(|job| install(Some(&fake), &root, &fake.release(OLD), Some(choice), job)).unwrap();
        assert!(read(&root, slot).ends_with(OLD));
        assert_eq!(fs::read_to_string(&done.other_mod_copies[0]).unwrap(), "MZ camera mod");
        assert_eq!(root.join(CHAIN_DLL).exists(), choice == OtherModChoice::KeepWorking);
    }
}

/// Stops at every step in turn, both as an error (undone at once) and as a crash (undone by
/// `repair_interrupted`), and compares the whole folder with the one before.
fn fail_everywhere(root: &Path, run: &dyn Fn(Hooks<'_>) -> Result<SetupOutcome, String>) -> usize {
    let before = tree(root);
    for crash_on_error in [false, true] {
        for stop_at in 0.. {
            let mut step = 0;
            let mut hook = |name: &str| {
                step += 1;
                if step > stop_at { Err(format!("stopped before: {name}.")) } else { Ok(()) }
            };
            let result = run(Hooks { step: &mut hook, crash_on_error });
            if result.is_ok() {
                if crash_on_error {
                    return stop_at;
                }
                // Undo the one success, to start the crash round from the same state.
                fs::remove_dir_all(root).unwrap();
                for (rel, bytes) in &before {
                    match bytes {
                        None => fs::create_dir_all(root.join(rel)).unwrap(),
                        Some(bytes) => {
                            fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
                            fs::write(root.join(rel), bytes).unwrap();
                        }
                    }
                }
                break;
            }
            if crash_on_error && swap::has_pending(root) {
                assert_eq!(read_status(root).state, InstalledState::Interrupted);
                repair_interrupted(root).unwrap();
            }
            let after = tree(root);
            for key in before.keys().chain(after.keys()) {
                assert_eq!(before.get(key), after.get(key), "{key} after {result:?}");
            }
        }
    }
    unreachable!()
}

#[test]
fn a_failure_or_crash_at_any_step_restores_everything() {
    let install_with = |fake: &Fake, root: &Path, tag: &str, choice, hooks: Hooks<'_>| {
        quiet(|job| install_with_hooks(Some(fake), root, &fake.release(tag), choice, job, hooks))
    };

    // First install into a game without FableExtMods.
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("Fable");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("Fable.exe"), "MZ").unwrap();
    let fake = Fake::new(tmp.path(), &[OLD, NEW]);
    let steps = fail_everywhere(&root, &|h| install_with(&fake, &root, OLD, None, h));
    assert!(steps > 15, "only {steps} steps");

    // Update of a bypassed install, then going back.
    prepare_launch_mode(&root, LaunchMode::Vanilla).unwrap();
    fail_everywhere(&root, &|h| install_with(&fake, &root, NEW, None, h));
    fail_everywhere(&root, &|h| quiet(|job| go_back_with_hooks(&root, job, h)));
    assert_eq!(read_status(&root).version, Some(version(OLD)));

    // Another mod's loader that is kept working.
    let (_tmp, root) = game();
    fs::write(root.join(LOADER), "MZ camera mod").unwrap();
    fail_everywhere(&root, &|h| {
        install_with(&fake, &root, OLD, Some(OtherModChoice::KeepWorking), h)
    });
}

#[test]
fn an_undo_that_is_blocked_can_be_finished_later() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD, NEW]);
    install_tag(&fake, &root, OLD).unwrap();
    let before = tree(&root);
    let mut hook = |name: &str| match name {
        "finish" => Err("power cut".to_owned()),
        _ => Ok(()),
    };
    let hooks = Hooks { step: &mut hook, crash_on_error: true };
    quiet(|job| install_with_hooks(Some(&fake), &root, &fake.release(NEW), None, job, hooks)).unwrap_err();

    let held = hold(&root.join("FableExtMods/_bin/fablex.exe"));
    assert!(repair_interrupted(&root).unwrap_err().contains("in use"));
    assert_eq!(read_status(&root).state, InstalledState::Interrupted);
    assert!(!root.join(LOADER).exists(), "a half-restored FableExt must not load");
    drop(held);
    repair_interrupted(&root).unwrap();
    assert_eq!(tree(&root), before);
}

#[test]
fn the_loader_is_taken_first_and_placed_last() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD, NEW]);
    install_tag(&fake, &root, OLD).unwrap();
    let mut steps = Vec::new();
    let mut hook = |name: &str| {
        steps.push(name.to_owned());
        Ok(())
    };
    let hooks = Hooks { step: &mut hook, crash_on_error: false };
    quiet(|job| install_with_hooks(Some(&fake), &root, &fake.release(NEW), None, job, hooks)).unwrap();
    let moves: Vec<_> = steps
        .iter()
        .filter(|s| s.starts_with("take") || s.starts_with("put"))
        .collect();
    assert_eq!(*moves[0], "take away version.dll");
    assert_eq!(**moves.last().unwrap(), "put version.dll in place");
}

/// Opens a file the way Windows holds a loaded DLL or a running program.
fn hold(path: &Path) -> fs::File {
    fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap()
}

#[test]
fn refuses_while_the_game_or_its_files_are_in_use() {
    let (tmp, root) = game();
    let mut fake = Fake::new(tmp.path(), &[OLD, NEW]);
    install_tag(&fake, &root, OLD).unwrap();
    let before = tree(&root);
    for rel in [CORE_DLL, LOADER, "Fable.exe"] {
        let _held = hold(&root.join(rel));
        let err = install_tag(&fake, &root, NEW).unwrap_err();
        assert!(err.contains("Fable is running"), "{rel}: {err}");
        assert!(quiet(|job| go_back(&root, job)).is_err());
    }
    // Not the game, but a file that cannot be replaced: everything rolls back.
    {
        let _held = hold(&root.join("FableExtMods/_bin/fablex.exe"));
        let err = install_tag(&fake, &root, NEW).unwrap_err();
        assert!(err.contains("in use") && err.contains("Nothing was changed"), "{err}");
    }
    assert_eq!(tree(&root), before);

    // The game starts while the download runs.
    let held = Arc::new(Mutex::new(None));
    let (slot, exe) = (Arc::clone(&held), root.join("Fable.exe"));
    fake.on_download = Box::new(move || *slot.lock().unwrap() = Some(hold(&exe)));
    let err = install_tag(&fake, &root, NEW).unwrap_err();
    assert!(err.contains("Fable is running"), "{err}");
    drop(held.lock().unwrap().take());
    assert_eq!(tree(&root), before);
}

#[test]
fn a_running_exe_without_fableext_loaded_is_noticed() {
    let (_tmp, root) = game();
    let ping = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/PING.EXE");
    fs::copy(ping, root.join("Fable.exe")).unwrap();
    assert!(check_game_closed(&root).is_ok());
    let mut child = std::process::Command::new(root.join("Fable.exe"))
        .args(["-n", "60", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let running = check_game_closed(&root);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(running.is_err());
}

#[test]
fn cancelling_or_a_second_window_changes_nothing() {
    let (tmp, root) = game();
    let before = tree(&root);
    let cancel = CancelFlag::default();
    let mut fake = Fake::new(tmp.path(), &[OLD]);
    let flag = cancel.clone();
    fake.on_download = Box::new(move || flag.cancel());
    let job = JobControl { cancel: &cancel, progress: &|_| {} };
    let err = install(Some(&fake), &root, &fake.release(OLD), None, &job).unwrap_err();
    assert!(err.contains("Cancelled"), "{err}");
    assert_eq!(tree(&root), before);

    fake.on_download = Box::new(|| {});
    let lock = OperationLock::take(&root).unwrap();
    let err = install_tag(&fake, &root, OLD).unwrap_err();
    assert!(err.contains("Another window"), "{err}");
    drop(lock);
    assert_eq!(tree(&root), before);
}

#[test]
fn fallback_loader_and_wrong_folders_are_refused() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD]);
    fs::write(root.join("winhttp.dll"), "MZ FABLEX_PROXY_BOOT").unwrap();
    assert!(install_tag(&fake, &root, OLD).unwrap_err().contains("winhttp.dll"));
    let empty = tmp.path().join("empty");
    fs::create_dir(&empty).unwrap();
    assert!(install_tag(&fake, &empty, OLD).unwrap_err().contains("Fable.exe"));
    assert!(tree(&empty).is_empty());
    assert_eq!(game_root(&root.join("FableExtMods")), Some(root));
}

#[test]
fn a_foreign_install_txt_and_a_damaged_journal_are_left_alone() {
    let (tmp, root) = game();
    let fake = Fake::new(tmp.path(), &[OLD]);
    fs::write(root.join(INSTALL_NOTES), "notes from another mod").unwrap();
    install_tag(&fake, &root, OLD).unwrap();
    assert_eq!(read(&root, INSTALL_NOTES), "notes from another mod");

    // A journal pointing outside FableExt's own files is never followed.
    let evil = r#"{"schema":1,"run":"run-1","from_version":null,"to_version":null,"created_dirs":[],
        "set_aside":[],"moves":[{"target":"../../x.dll","source":null,"had_old":true}]}"#;
    fs::write(root.join("FableExtMods/_fableext/pending.json"), evil).unwrap();
    let before = tree(&root);
    assert!(repair_interrupted(&root).unwrap_err().contains("damaged"));
    assert!(install_tag(&fake, &root, OLD).unwrap_err().contains("damaged"));
    assert_eq!(tree(&root), before);
}

/// Runs the installer on real packages. Set `FMM_REAL_FABLEEXT_ZIPS` to an older and a newer
/// runtime zip, separated by `;`. Only temporary folders are written to.
#[test]
#[ignore = "needs built FableExt packages"]
fn real_packages_install_update_and_go_back() {
    let zips = std::env::var("FMM_REAL_FABLEEXT_ZIPS").expect("FMM_REAL_FABLEEXT_ZIPS is not set");
    let (old, new) = zips.split_once(';').expect("two zips separated by ;");
    let (_tmp, root) = game();
    let before = tree(&root);
    let install_zip = |zip: &str| {
        let local = inspect_local_zip(Path::new(zip), &CancelFlag::default()).unwrap();
        println!("{} -> {:?}, {} files", zip, local.version, local.files.len());
        let version = local.version.clone();
        let source = InstallSource::LocalZip(local);
        quiet(|job| install(None, &root, &source, None, job)).unwrap();
        let status = read_status(&root);
        assert_eq!(status.state, InstalledState::Installed);
        assert_eq!(status.version, Some(version));
        assert!(!status.bypassed && !status.other_mod_loader);
        assert_player_files(&root);
        let sums = parse_sums(&fs::read_to_string(root.join(SUMS_FILE)).unwrap()).unwrap();
        for (rel, hash) in sums.iter().filter(|(rel, _)| root.join(rel).exists()) {
            assert_eq!(&sha256_file_hex(&root.join(rel)).unwrap(), hash, "{rel}");
        }
        assert!(root.join(LOADER).is_file() && root.join(CORE_DLL).is_file());
    };
    let shipped = |root: &Path| {
        let mut files = tree(root);
        files.retain(|rel, _| !rel.starts_with("FableExtMods/_fableext"));
        files
    };

    install_zip(old);
    let first = shipped(&root);
    install_zip(new);
    assert_ne!(shipped(&root), first);
    quiet(|job| go_back(&root, job)).unwrap();
    assert!(shipped(&root) == first, "going back must restore the first version exactly");
    assert!(before.keys().all(|rel| root.join(rel).exists()));
}
