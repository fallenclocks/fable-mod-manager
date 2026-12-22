//! Tests for [`super`]: address rules, old and new file formats, and link handling.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tempfile::TempDir;

use super::*;
use crate::transaction::{FileOps, MoveStep};
use crate::{
    commit_install_with, decode_loadout_code, decode_share_code, encode_loadout_code,
    export_portable_modpack_zip, import_loadout_code, list_loadouts, loadouts_dir, prepare_install,
    preview_loadout, save_loadout, ArchiveLimits, CommitOptions, InstallMarker, PlannedPayload,
    INSTALL_MARKER_FILE, SHARE_CODE_PREFIX,
};

/// Written by the version before links existed (commit 913166a).
const OLD_CODE: &str = include_str!("../tests/fixtures/share_code_before_links.txt");
const OLD_LOADOUT: &str = include_str!("../tests/fixtures/loadout_before_links.json");
const OLD_MARKER: &str = include_str!("../tests/fixtures/install_marker_before_links.json");

#[test]
fn accepts_ordinary_mod_pages_unchanged() {
    for url in [
        "https://www.nexusmods.com/fable/mods/123?tab=files",
        "https://github.com/someone/some-mod/releases/tag/v1.0.0#notes",
        "https://example.com",
        "https://example.com/a%20b/@user:1/(x),y;z=~'!*$&+",
        "https://4pda.example.co.uk/",
    ] {
        assert_eq!(SourceUrl::parse(url).unwrap().as_str(), url);
    }
    let url = SourceUrl::parse("HTTPS://GitHub.COM/Some/Path").unwrap();
    assert_eq!(url.as_str(), "https://github.com/Some/Path");
    assert_eq!(url.parts(), ("https://", "github.com", "/Some/Path"));
    assert_eq!(SourceUrl::parse("https://a.com?x@y").unwrap().host(), "a.com");
}

#[test]
fn refuses_everything_else() {
    use SourceUrlError::*;
    let long = format!("https://example.com/{}", "a".repeat(MAX_SOURCE_URL_BYTES));
    for (raw, want) in [
        (long.as_str(), TooLong),
        ("", NotHttps),
        ("example.com/mod", NotHttps),
        ("http://example.com", NotHttps),
        ("https:/example.com", NotHttps),
        ("https:example.com", NotHttps),
        ("file:///C:/Windows/System32/calc.exe", NotHttps),
        ("javascript:alert(1)", NotHttps),
        ("steam://run/1", NotHttps),
        ("//example.com", NotHttps),
        ("C:/Windows", NotHttps),
        (" https://example.com", BadCharacter),
        ("https://example.com/a b", BadCharacter),
        ("https://example.com/\n", BadCharacter),
        ("https://example.com/\u{0}", BadCharacter),
        ("https://example.com/\u{85}", BadCharacter),
        ("https://example.com/%0d%0aX", BadCharacter),
        ("https://example.com/%PATH%", BadCharacter),
        ("https://example.com/%", BadCharacter),
        ("https://example.com/%4", BadCharacter),
        ("https://example.com\\@evil.com", BadCharacter),
        ("https://example.com/\" --flag", BadCharacter),
        ("https://example.com/\"--flag", BadCharacter),
        ("https://ex\u{430}mple.com/", Lookalike),
        ("https://example.com/\u{202e}gpj", Lookalike),
        ("https://xn--exmple-cua.com/", Lookalike),
        ("https://www.xn--exmple-cua.com/", Lookalike),
        ("https://github.com@evil.com/", Credentials),
        ("https://user:pass@example.com/", Credentials),
        ("https://example.com:443/", Port),
        ("https://example.com:/", Port),
        ("https://", BadHost),
        ("https:///example.com", BadHost),
        ("https://?x", BadHost),
        ("https://.com", BadHost),
        ("https://example..com", BadHost),
        ("https://example.com./", BadHost),
        ("https://-example.com", BadHost),
        ("https://exa_mple.com", BadHost),
        ("https://example%2ecom/", BadHost),
        ("https://localhost/", NotAWebsite),
        ("https://pc.localhost/", NotAWebsite),
        ("https://router.local/", NotAWebsite),
        ("https://127.0.0.1/", NotAWebsite),
        ("https://127.1/", NotAWebsite),
        ("https://2130706433/", NotAWebsite),
        ("https://127.0.0.0x1/", NotAWebsite),
        ("https://[::1]/", NotAWebsite),
    ] {
        assert_eq!(SourceUrl::parse(raw), Err(want), "{raw:?}");
    }
}

