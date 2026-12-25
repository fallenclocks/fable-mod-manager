use super::*;
use crate::online::nxm::{BadLink, NxmLink};

const VORTEX: &str = r#""C:\Program Files\Black Tree Gaming Ltd\Vortex\Vortex.exe" "-d" "%1""#;
const EXE_PATH: &str = r"C:\Apps\fable-mod-manager.exe";

struct Fixture {
    dir: tempfile::TempDir,
    registry: MemoryRegistry,
}

impl Fixture {
    fn new() -> Self {
        Self { dir: tempfile::TempDir::new().unwrap(), registry: MemoryRegistry::default() }
    }

    fn handler(&self, exe: &str) -> LinkHandler {
        LinkHandler::new(Box::new(self.registry.clone()), exe.into(), self.dir.path())
    }

    fn set(&self, user: bool, key: &str, value: &str, text: &str) {
        let at = (user, key.to_owned(), value.to_owned());
        self.registry.0.lock().unwrap().insert(at, RegistryText::plain(text));
    }

    fn all(&self) -> std::collections::BTreeMap<(bool, String, String), RegistryText> {
        self.registry.0.lock().unwrap().clone()
    }
}

#[test]
fn taking_over_from_vortex_and_giving_back_leaves_everything_as_it_was() {
    let f = Fixture::new();
    f.set(true, KEY, "", "URL:nxm");
    f.set(true, KEY, "URL Protocol", "");
    let command = RegistryText { text: VORTEX.to_owned(), expand: true };
    f.registry.clone().write(COMMAND, "", &command).unwrap();
    let before = f.all();
    let mut h = f.handler(EXE_PATH);
    assert_eq!(h.owner(), LinkOwner::Other("Vortex".to_owned()));
    assert_eq!(f.all(), before, "looking changes nothing");
    h.take().unwrap();
    assert_eq!(h.owner(), LinkOwner::ThisApp);
    assert_eq!(h.previous_owner().as_deref(), Some("Vortex"));
    // Asking twice must not make this app its own predecessor.
    h.take().unwrap();
    // Neither must a copy in another folder.
    let mut moved = f.handler(r"D:\New\fable-mod-manager.exe");
    assert_eq!(moved.owner(), LinkOwner::OtherCopy);
    moved.take().unwrap();
    assert_eq!(moved.previous_owner().as_deref(), Some("Vortex"));
    moved.give_back().unwrap();
    assert_eq!(f.all(), before);
    assert!(!f.dir.path().join("nxm-links-before.json").exists());
}

#[test]
fn an_owner_for_all_users_is_seen_and_comes_back_by_itself() {
    let f = Fixture::new();
    f.set(false, COMMAND, "", r"C:\MO 2\nxmhandler.exe %1");
    let before = f.all();
    let mut h = f.handler(EXE_PATH);
    assert_eq!(h.owner(), LinkOwner::Other("Mod Organizer 2".to_owned()));
    h.take().unwrap();
    assert_eq!((h.owner(), h.previous_owner().as_deref()), (LinkOwner::ThisApp, Some("Mod Organizer 2")));
    h.give_back().unwrap();
    assert_eq!(f.all(), before);
}

#[test]
fn a_program_that_took_the_links_later_keeps_them() {
    let f = Fixture::new();
    let mut h = f.handler(EXE_PATH);
    assert_eq!(h.owner(), LinkOwner::Nobody);
    h.take().unwrap();
    f.set(true, COMMAND, "", VORTEX);
    let theirs = f.all();
    h.give_back().unwrap();
    assert_eq!(f.all(), theirs);
}

#[test]
fn a_choice_in_windows_settings_is_reported_and_not_touched() {
    let f = Fixture::new();
    f.set(true, CHOICE, "ProgId", "AppX123");
    let mut h = f.handler(EXE_PATH);
    assert_eq!(h.owner(), LinkOwner::WindowsChoice);
    h.take().unwrap();
    assert_eq!(h.owner(), LinkOwner::WindowsChoice);
    assert_eq!(f.all()[&(true, CHOICE.to_owned(), "ProgId".to_owned())].text, "AppX123");
}

