//! Installers as `fablex pack` writes them, by hand, broken and hostile.

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::{
    commit_install, prepare_install, read_install_marker, write_install_marker, write_zip_entries,
    CommitOptions, InstallMarker, PlannedPayload,
};

struct Library {
    tmp: TempDir,
    mods: PathBuf,
}

fn manifest(id: &str, version: &str) -> String {
    format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"{version}"}}"#)
}

fn option(name: &str, kind: &str, files: &str, flags: &str) -> String {
    format!(
        r#"<plugin name="{name}"><description>About {name}</description><files>{files}</files>
        <conditionFlags>{flags}</conditionFlags>
        <typeDescriptor><type name="{kind}"/></typeDescriptor></plugin>"#
    )
}

fn group(name: &str, kind: &str, options: &[String]) -> String {
    format!(
        r#"<group name="{name}" type="{kind}"><plugins order="Explicit">{}</plugins></group>"#,
        options.concat()
    )
}

fn step(name: &str, visible: &str, groups: &[String]) -> String {
    format!(
        r#"<installStep name="{name}">{visible}<optionalFileGroups order="Explicit">{}</optionalFileGroups></installStep>"#,
        groups.concat()
    )
}

const REQUIRED: &str = r#"<requiredInstallFiles><file source="hud/manifest.json"/></requiredInstallFiles>"#;

fn config(before: &str, steps: &[String], after: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><config><moduleName>Guild HUD</moduleName>{before}<installSteps order="Explicit">{}</installSteps>{after}</config>"#,
        steps.concat()
    )
}

impl Library {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods).unwrap();
        Self { tmp, mods }
    }

    fn zip(&self, xml: &[u8], files: &[(&str, &str)]) -> PathBuf {
        let path = self.tmp.path().join("hud.zip");
        let mut entries = vec![("fomod/ModuleConfig.xml".to_owned(), xml.to_vec())];
        entries.extend(files.iter().map(|(n, text)| ((*n).to_owned(), text.as_bytes().to_vec())));
        write_zip_entries(&path, &entries).unwrap();
        path
    }

    fn ask(&self, xml: &str, files: &[(&str, &str)]) -> Result<Box<OptionsPlan>, InstallError> {
        self.open(&self.zip(xml.as_bytes(), files))
    }

    fn open(&self, zip: &Path) -> Result<Box<OptionsPlan>, InstallError> {
        let limits = ArchiveLimits::default();
        match prepare_install_or_ask(&self.mods, zip, &limits, &UnpackProgress::default())? {
            Prepared::Options(options) => Ok(options),
            Prepared::Plan(_) => panic!("the options were not seen"),
        }
    }

    fn install(&self, options: &OptionsPlan) -> Vec<String> {
        let (plan, _) = options.plan(&UnpackProgress::default()).unwrap();
        commit_install(plan, CommitOptions::default()).unwrap();
        self.files("hud")
    }

    fn files(&self, id: &str) -> Vec<String> {
        let unpacked = Unpacked::read(&self.mods.join(id)).unwrap();
        let names = unpacked.below(&[]).map(|(_, rest)| rest.join("/"));
        names.filter(|n| n != crate::INSTALL_MARKER_FILE).collect()
    }

    fn nothing_is_staged(&self) -> bool {
        fs::read_dir(self.mods.join("_incoming")).map_or(true, |mut d| d.next().is_none())
    }
}

fn picked(options: &OptionsPlan) -> Vec<(String, Vec<String>)> {
    options.chosen().groups.into_iter().map(|g| (g.group, g.options)).collect()
}

fn names(text: &[&str]) -> Vec<String> {
    text.iter().map(|t| (*t).to_owned()).collect()
}