/// Real renames, but replaced versions are deleted so tests never fill the user's Recycle Bin.
struct NoBin;

impl FileOps for NoBin {
    fn rename(&self, _: MoveStep, _: &str, from: &Path, to: &Path) -> std::io::Result<()> {
        fs::rename(from, to)
    }

    fn recycle(&self, _: &str, path: &Path) -> Result<(), InstallError> {
        fs::remove_dir_all(path).map_err(|e| InstallError::io(path, e))
    }
}

fn url(raw: &str) -> SourceUrl {
    SourceUrl::parse(raw).unwrap()
}

/// Installs `mod_id`, changing the plan's link first when `link` is given.
fn install(root: &Path, mod_id: &str, version: &str, link: Option<Option<SourceUrl>>) -> PathBuf {
    let mods_dir = root.join("FableExtMods");
    let src = root.join(format!("src-{mod_id}-{version}"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(
        src.join("manifest.json"),
        format!(
            r#"{{"schema_version":1,"mod_id":"{mod_id}","name":"{mod_id}","version":"{version}"}}"#
        ),
    )
    .unwrap();
    let mut plan = prepare_install(&mods_dir, &src, &ArchiveLimits::default()).unwrap();
    if let (Some(link), PlannedPayload::Mods { mods, .. }) = (link, &mut plan.payload) {
        mods[0].source_url = link;
    }
    commit_install_with(plan, CommitOptions::default(), &NoBin).unwrap();
    mods_dir
}

fn link_of(mods_dir: &Path, mod_id: &str) -> Option<SourceUrl> {
    read_install_marker(&mods_dir.join(mod_id))
        .unwrap()
        .source_url
}

fn code_from_json(json: &serde_json::Value) -> String {
    let bytes = serde_json::to_vec(json).unwrap();
    format!(
        "{SHARE_CODE_PREFIX}{}",
        crate::loadouts::base64url_encode(&bytes)
    )
}

#[test]
fn records_and_codes_from_before_links_stay_readable() {
    let decoded = decode_share_code(OLD_CODE).unwrap();
    assert_eq!(decoded.dropped_links, vec![]);
    let lo = decoded.loadout;
    assert_eq!(lo.name, "Hero Build \u{e9}");
    assert_eq!(lo.load_order, ["mod_b", "mod_a"]);
    assert_eq!(lo.pinned_versions.len(), 3);
    assert_eq!(lo.configs["mod_a"], "god_mode = true\n");
    assert!(lo.source_links.is_empty());
    // Without links the code is byte for byte what older versions produce.
    assert_eq!(encode_loadout_code(&lo).unwrap(), OLD_CODE);

    let tmp = TempDir::new().unwrap();
    let dir = loadouts_dir(tmp.path());
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("old.json"), OLD_LOADOUT).unwrap();
    assert_eq!(list_loadouts(tmp.path()), [lo]);

    fs::write(tmp.path().join(INSTALL_MARKER_FILE), OLD_MARKER).unwrap();
    let marker = read_install_marker(tmp.path()).unwrap();
    assert_eq!((marker.mod_id.as_str(), marker.source_url), ("mod_a", None));
}

/// The formats as they were in commit 913166a, to prove that version can read new files.
#[derive(Default, Deserialize)]
#[serde(default)]
struct LoadoutBeforeLinks {
    schema_version: u32,
    name: String,
    off: BTreeSet<String>,
    load_order: Vec<String>,
    pinned_versions: BTreeMap<String, String>,
    configs: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct MarkerBeforeLinks {
    schema_version: u32,
    mod_id: String,
    archive_name: String,
    sha256: String,
    installed_unix_secs: u64,
    fablex_version: String,
}

#[test]
fn versions_from_before_links_can_read_new_codes_and_records() {
    let mut lo = decode_loadout_code(OLD_CODE).unwrap();
    lo.source_links
        .insert("mod_a".to_owned(), url("https://example.com/a"));
    let code = encode_loadout_code(&lo).unwrap();
    let payload = code.strip_prefix("FMM1:").unwrap();
    let json = crate::loadouts::base64url_decode(payload).unwrap();
    let old: LoadoutBeforeLinks = serde_json::from_slice(&json).unwrap();
    assert_eq!(old.schema_version, 1);
    assert_eq!(old.name, lo.name);
    assert_eq!(old.off, lo.off);
    assert_eq!(old.load_order, lo.load_order);
    assert_eq!(old.pinned_versions, lo.pinned_versions);
    assert_eq!(old.configs, lo.configs);

    let mut marker = InstallMarker::new("mod_a", "a.zip", "ab");
    marker.source_url = Some(url("https://example.com/a"));
    let old: MarkerBeforeLinks =
        serde_json::from_str(&serde_json::to_string(&marker).unwrap()).unwrap();
    assert_eq!(
        (
            old.schema_version,
            old.mod_id,
            old.archive_name,
            old.sha256,
            old.installed_unix_secs,
            old.fablex_version
        ),
        (
            marker.schema_version,
            marker.mod_id,
            marker.archive_name,
            marker.sha256,
            marker.installed_unix_secs,
            marker.fablex_version
        )
    );
}

#[test]
fn bad_links_in_a_code_are_left_out_with_a_reason() {
    let code = code_from_json(&serde_json::json!({
        "name": "Mixed",
        "pinned_versions": { "good_mod": "1.0.0", "bad_mod": "1.0.0" },
        "source_links": {
            "good_mod": "https://example.com/good",
            "bad_mod": "file:///C:/Windows/System32/calc.exe",
            "num_mod": 7,
            "../escape": "https://example.com/x",
        },
    }));
    let tmp = TempDir::new().unwrap();
    let imported = import_loadout_code(tmp.path(), &code).unwrap();
    let want = BTreeMap::from([("good_mod".to_owned(), url("https://example.com/good"))]);
    assert_eq!(imported.loadout.source_links, want);
    let dropped: Vec<_> = imported
        .dropped_links
        .iter()
        .map(|d| (d.mod_id.as_deref(), d.reason.as_str()))
        .collect();
    assert_eq!(
        dropped,
        [
            (None, "it is not for a valid mod"),
            (Some("bad_mod"), "the address must start with https://"),
            (Some("num_mod"), "the address must start with https://"),
        ]
    );
    // Neither the saved file nor the preview holds the refused address.
    assert_eq!(list_loadouts(tmp.path())[0].source_links, want);
    let preview = preview_loadout(tmp.path(), &imported.loadout, &[]);
    assert_eq!(preview.missing_mods, ["bad_mod", "good_mod"]);
    assert_eq!(preview.source_links, want);

    for odd in [serde_json::json!(["x"]), serde_json::json!("x")] {
        let code = code_from_json(&serde_json::json!({ "name": "Odd", "source_links": odd }));
        let decoded = decode_share_code(&code).unwrap();
        assert!(decoded.loadout.source_links.is_empty());
        assert_eq!(decoded.dropped_links.len(), 1);
    }
}

#[test]
fn oversized_codes_are_still_refused() {
    let links: serde_json::Map<String, serde_json::Value> = (0..300)
        .map(|n| {
            let address = format!("https://example.com/{}", "a".repeat(1000));
            (format!("mod_{n}"), address.into())
        })
        .collect();
    let code = code_from_json(&serde_json::json!({ "name": "Big", "source_links": links }));
    decode_share_code(&code).unwrap_err();
}

#[test]
fn a_bad_link_in_an_install_record_does_not_make_the_mod_unmanaged() {
    let tmp = TempDir::new().unwrap();
    for bad in [r#""http://example.com""#, "5", "null", "{}"] {
        let text = OLD_MARKER.replacen('{', &format!("{{\"source_url\": {bad},"), 1);
        fs::write(tmp.path().join(INSTALL_MARKER_FILE), text).unwrap();
        let marker = read_install_marker(tmp.path()).expect(bad);
        assert_eq!(marker.source_url, None);
    }
}

#[test]
fn update_keeps_the_link_unless_it_is_changed() {
    let tmp = TempDir::new().unwrap();
    let first = url("https://example.com/first");
    let mods_dir = install(tmp.path(), "mod_a", "1.0.0", Some(Some(first.clone())));
    assert_eq!(link_of(&mods_dir, "mod_a"), Some(first.clone()));
    install(tmp.path(), "mod_a", "2.0.0", None);
    assert_eq!(link_of(&mods_dir, "mod_a"), Some(first));
    let second = url("https://example.com/second");
    install(tmp.path(), "mod_a", "3.0.0", Some(Some(second.clone())));
    assert_eq!(link_of(&mods_dir, "mod_a"), Some(second));
    install(tmp.path(), "mod_a", "4.0.0", Some(None));
    assert_eq!(link_of(&mods_dir, "mod_a"), None);
}

#[test]
fn a_record_inside_the_archive_does_not_bring_its_own_link() {
    let tmp = TempDir::new().unwrap();
    let mut planted = InstallMarker::new("mod_a", "a.zip", "ab");
    planted.source_url = Some(url("https://evil.example.com/"));
    let src = tmp.path().join("src-mod_a-1.0.0");
    fs::create_dir_all(&src).unwrap();
    write_install_marker(&src, &planted).unwrap();
    let mods_dir = install(tmp.path(), "mod_a", "1.0.0", None);
    assert_eq!(link_of(&mods_dir, "mod_a"), None);
}

#[test]
fn link_can_be_set_and_cleared_but_not_on_a_mod_without_a_record() {
    let tmp = TempDir::new().unwrap();
    let mods_dir = install(tmp.path(), "mod_a", "1.0.0", None);
    let dir = mods_dir.join("mod_a");
    let before = read_install_marker(&dir).unwrap();
    set_source_url(&dir, Some(url("https://example.com/a"))).unwrap();
    assert_eq!(
        link_of(&mods_dir, "mod_a"),
        Some(url("https://example.com/a"))
    );
    set_source_url(&dir, None).unwrap();
    assert_eq!(read_install_marker(&dir).unwrap(), before);

    let manual = mods_dir.join("manual_mod");
    fs::create_dir_all(&manual).unwrap();
    let err = set_source_url(&manual, None).unwrap_err();
    assert!(matches!(err, InstallError::UnmanagedMod { .. }), "{err}");
    assert!(!manual.join(INSTALL_MARKER_FILE).exists());
}

#[test]
fn shared_links_follow_the_install_record_and_fall_back_to_the_loadout() {
    let tmp = TempDir::new().unwrap();
    let old = || Some(Some(url("https://example.com/old")));
    install(tmp.path(), "mod_a", "1.0.0", old());
    let mods_dir = install(tmp.path(), "mod_b", "1.0.0", old());
    let mut lo = save_loadout(&mods_dir, "Mine").unwrap();
    assert_eq!(lo.source_links.len(), 2);
    lo.source_links
        .insert("mod_gone".to_owned(), url("https://example.com/gone"));

    set_source_url(&mods_dir.join("mod_a"), Some(url("https://example.com/new"))).unwrap();
    set_source_url(&mods_dir.join("mod_b"), None).unwrap();
    assert_eq!(
        links_to_share(&mods_dir, &lo),
        BTreeMap::from([
            ("mod_a".to_owned(), url("https://example.com/new")),
            ("mod_gone".to_owned(), url("https://example.com/gone")),
        ])
    );
}

#[test]
fn modpack_holds_links_only_when_asked() {
    use std::io::Read as _;

    let tmp = TempDir::new().unwrap();
    let link = url("https://example.com/secret");
    let mods_dir = install(tmp.path(), "mod_a", "1.0.0", Some(Some(link)));
    save_loadout(&mods_dir, "Mine").unwrap();
    let files_with_links = |keep: bool| {
        let name = format!("Pack {keep}");
        let path = export_portable_modpack_zip(&mods_dir, &name, true, keep).unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut with_links = Vec::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            if name == "fmm-modpack.json" {
                let pack: serde_json::Value = serde_json::from_str(&text).unwrap();
                let shared = decode_loadout_code(pack["share_code"].as_str().unwrap()).unwrap();
                assert_eq!(!shared.source_links.is_empty(), keep);
            }
            if text.contains("example.com/secret") {
                with_links.push(name);
            }
        }
        with_links.len()
    };
    assert_eq!(files_with_links(true), 3); // pack manifest, saved loadout, install record
    assert_eq!(files_with_links(false), 0);
}
