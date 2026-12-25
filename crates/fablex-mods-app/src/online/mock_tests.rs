//! Downloads and sign-ins against the stand-in for Nexus Mods and GitHub.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fablex_install::{ModOrigin, SourceUrl};
use tempfile::TempDir;

use super::account::{NexusSignIn, SignInError};
use super::download::{Again, Arrived, Progress, Source, Stopped, Task};
use super::github::GithubLink;
use super::mock::{MockSites, Trouble, GOOD_CODE, GOOD_KEY, GOOD_PASS};
use super::nexus::{Limits, NexusError};
use super::nxm::{NxmFile, NxmLink, NxmPass};
use super::oauth::SignIn;
use super::secrets::{MemorySecret, SecretStore};
use super::web::{Secret, WebError};
use super::NexusConfig;
use crate::fableext_setup::CancelFlag;

struct Bench {
    dir: TempDir,
    sites: MockSites,
    store: Arc<MemorySecret>,
    sign_in: NexusSignIn,
    limits: Limits,
    progress: Arc<Mutex<Progress>>,
}

const BODY: &[u8] = &[7; 5000];

impl Bench {
    fn new(premium: bool) -> Self {
        let sites = MockSites::new();
        sites.state().premium = premium;
        sites.add_file(12, 345, "1.0", BODY);
        let store = Arc::new(MemorySecret::default());
        let config = NexusConfig {
            game: Some("fable".to_owned()),
            client_id: Some("test-client".to_owned()),
            personal_keys: true,
        };
        let sign_in = NexusSignIn::new(&config, store.clone());
        let bench = Self {
            dir: TempDir::new().unwrap(),
            sites,
            store,
            sign_in,
            limits: Limits::default(),
            progress: Arc::default(),
        };
        bench.key(GOOD_KEY).unwrap();
        bench
    }

    fn key(&self, key: &str) -> Result<super::nexus::Account, SignInError> {
        let cancel = CancelFlag::default();
        self.sign_in.with_key(&self.sites, &self.limits, &Secret::new(key), &cancel)
    }

    fn get(&self, source: Source) -> Result<Arrived, Stopped> {
        Task {
            web: Arc::new(self.sites.clone()),
            limits: self.limits.clone(),
            sign_in: Some(self.sign_in.clone()),
            source,
            folder: self.dir.path().to_path_buf(),
            part: self.part(),
            progress: self.progress.clone(),
            cancel: CancelFlag::default(),
        }
        .run()
    }

    fn part(&self) -> PathBuf {
        self.dir.path().join("1.part")
    }