/// A theme, extras, and a page that only the dark theme has.
fn themes() -> String {
    let colors = group("Theme", "SelectExactlyOne", &[
        option("Light", "Optional", r#"<file source="hud/light.lua" destination="hud/theme.lua"/>"#, ""),
        option("Dark", "Recommended", r#"<file source="hud/dark.lua" destination="hud/theme.lua"/>"#, r#"<flag name="theme">dark</flag>"#),
    ]);
    let extras = group("Extras", "SelectAny", &[
        option("Map", "Optional", r#"<folder source="hud/map"/>"#, ""),
        option("Sounds", "Recommended", r#"<folder source="hud/sounds" destination="hud/audio"/>"#, ""),
    ]);
    let night = group("Night", "SelectAtMostOne", &[
        option("Stars", "Optional", r#"<file source="hud/stars.lua"/>"#, ""),
        option("Moon", "Optional", r#"<file source="hud/moon.lua"/>"#, ""),
    ]);
    let visible = r#"<visible><dependencies operator="And"><flagDependency flag="theme" value="dark"/></dependencies></visible>"#;
    let after = r#"<conditionalFileInstalls><patterns><pattern><dependencies operator="And"><flagDependency flag="theme" value="dark"/></dependencies><files><file source="hud/glow.lua"/></files></pattern></patterns></conditionalFileInstalls>"#;
    config(REQUIRED, &[step("Look", "", &[colors, extras]), step("Night sky", visible, &[night])], after)
}

fn theme_files(version: &str) -> Vec<(&'static str, String)> {
    let mut files = vec![("hud/manifest.json", manifest("hud", version))];
    for name in ["hud/light.lua", "hud/dark.lua", "hud/map/a.lua", "hud/map/deep/b.lua", "hud/sounds/c.lua", "hud/stars.lua", "hud/moon.lua", "hud/glow.lua"] {
        files.push((name, name.to_owned()));
    }
    files
}

fn borrowed<'a>(files: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    files.iter().map(|(n, t)| (*n, t.as_str())).collect()
}

#[test]
fn the_suggested_options_are_installed_when_nothing_is_changed() {
    let lib = Library::new();
    let options = lib.ask(&themes(), &borrowed(&theme_files("1.0.0"))).unwrap();
    assert_eq!(options.name(), "Guild HUD");
    assert!(!options.remembers_choices());
    assert_eq!(options.visible_steps(), [0, 1]);
    assert_eq!(
        picked(&options),
        [
            ("Theme".to_owned(), names(&["Dark"])),
            ("Extras".to_owned(), names(&["Sounds"])),
            ("Night".to_owned(), names(&[])),
        ]
    );
    assert_eq!(lib.install(&options), ["audio/c.lua", "glow.lua", "manifest.json", "theme.lua"]);
    assert_eq!(fs::read_to_string(lib.mods.join("hud/theme.lua")).unwrap(), "hud/dark.lua");
    drop(options);
    assert!(lib.nothing_is_staged());
}

#[test]
fn a_choice_hides_the_pages_and_files_that_belong_to_another() {
    let lib = Library::new();
    let mut options = lib.ask(&themes(), &borrowed(&theme_files("1.0.0"))).unwrap();
    options.pick(1, 0, 1, true);
    options.pick(0, 0, 0, true);
    options.pick(0, 1, 0, true);
    options.pick(0, 1, 1, false);
    assert_eq!(options.visible_steps(), [0]);
    // The plan can be made again and again, and an earlier one does not get in the way.
    let (earlier, _) = options.plan(&UnpackProgress::default()).unwrap();
    assert_eq!(lib.install(&options), ["manifest.json", "map/a.lua", "map/deep/b.lua", "theme.lua"]);
    drop(earlier);
    assert_eq!(fs::read_to_string(lib.mods.join("hud/theme.lua")).unwrap(), "hud/light.lua");

    // Back to the dark theme: the moon is still picked.
    options.pick(0, 0, 1, true);
    assert!(options.is_picked(1, 0, 1));
    options.pick(1, 0, 0, true);
    assert!(options.is_picked(1, 0, 0) && !options.is_picked(1, 0, 1));
    options.pick(1, 0, 0, false);
    assert_eq!(picked(&options)[2].1, names(&[]));
}

#[test]
fn an_update_starts_with_the_earlier_choices() {
    let lib = Library::new();
    let mut options = lib.ask(&themes(), &borrowed(&theme_files("1.0.0"))).unwrap();
    options.pick(0, 0, 0, true);
    options.pick(0, 1, 1, false);
    lib.install(&options);
    drop(options);
    let record = read_install_marker(&lib.mods.join("hud")).unwrap();
    assert_eq!(record.options.as_ref().unwrap().groups.len(), 2);

    let mut options = lib.ask(&themes(), &borrowed(&theme_files("2.0.0"))).unwrap();
    assert!(options.remembers_choices());
    assert_eq!(
        picked(&options),
        [("Theme".to_owned(), names(&["Light"])), ("Extras".to_owned(), names(&[]))]
    );
    // The page that did not show then has the author's suggestions.
    options.pick(0, 0, 1, true);
    assert_eq!(options.visible_steps(), [0, 1]);

    // An option that is gone gives way to the suggestion, and new ones are not picked unasked.
    let renamed = themes().replace("\"Light\"", "\"Pale\"");
    let options = lib.ask(&renamed, &borrowed(&theme_files("2.0.0"))).unwrap();
    assert_eq!(picked(&options)[0].1, names(&["Dark"]));

    // A broken record only loses the choices.
    let file = lib.mods.join("hud").join(crate::INSTALL_MARKER_FILE);
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    json["options"] = serde_json::json!({"groups": 3});
    fs::write(&file, json.to_string()).unwrap();
    assert_eq!(read_install_marker(&lib.mods.join("hud")).unwrap().options, None);
}

#[test]
fn groups_keep_their_rules() {
    let lib = Library::new();
    let any = |names: &[(&str, &str)]| -> Vec<String> {
        names.iter().map(|(n, kind)| option(n, kind, "", "")).collect()
    };
    let groups = [
        group("one", "SelectExactlyOne", &any(&[("a", "NotUsable"), ("b", "CouldBeUsable"), ("c", "Optional")])),
        group("some", "SelectAtLeastOne", &any(&[("a", "Optional"), ("b", "Optional")])),
        group("all", "SelectAll", &any(&[("a", "Optional"), ("b", "Optional")])),
        group("fixed", "SelectExactlyOne", &any(&[("a", "Recommended"), ("b", "Required")])),
        group("locked", "SelectAny", &any(&[("a", "Required"), ("b", "Optional")])),
        group("dead", "SelectExactlyOne", &any(&[("a", "NotUsable")])),
    ];
    let xml = config(REQUIRED, &[step("", "", &groups)], "");
    let mut o = lib.ask(&xml, &[("hud/manifest.json", &manifest("hud", "1.0.0"))]).unwrap();
    let state = |o: &OptionsPlan| -> Vec<String> {
        picked(o).into_iter().map(|(_, names)| names.concat()).collect()
    };
    assert_eq!(state(&o), ["c", "a", "ab", "b", "a", ""]);
    // None of these is allowed.
    o.pick(0, 0, 0, true);
    o.pick(0, 0, 2, false);
    o.pick(0, 2, 0, false);
    o.pick(0, 3, 0, true);
    o.pick(0, 4, 0, false);
    o.pick(0, 5, 0, true);
    assert_eq!(state(&o), ["c", "a", "ab", "b", "a", ""]);
    assert!(o.is_locked(0, 3, 0) && o.is_locked(0, 2, 1) && !o.is_locked(0, 1, 0));

    o.pick(0, 1, 0, false);
    assert!(o.is_unanswered(0, 1), "one has to be picked again");
    o.pick(0, 1, 1, true);
    assert!((0..groups.len()).all(|g| !o.is_unanswered(0, g)));
}

#[test]
fn kinds_can_depend_on_the_library_and_on_earlier_choices() {
    let lib = Library::new();
    fs::create_dir_all(lib.mods.join("other")).unwrap();
    fs::write(lib.mods.join("other/manifest.json"), manifest("other", "1.0.0")).unwrap();
    let depends = |name: &str, condition: &str| {
        format!(
            r#"<plugin name="{name}"><description/><typeDescriptor><dependencyType><defaultType name="NotUsable"/><patterns><pattern><dependencies operator="Or">{condition}</dependencies><type name="Recommended"/></pattern></patterns></dependencyType></typeDescriptor></plugin>"#
        )
    };
    let first = group("first", "SelectAny", &[option("on", "Optional", "", r#"<flag name="x">1</flag>"#)]);
    let second = group("second", "SelectAny", &[
        depends("flag", r#"<flagDependency flag="x" value="1"/>"#),
        depends("installed", r#"<fileDependency file="other\manifest.json" state="Active"/>"#),
        depends("off", r#"<fileDependency file="FableExtMods/other/manifest.json" state="Inactive"/>"#),
        depends("absent", r#"<fileDependency file="nobody/manifest.json" state="Active"/><flagDependency flag="y" value="1"/>"#),
    ]);
    let xml = config(REQUIRED, &[step("1", "", &[first]), step("2", "", &[second])], "");
    let files = [("hud/manifest.json", &*manifest("hud", "1.0.0"))];
    let mut o = lib.ask(&xml, &files).unwrap();
    assert_eq!(picked(&o)[1].1, names(&["installed"]));
    o.pick(0, 0, 0, true);
    assert_eq!(picked(&o)[1].1, names(&["flag", "installed"]));

    crate::set_mod_enabled(&lib.mods, "other", false).unwrap();
    let o = lib.ask(&xml, &files).unwrap();
    assert_eq!(picked(&o)[1].1, names(&["off"]));
}

#[test]
fn priorities_and_order_decide_which_file_wins() {
    let lib = Library::new();
    let to = |source: &str, priority: i32| {
        format!(r#"<file source="hud/{source}" destination="hud/x.lua" priority="{priority}"/>"#)
    };
    let files = [
        ("hud/manifest.json", manifest("hud", "1.0.0")),
        ("hud/a", "a".to_owned()),
        ("hud/b", "b".to_owned()),
        ("hud/c", "c".to_owned()),
    ];
    for (a, b, c, winner) in [(0, 0, 0, "c"), (5, 0, 0, "a"), (0, 2, 1, "b")] {
        let g = group("g", "SelectAll", &[
            option("b", "Optional", &to("b", b), ""),
            option("c", "Optional", &to("c", c), ""),
        ]);
        let required = REQUIRED.replace("</req", &format!("{}</req", to("a", a)));
        let o = lib.ask(&config(&required, &[step("", "", &[g])], ""), &borrowed(&files)).unwrap();
        lib.install(&o);
        assert_eq!(fs::read_to_string(lib.mods.join("hud/x.lua")).unwrap(), winner);
    }
}

#[test]
fn wrapped_utf16_and_differently_spelled_installers_work() {
    let lib = Library::new();
    let g = group("g", "SelectAny", &[
        option("a", "Recommended", r#"<file source="HUD\A.lua" destination="Hud\Scripts\"/>"#, ""),
        option("b", "Recommended", r#"<file source="hud/a.lua" destination="hud/scripts/b.lua"/>"#, ""),
    ]);
    let required = r#"<requiredInstallFiles><folder source="core" destination="hud"/></requiredInstallFiles>"#;
    let xml = config(required, &[step("", "", &[g])], "").replace("UTF-8", "UTF-16");
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    let path = lib.tmp.path().join("wrapped.zip");
    let entries = [
        ("My HUD/FOMOD/moduleconfig.xml".to_owned(), bytes),
        ("My HUD/core/manifest.json".to_owned(), manifest("hud", "1.0.0").into_bytes()),
        ("My HUD/hud/a.lua".to_owned(), b"a".to_vec()),
    ];
    write_zip_entries(&path, &entries).unwrap();
    let o = lib.open(&path).unwrap();
    let (plan, left_out) = o.plan(&UnpackProgress::default()).unwrap();
    assert!(left_out.is_empty(), "{left_out:?}");
    commit_install(plan, CommitOptions::default()).unwrap();
    let found: Vec<String> = lib.files("hud").iter().map(|f| f.to_lowercase()).collect();
    assert_eq!(found, ["manifest.json", "scripts/a.lua", "scripts/b.lua"]);
    // Two copies of one file are not tied together.
    let scripts: Vec<PathBuf> = fs::read_dir(lib.mods.join("hud"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    assert_eq!(scripts.len(), 1);
    let mut both = fs::read_dir(&scripts[0]).unwrap().map(|e| e.unwrap().path());
    let (first, second) = (both.next().unwrap(), both.next().unwrap());
    fs::write(first, "changed").unwrap();
    assert_eq!(fs::read_to_string(second).unwrap(), "a");
}

#[test]
fn a_mod_at_the_top_of_the_archive_does_not_get_the_installer() {
    let lib = Library::new();
    let g = group("g", "SelectAny", &[option("a", "Recommended", r#"<file source="more.lua" destination="extra.lua"/>"#, "")]);
    let required = r#"<requiredInstallFiles><folder source="" destination=""/></requiredInstallFiles>"#;
    let o = lib
        .ask(&config(required, &[step("", "", &[g])], ""), &[("manifest.json", &manifest("hud", "1.0.0")), ("more.lua", "m")])
        .unwrap();
    assert_eq!(lib.install(&o), ["extra.lua", "manifest.json", "more.lua"]);
}

#[test]
fn files_outside_a_mod_are_named_and_options_without_a_mod_are_refused() {
    let lib = Library::new();
    let g = group("g", "SelectExactlyOne", &[
        option("with", "Optional", r#"<file source="hud/manifest.json"/><file source="readme.txt"/>"#, ""),
        option("without", "Optional", r#"<file source="readme.txt"/>"#, ""),
    ]);
    let files = [("hud/manifest.json", &*manifest("hud", "1.0.0")), ("readme.txt", "r")];
    let mut o = lib.ask(&config("", &[step("", "", &[g])], ""), &files).unwrap();
    let (_, left_out) = o.plan(&UnpackProgress::default()).unwrap();
    assert_eq!(left_out, ["readme.txt"]);
    o.pick(0, 0, 1, true);
    let err = o.plan(&UnpackProgress::default()).unwrap_err();
    assert!(matches!(err, InstallError::OptionsWithoutMod(_)), "{err}");
}

#[test]
fn hostile_and_broken_installers_are_refused_and_leave_nothing_behind() {
    let lib = Library::new();
    let files = [("hud/manifest.json", &*manifest("hud", "1.0.0")), ("hud/a.lua", "a")];
    let with = |rule: &str| {
        config(REQUIRED, &[step("", "", &[group("g", "SelectAny", &[option("a", "Recommended", rule, "")])])], "")
    };
    // Found out while reading, so the player never sees the options.
    for rule in [
        r#"<file source="hud/a.lua" destination="../../evil.dll"/>"#,
        r#"<file source="hud/a.lua" destination="C:\Windows\evil.dll"/>"#,
        r#"<file source="hud/a.lua" destination="/evil.dll"/>"#,
        r#"<file source="hud/a.lua" destination="\\server\share\evil.dll"/>"#,
        r#"<file source="hud/a.lua" destination="hud/a.lua:stream"/>"#,
        r#"<file source="hud/a.lua" destination="hud/NUL"/>"#,
        r#"<file source="../../../secret.txt" destination="hud/x"/>"#,
        r#"<folder source="hud/../.." destination="hud"/>"#,
        r#"<file destination="hud/x"/>"#,
    ] {
        let err = lib.ask(&with(rule), &files).unwrap_err();
        assert!(matches!(err, InstallError::BrokenOptions { .. }), "{rule}: {err}");
    }
    let deep = format!("{}{}", "<dependencies>".repeat(5_000), "</dependencies>".repeat(5_000));
    let bomb = r#"<!DOCTYPE c [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;&a;">]>"#;
    for xml in [
        with("").replace("</config>", ""),
        with("").replace("SelectAny", "SelectNicely"),
        with("").replace("Recommended", "Lovely"),
        with("").replace("<config>", &format!("{bomb}<config>")),
        with("").replace("<conditionFlags>", &format!("<x>{deep}</x><conditionFlags>")).replace("<installStep name=\"\">", &format!("<installStep name=\"\"><visible>{deep}</visible>")),
        config(REQUIRED, &[step("", "", &[group("g", "SelectAny", &vec![option("a", "Optional", "", ""); 1_001])])], ""),
    ] {
        // A folder, because so much of the same in a zip is refused before anyone reads it.
        let folder = lib.tmp.path().join("folder");
        fs::create_dir_all(folder.join("fomod")).unwrap();
        fs::write(folder.join("fomod/ModuleConfig.xml"), &xml).unwrap();
        let err = lib.open(&folder).unwrap_err();
        assert!(matches!(err, InstallError::BrokenOptions { .. }), "{err}");
    }
    // Found out when the files are put together.
    for rule in [
        r#"<file source="hud/gone.lua"/>"#,
        r#"<folder source="hud/gone"/>"#,
        r#"<file source="hud/a.lua" destination="hud/x"/><file source="hud/a.lua" destination="hud/x/y"/>"#,
    ] {
        let o = lib.ask(&with(rule), &files).unwrap();
        let err = o.plan(&UnpackProgress::default()).unwrap_err();
        assert!(matches!(err, InstallError::BrokenOptions { .. }), "{rule}: {err}");
    }
    assert!(lib.nothing_is_staged() && lib.files("").is_empty());
}

#[test]
fn copying_a_folder_again_and_again_hits_the_limits() {
    let lib = Library::new();
    let rules: String =
        (0..30).map(|i| format!(r#"<folder source="hud" destination="hud/{i}"/>"#)).collect();
    let xml = config(REQUIRED, &[step("", "", &[group("g", "SelectAll", &[option("a", "Optional", &rules, "")])])], "");
    let big = "x".repeat(1_000);
    let zip = lib.zip(xml.as_bytes(), &[("hud/manifest.json", &manifest("hud", "1.0.0")), ("hud/big", &big)]);
    let normal = ArchiveLimits::default();
    for limits in [
        ArchiveLimits { max_entries: 20, ..normal },
        ArchiveLimits { max_unpacked_bytes: 20_000, ..normal },
    ] {
        let Prepared::Options(o) =
            prepare_install_or_ask(&lib.mods, &zip, &limits, &UnpackProgress::default()).unwrap()
        else {
            panic!("no options");
        };
        let err = o.plan(&UnpackProgress::default()).unwrap_err();
        assert!(matches!(err, InstallError::BrokenOptions { .. }), "{err}");
    }
}

#[test]
fn an_installer_can_need_files_of_the_library() {
    let lib = Library::new();
    let needs = r#"<moduleDependencies operator="And"><fileDependency file="base_mod/manifest.json" state="Active"/><gameDependency version="1.0"/></moduleDependencies>"#;
    let g = group("g", "SelectAny", &[option("a", "Optional", "", "")]);
    let xml = config(&format!("{needs}{REQUIRED}"), &[step("", "", &[g])], "");
    let files = [("hud/manifest.json", &*manifest("hud", "1.0.0"))];
    let err = lib.ask(&xml, &files).unwrap_err();
    assert!(err.to_string().contains("base_mod/manifest.json"), "{err}");
    fs::create_dir_all(lib.mods.join("base_mod")).unwrap();
    fs::write(lib.mods.join("base_mod/manifest.json"), manifest("base_mod", "1.0.0")).unwrap();
    lib.ask(&xml, &files).unwrap();
}

#[test]
fn cancelling_leaves_the_options_open_and_no_files() {
    let lib = Library::new();
    let o = lib.ask(&themes(), &borrowed(&theme_files("1.0.0"))).unwrap();
    let progress = UnpackProgress::default();
    progress.cancel();
    assert!(matches!(o.plan(&progress), Err(InstallError::Cancelled)));
    assert_eq!(fs::read_dir(lib.mods.join("_incoming")).unwrap().count(), 1);
    lib.install(&o);
}

#[test]
fn a_caller_that_cannot_ask_gets_an_error_and_a_plain_mod_a_plan() {
    let lib = Library::new();
    let limits = ArchiveLimits::default();
    let zip = lib.zip(themes().as_bytes(), &borrowed(&theme_files("1.0.0")));
    let err = prepare_install(&lib.mods, &zip, &limits).unwrap_err();
    assert!(matches!(err, InstallError::FomodWithChoices(_)), "{err}");

    let layout_only = config(REQUIRED, &[], "").replace(r#"<installSteps order="Explicit"></installSteps>"#, "");
    let zip = lib.zip(layout_only.as_bytes(), &[("hud/manifest.json", &manifest("hud", "1.0.0"))]);
    let plan = prepare_install(&lib.mods, &zip, &limits).unwrap();
    assert!(matches!(&plan.payload, PlannedPayload::Mods { mods, .. } if mods.len() == 1));
    commit_install(plan, CommitOptions::default()).unwrap();
    let marker: InstallMarker = read_install_marker(&lib.mods.join("hud")).unwrap();
    assert_eq!(marker.options, None);
    write_install_marker(&lib.mods.join("hud"), &marker).unwrap();
    let text = fs::read_to_string(lib.mods.join("hud").join(crate::INSTALL_MARKER_FILE)).unwrap();
    assert!(!text.contains("options"));
}