#[test]
fn nothing_changes_when_the_previous_owner_cannot_be_remembered() {
    let f = Fixture::new();
    f.set(true, COMMAND, "", VORTEX);
    let before = f.all();
    std::fs::create_dir(f.dir.path().join("nxm-links-before.json")).unwrap();
    assert!(f.handler(EXE_PATH).take().is_err());
    assert_eq!(f.all(), before);
}

#[test]
fn a_link_is_passed_on_as_one_argument_and_never_to_this_app() {
    let f = Fixture::new();
    let theirs = f.dir.path().join("My Tools").join("Vortex.exe");
    std::fs::create_dir(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, b"").unwrap();
    let link = "nxm://skyrim/mods/1/files/2?key=a&expires=3";
    for command in [
        format!(r#""{}" -d "%1""#, theirs.display()),
        format!("{} -d %1", theirs.display()),
    ] {
        f.set(true, COMMAND, "", &command);
        let mut h = f.handler(EXE_PATH);
        h.take().unwrap();
        let (name, program, args) = h.pass_on(link).unwrap();
        assert_eq!((name.as_str(), &program), ("Vortex", &theirs));
        assert_eq!(args, ["-d", link]);
        h.give_back().unwrap();
    }
    for command in [
        format!(r#""{EXE_PATH}" --nxm "%1""#),
        r#""vortex.exe" "%1""#.to_owned(),
        r#""C:\gone\Vortex.exe" "%1""#.to_owned(),
        format!("\"{}\"", theirs.display()),
        String::new(),
    ] {
        f.set(true, COMMAND, "", &command);
        assert!(f.handler(EXE_PATH).pass_on(link).is_none(), "{command}");
    }
}

#[test]
fn only_a_link_alone_is_taken_from_the_command_line() {
    let args = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let link = "nxm://fable/mods/1/files/2";
    assert!(link_argument(&args(&["C:/a.zip"])).is_none());
    for good in [args(&["--nxm", link]), args(&[link])] {
        assert!(matches!(link_argument(&good), Some(Ok(NxmLink::File(_)))));
    }
    for bad in [
        args(&["--nxm", link, "--game-dir=C:/evil"]),
        args(&["--nxm", link, "C:/evil.zip"]),
        args(&["--nxm"]),
        args(&["--nxm", "C:/evil.zip"]),
        args(&["C:/evil.zip", link]),
    ] {
        assert_eq!(link_argument(&bad), Some(Err(BadLink)), "{bad:?}");
    }
}

#[test]
fn the_real_registry_works_the_same_in_a_place_of_its_own() {
    // Far away from the `nxm` of this PC.
    let root = format!(r"Software\FableModManagerTest-{}\", std::process::id());
    let real = WindowsLinkRegistry { root: root.clone() };
    let dir = tempfile::TempDir::new().unwrap();
    let mut h = LinkHandler::new(Box::new(real.clone()), EXE_PATH.into(), dir.path());
    let old = RegistryText { text: r"%ProgramFiles%\Vortex.exe %1".to_owned(), expand: true };
    real.clone().write(COMMAND, "", &old).unwrap();
    real.clone().write(KEY, "URL Protocol", &RegistryText::plain("")).unwrap();
    h.take().unwrap();
    assert_eq!(real.user(COMMAND, "").unwrap().text, h.our_command());
    h.give_back().unwrap();
    assert_eq!(real.user(COMMAND, ""), Some(old));
    assert_eq!(real.user(KEY, "URL Protocol"), Some(RegistryText::plain("")));
    assert_eq!(real.user(KEY, ""), None);
    // Nothing was there before: nothing is left, up to the key itself.
    let mut clean = real.clone();
    clean.remove(COMMAND, "").unwrap();
    clean.remove(COMMAND, "").unwrap();
    clean.remove(KEY, "URL Protocol").unwrap();
    h.take().unwrap();
    h.give_back().unwrap();
    for key in [COMMAND, KEY] {
        assert_eq!(real.user(key, ""), None);
    }
    for key in [r"Software\Classes", "Software", ""] {
        crate::win_shell::remove_empty_user_registry_key(format!("{root}{key}").trim_end_matches('\\'));
    }
}