    fn trouble(&self, trouble: Trouble) {
        self.sites.state().trouble = trouble;
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn nexus(pass: Option<&str>) -> Source {
    let expires = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 600;
    Source::Nexus(NxmFile {
        game: "fable".to_owned(),
        mod_id: 12,
        file_id: 345,
        pass: pass.map(|key| NxmPass { key: Secret::new(key), expires, user_id: Some(9) }),
    })
}

fn github(url: &str) -> Source {
    Source::Github(GithubLink::parse(&SourceUrl::parse(url).unwrap()).unwrap())
}

fn again(result: Result<Arrived, Stopped>) -> Again {
    match result {
        Err(Stopped::Failed { again, .. }) => again,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_premium_account_downloads_directly_and_a_free_one_with_the_pass_of_the_site() {
    for (premium, pass) in [(true, None), (true, Some(GOOD_PASS)), (false, Some(GOOD_PASS))] {
        let b = Bench::new(premium);
        let got = b.get(nexus(pass)).unwrap();
        assert_eq!(std::fs::read(&got.path).unwrap(), BODY);
        assert_eq!(got.path.file_name().unwrap(), "Boots-12-345.zip");
        assert!(got.confirmed);
        assert_eq!(got.sha256, crate::updater::sha256_file_hex(&got.path).unwrap());
        let origin =
            ModOrigin::Nexus { game: "fable".into(), mod_id: 12, file_id: 345, version: "1.0".into() };
        assert_eq!(got.origin, origin);
        assert_eq!(b.progress.lock().unwrap().title.as_deref(), Some("Better Boots 1.0"));
        // The same file again does not replace the first one.
        *b.progress.lock().unwrap() = Progress::default();
        b.get(nexus(pass)).unwrap();
        assert_eq!(b.files(), ["Boots-12-345 (2).zip", "Boots-12-345.zip"]);
    }
}

#[test]
fn a_free_account_is_sent_to_the_button_on_the_site() {
    let b = Bench::new(false);
    assert_eq!(again(b.get(nexus(None))), Again::FromPage);
    assert_eq!(again(b.get(nexus(Some("made-up")))), Again::FromPage);
    b.trouble(Trouble::LinkOver);
    assert_eq!(again(b.get(nexus(Some(GOOD_PASS)))), Again::FromPage);
    // A link whose time is over is not even tried.
    let before = b.sites.state().asked.len();
    let Source::Nexus(mut file) = nexus(Some(GOOD_PASS)) else { unreachable!() };
    file.pass.as_mut().unwrap().expires = 1;
    assert_eq!(again(b.get(Source::Nexus(file))), Again::FromPage);
    assert_eq!(b.sites.state().asked.len(), before);
    assert!(b.files().is_empty());
}

#[test]
fn after_too_many_requests_nobody_is_asked_until_the_time_is_over() {
    let b = Bench::new(true);
    b.trouble(Trouble::Limited);
    let Again::After(until) = again(b.get(nexus(None))) else { panic!() };
    let secs = until.duration_since(UNIX_EPOCH).unwrap().as_secs();
    assert!(until > SystemTime::now() && secs.is_multiple_of(3600), "the next full hour");
    b.trouble(Trouble::None);
    let before = b.sites.state().asked.len();
    assert_eq!(again(b.get(nexus(None))), Again::After(until));
    assert_eq!(b.sites.state().asked.len(), before);
    // GitHub is somebody else.
    b.sites.state().release.push(("roads.zip".to_owned(), BODY.to_vec()));
    b.get(github("https://github.com/me/roads")).unwrap();
    b.trouble(Trouble::Limited);
    *b.progress.lock().unwrap() = Progress::default();
    let Again::After(until) = again(b.get(github("https://github.com/me/roads"))) else { panic!() };
    let wait = until.duration_since(SystemTime::now()).unwrap();
    assert!(wait > Duration::from_secs(110) && wait <= Duration::from_secs(120));
}

#[test]
fn trouble_leaves_no_file_behind_that_could_be_installed() {
    for (trouble, expected) in [
        (Trouble::Offline, Again::Yes),
        (Trouble::ServerError, Again::Yes),
        (Trouble::Moderated, Again::No),
        (Trouble::Garbage, Again::No),
        (Trouble::WrongSize, Again::Yes),
        (Trouble::WrongContent, Again::Yes),
        (Trouble::OtherHost, Again::No),
        (Trouble::Redirect, Again::No),
        (Trouble::BreaksOff, Again::Yes),
    ] {
        let b = Bench::new(true);
        b.trouble(trouble);
        assert_eq!(again(b.get(nexus(None))), expected, "{trouble:?}");
        assert!(b.files().iter().all(|f| f == "1.part"), "{trouble:?}: {:?}", b.files());
        let kept = std::fs::metadata(b.part()).map_or(0, |m| m.len());
        assert_eq!(kept, if trouble == Trouble::BreaksOff { 2500 } else { 0 }, "{trouble:?}");
        // Once it is over, trying again works, and goes on where it broke off.
        b.trouble(Trouble::None);
        b.get(nexus(None)).unwrap();
    }
}

#[test]
fn hostile_names_stay_names_and_a_missing_fingerprint_is_said() {
    let b = Bench::new(true);
    b.trouble(Trouble::EvilNames);
    let got = b.get(nexus(None)).unwrap();
    assert_eq!(got.path, b.dir.path().join("mod con.zip"));
    assert_eq!(b.progress.lock().unwrap().title.as_deref(), Some("Boots  of evil 1.0"));
    b.trouble(Trouble::NoFingerprint);
    *b.progress.lock().unwrap() = Progress::default();
    assert!(!b.get(nexus(None)).unwrap().confirmed);
}

#[test]
fn a_github_release_needs_no_account() {
    let b = Bench::new(false);
    b.sign_in.sign_out().unwrap();
    b.sites.state().release.push(("roads.zip".to_owned(), BODY.to_vec()));
    b.sites.state().release.push(("notes.txt".to_owned(), b"x".to_vec()));
    let got = b.get(github("https://github.com/me/roads/releases/tag/v2.0.0")).unwrap();
    assert!(got.confirmed);
    assert_eq!(got.origin.page().unwrap().as_str(), "https://github.com/me/roads/releases");
    let of = |url: &str| {
        *b.progress.lock().unwrap() = Progress::default();
        b.get(github(url))
    };
    assert_eq!(again(of("https://github.com/me/other")), Again::No);
    assert_eq!(again(of("https://github.com/me/roads/releases/download/v2.0.0/x.zip")), Again::No);
    b.sites.state().release.push(("roads-4k.7z".to_owned(), BODY.to_vec()));
    let Err(Stopped::Choose { tag, files }) = of("https://github.com/me/roads") else { panic!() };
    assert_eq!((tag.as_str(), files.len()), ("v2.0.0", 2));
    of("https://github.com/me/roads/releases/download/v2.0.0/roads-4k.7z").unwrap();
    for trouble in [Trouble::WrongContent, Trouble::OtherHost, Trouble::Garbage] {
        b.trouble(trouble);
        again(of("https://github.com/me/roads/releases/download/v2.0.0/roads.zip"));
    }
    assert_eq!(b.files().iter().filter(|f| f.ends_with("zip")).count(), 1);
}

#[test]
fn a_key_is_kept_only_when_nexus_accepts_it_and_sign_out_removes_it() {
    let b = Bench::new(false);
    let who = b.sign_in.who().unwrap().unwrap();
    assert_eq!((who.name.as_str(), who.is_premium), ("Tester", false));
    assert!(!b.store.load().unwrap().unwrap().reveal().contains("private@"));
    assert_eq!(b.key("wrong"), Err(SignInError::Nexus(NexusError::SignIn)));
    assert_eq!(b.key("a\nb"), Err(SignInError::Nexus(NexusError::Web(WebError::Blocked))));
    assert!(b.sign_in.who().unwrap().is_some(), "the old one still works");
    // A released app does not use a key from a test build.
    let released = NexusSignIn::new(&NexusConfig::released(), b.store.clone());
    assert_eq!(released.who(), Ok(None));
    b.sign_in.sign_out().unwrap();
    assert_eq!(b.store.load(), Ok(None));
    assert_eq!(b.get(nexus(Some(GOOD_PASS))), Err(Stopped::SignIn));
}

#[test]
fn signing_in_through_the_browser_keeps_only_the_long_token() {
    use std::io::{Read, Write};
    let b = Bench::new(true);
    b.sign_in.sign_out().unwrap();
    let begun = SignIn::begin("test-client").unwrap();
    let page = begun.page.to_string();
    let field = |name: &str| {
        let from = page.split_once(&format!("{name}=")).unwrap().1;
        super::nxm::decode(from.split('&').next().unwrap()).unwrap()
    };
    assert!(page.starts_with("https://users.nexusmods.com/oauth/authorize?"));
    let (state, redirect) = (field("state"), field("redirect_uri"));
    let browser = std::thread::spawn(move || {
        let mut s = std::net::TcpStream::connect(redirect.strip_prefix("http://").unwrap()).unwrap();
        write!(s, "GET /?code={}&state={state} HTTP/1.1\r\n\r\n", super::web::encode(GOOD_CODE)).unwrap();
        s.read_to_string(&mut String::new()).unwrap();
    });
    let cancel = CancelFlag::default();
    let who = b.sign_in.with_browser(&b.sites, begun, &cancel).unwrap();
    browser.join().unwrap();
    assert!(who.is_premium);
    let saved = b.store.load().unwrap().unwrap();
    assert!(saved.reveal().contains("refresh-1") && !saved.reveal().contains("access"));
    // The pass of the mock is good for no time at all, so each request needs a new one.
    b.get(nexus(None)).unwrap();
    assert!(b.store.load().unwrap().unwrap().reveal().contains("refresh-3"));
    // Nexus ends the sign-in.
    b.sites.state().refresh = 77;
    assert_eq!(b.sign_in.credential(&b.sites, &cancel).unwrap_err(), NexusError::SignIn);
}

#[test]
fn an_abandoned_sign_in_ends_when_it_is_cancelled() {
    let b = Bench::new(true);
    let cancel = CancelFlag::default();
    cancel.cancel();
    let begun = SignIn::begin("test-client").unwrap();
    let got = b.sign_in.with_browser(&b.sites, begun, &cancel);
    assert_eq!(got, Err(SignInError::Nexus(NexusError::Web(WebError::Cancelled))));
    assert!(NxmLink::looks_like_one(" NXM://x"));
}
