//! Downloads as the player sees them, against the stand-in for Nexus Mods and GitHub.

use egui::PointerButton;
use egui_kittest::kittest::Queryable;
use tempfile::TempDir;

use super::*;
use crate::app::pointer_tests::{many, window_on, Window};
use crate::app::slow_job_tests::draw_until;
use crate::online::link_handler::{MemoryRegistry, RegistryText};
use crate::online::mock::{MockSites, Trouble, GOOD_KEY, GOOD_PASS};
use crate::online::secrets::MemorySecret;

const COMMAND: &str = r"Software\Classes\nxm\shell\open\command";

/// Remembers what was opened instead of opening it.
#[derive(Debug, Clone, Default)]
struct Shell(Arc<Mutex<Vec<String>>>);

impl AppPlatform for Shell {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        None
    }
    fn open_local_path(&mut self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn open_web_address(&mut self, url: &SourceUrl) -> Result<(), String> {
        self.0.lock().unwrap().push(url.to_string());
        Ok(())
    }
    fn start_program(&mut self, program: &Path, args: &[String]) -> Result<(), String> {
        self.0.lock().unwrap().push(format!("{} {}", program.display(), args.join(" ")));
        Ok(())
    }
}

struct Bench {
    w: Window,
    sites: MockSites,
    store: Arc<MemorySecret>,
    registry: MemoryRegistry,
    opened: Shell,
    dir: TempDir,
}

fn mod_zip(id: &str, version: &str) -> Vec<u8> {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.zip");
    let text = format!(r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "{version}"}}"#);
    fablex_install::write_zip_entries(&path, &[(format!("{id}/manifest.json"), text.into_bytes())]).unwrap();
    fs::read(path).unwrap()
}

impl Bench {
    fn with(nexus: NexusConfig) -> Self {
        let game = TempDir::new().unwrap();
        many(&game, 3);
        crate::bootstrap::bootstrap_layout(game.path()).unwrap();
        let mut w = window_on(game, ViewDensity::Compact, [1024.0, 1400.0]);
        let sites = MockSites::new();
        sites.add_file(12, 345, "1.0", &mod_zip("boots", "1.0.0"));
        sites.state().release.push(("roads.zip".to_owned(), mod_zip("roads", "1.0.0")));
        let (store, registry) = (Arc::new(MemorySecret::default()), MemoryRegistry::default());
        let (opened, dir) = (Shell::default(), TempDir::new().unwrap());
        let links = LinkHandler::new(
            Box::new(registry.clone()),
            r"C:\Apps\fable-mod-manager.exe".into(),
            dir.path(),
        );
        let app = w.h.state_mut();
        app.platform = Box::new(opened.clone());
        app.set_online(OnlineSetup {
            web: Arc::new(sites.clone()),
            nexus,
            secrets: store.clone(),
            links: Some(links),
        });
        w.h.run_steps(3);
        Self { w, sites, store, registry, opened, dir }
    }

    /// A build for testers, signed in.
    fn signed_in(premium: bool) -> Self {
        let mut b = Self::with(NexusConfig::for_testers(Some("fable".to_owned())));
        b.sites.state().premium = premium;
        b.page(ActivePage::Preferences);
        b.w.h.state_mut().online.key_input = GOOD_KEY.to_owned();
        b.w.h.run_steps(3);
        b.click("Sign in with key");
        b.until(|app| app.online.who.is_some());
        b.w.h.state_mut().toasts.clear();
        b
    }

    fn page(&mut self, page: ActivePage) {
        self.w.h.state_mut().navigate_to_page(page);
        self.w.h.run_steps(3);
    }

    fn click(&mut self, label: &str) {
        let at = self.w.rect(label).center();
        // Work in the background may ask for frames, so this does not wait until none is needed.
        self.w.h.event(egui::Event::PointerMoved(at));
        self.w.h.step();
        for pressed in [true, false] {
            self.w.h.event(egui::Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            self.w.h.step();
        }
        self.w.h.run_steps(3);
    }

    fn until(&mut self, done: impl Fn(&ModsApp) -> bool) {
        draw_until(&mut self.w.h, done);
        self.w.h.run_steps(3);
    }

    fn paste(&mut self, link: &str) {
        self.w.h.state_mut().open_tool(ToolsTab::Downloads);
        self.w.h.state_mut().online.link_input = link.to_owned();
        self.w.h.run_steps(3);
        self.click("Download");
    }

    fn sees(&self, text: &str) -> bool {
        self.w.h.query_all_by_label_contains(text).next().is_some()
    }

    fn asked(&self) -> usize {
        self.sites.state().asked.len()
    }

    fn outside(&mut self, link: &str) {
        self.w.h.state_mut().open_outside_link(NxmLink::parse(link));
        self.w.h.run_steps(3);
    }

    fn toast(&self) -> String {
        self.w.app().toasts.last().map(|t| t.message.clone()).unwrap_or_default()
    }

    fn marker(&self, id: &str) -> fablex_install::InstallMarker {
        let report = self.w.app().report.as_ref().unwrap();
        report.mods.iter().find(|m| m.mod_id == id).unwrap().install_marker.clone().unwrap()
    }
}

fn is_ready(app: &ModsApp) -> bool {
    app.online.downloads.iter().any(|d| matches!(d.state, State::Ready { .. }))
}

fn has_failed(app: &ModsApp) -> bool {
    app.online.downloads.iter().any(|d| matches!(d.state, State::Failed { .. }))
}

fn pass() -> String {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    format!("nxm://fable/mods/12/files/345?key={GOOD_PASS}&expires={}&user_id=9", now + 600)
}

#[test]
fn a_github_mod_is_installed_only_after_the_usual_question_and_knows_its_source() {
    let mut b = Bench::with(NexusConfig::released());
    b.paste("https://github.com/me/roads/releases/latest");
    b.until(is_ready);
    b.page(ActivePage::Mods);
    assert!(b.sees("roads v2.0.0 is ready to install."));
    assert!(b.w.app().active_install_plan.is_none(), "nothing opens by itself");
    b.click("Install…");
    b.until(|app| app.active_install_plan.is_some());
    assert!(!b.w._game.path().join("FableExtMods/roads").exists());
    b.w.h.state_mut().install_confirmed_plan();
    b.until(|app| app.report.as_ref().unwrap().mods.iter().any(|m| m.mod_id == "roads"));
    let marker = b.marker("roads");
    let origin = ModOrigin::Github {
        owner: "me".into(),
        repo: "roads".into(),
        tag: "v2.0.0".into(),
        asset: "roads.zip".into(),
    };
    assert_eq!(marker.source_url, origin.page());
    assert_eq!(marker.origin, Some(origin));
    assert!(b.w.app().online.downloads.is_empty());
}

#[test]
fn without_nexus_the_app_contacts_nobody_and_says_nothing_about_it() {
    let mut b = Bench::with(NexusConfig::released());
    for page in [ActivePage::Home, ActivePage::Mods, ActivePage::Preferences, ActivePage::Updates] {
        b.page(page);
        assert!(!b.sees("Nexus"), "{page:?}");
    }
    assert_eq!((b.asked(), b.toast()), (0, String::new()));
    b.paste(&pass());
    assert!(b.sees("can't download from Nexus Mods yet"));
    b.outside(&pass());
    assert!(b.toast().contains("can't download from Nexus Mods yet"));
    b.paste("https://evil.example/mod.zip");
    assert!(b.sees("This is not a link the app can use."));
    assert_eq!(b.asked(), 0);
    assert!(b.registry.0.lock().unwrap().is_empty() && b.store.load().unwrap().is_none());
}

#[test]
fn a_link_from_the_site_downloads_and_one_from_anywhere_else_asks() {
    let mut b = Bench::signed_in(false);
    let before = b.asked();
    b.page(ActivePage::Mods);
    b.outside("nxm://fable/mods/12/files/345");
    b.page(ActivePage::Mods);
    assert!(b.sees("A link asks to download"));
    assert_eq!(b.asked(), before);
    b.outside(&pass());
    b.until(is_ready);
    assert_eq!(b.w.app().online.downloads.len(), 1, "the same file is not listed twice");
    b.click_install_and_confirm("boots");
    assert_eq!(b.marker("boots").source_url.unwrap().as_str(), "https://www.nexusmods.com/fable/mods/12");
    // The pass of somebody else is not even tried.
    let before = b.asked();
    b.outside(&pass().replace("user_id=9", "user_id=8"));
    b.until(has_failed);
    assert!(b.sees("belongs to another Nexus Mods account"));
    assert_eq!(b.asked(), before);
}

impl Bench {
    fn click_install_and_confirm(&mut self, id: &str) {
        self.page(ActivePage::Mods);
        self.click("Install…");
        self.until(|app| app.active_install_plan.is_some());
        self.w.h.state_mut().install_confirmed_plan();
        let there = |app: &ModsApp| app.report.as_ref().unwrap().mods.iter().any(|m| m.mod_id == id);
        self.until(|app| there(app) && !app.is_waiting_for_jobs());
        self.w.h.state_mut().toasts.clear();
    }
}

#[test]
fn a_link_for_another_game_goes_to_the_program_that_had_it() {
    let mut b = Bench::signed_in(true);
    let link = "nxm://skyrim/mods/1/files/2?key=a&expires=3";
    b.outside(link);
    assert!(b.toast().contains("not for Fable but for \"skyrim\""), "{}", b.toast());
    let vortex = b.dir.path().join("Vortex.exe");
    fs::write(&vortex, b"").unwrap();
    let command = RegistryText { text: format!("\"{}\" \"-d\" \"%1\"", vortex.display()), expand: false };
    b.registry.0.lock().unwrap().insert((true, COMMAND.to_owned(), String::new()), command.clone());
    b.outside(link);
    assert_eq!(*b.opened.0.lock().unwrap(), [format!("{} -d {link}", vortex.display())]);
    assert!(b.w.app().online.downloads.is_empty());

    // Taking the links from it needs a yes, and it gets them back.
    let owner = |b: &Bench| b.registry.0.lock().unwrap().get(&(true, COMMAND.to_owned(), String::new())).cloned();
    b.w.h.state_mut().toasts.clear();
    b.page(ActivePage::Preferences);
    assert!(b.sees("Vortex opens these links now."));
    let toggle = "Open Mod Manager Download links here";
    b.click(toggle);
    b.click("Keep Vortex");
    assert_eq!(owner(&b), Some(command.clone()));
    b.click(toggle);
    b.click("Open them here");
    assert!(owner(&b).unwrap().text.contains("--nxm"));
    b.outside(link);
    assert_eq!(b.opened.0.lock().unwrap().len(), 2, "still theirs");
    b.click(toggle);
    assert_eq!(owner(&b), Some(command));
}

#[test]
fn nothing_in_the_settings_is_wider_than_the_smallest_window() {
    let mut b = Bench::signed_in(false);
    b.w.h.set_size(egui::vec2(427.0, 267.0));
    b.page(ActivePage::Preferences);
    let toggle = b.w.rect("Open Mod Manager Download links here");
    assert!(toggle.right() < 427.0 - 20.0, "{toggle:?}");
}

#[test]
fn a_damaged_link_from_outside_does_nothing() {
    let mut b = Bench::signed_in(true);
    let before = b.asked();
    b.outside("nxm://fable/mods/../files/345");
    assert!(b.toast().contains("damaged link"));
    assert_eq!(b.asked(), before);
    assert!(b.w.app().online.downloads.is_empty());
}

#[test]
fn a_broken_download_goes_on_and_a_removed_one_leaves_nothing() {
    let mut b = Bench::signed_in(true);
    b.sites.state().trouble = Trouble::BreaksOff;
    b.paste("nxm://fable/mods/12/files/345");
    b.until(has_failed);
    assert!(b.sees("broke off"));
    let partial = b.w._game.path().join("FableExtMods/_downloads/.partial");
    assert_eq!(fs::read_dir(&partial).unwrap().count(), 1);
    b.sites.state().trouble = Trouble::None;
    b.click("Try again");
    b.until(is_ready);
    b.click("Remove from this list");
    assert_eq!(fs::read_dir(&partial).unwrap().count(), 0);
    b.sites.state().trouble = Trouble::BreaksOff;
    b.paste("nxm://fable/mods/12/files/345");
    b.until(has_failed);
    b.click("Cancel download");
    assert_eq!(fs::read_dir(&partial).unwrap().count(), 0);
    b.sites.state().trouble = Trouble::Limited;
    b.paste("nxm://fable/mods/12/files/345");
    b.until(|app| matches!(app.online.downloads[0].state, State::Until(_)));
    assert!(b.sees("takes no more requests for now"));
}

#[test]
fn a_release_with_several_files_lets_the_player_choose() {
    let mut b = Bench::with(NexusConfig::released());
    b.sites.state().release.push(("roads-4k.zip".to_owned(), mod_zip("roads", "1.0.0")));
    b.paste("https://github.com/me/roads");
    b.until(|app| matches!(app.online.downloads[0].state, State::Choose { .. }));
    let label = b.sites.state().release[1].1.len() as u64;
    b.click(&format!("roads-4k.zip ({})", format_bytes(label)));
    b.until(is_ready);
    assert_eq!(b.w.app().online.arrived.len(), 1);
    assert!(b.w.app().online.arrived.keys().next().unwrap().ends_with("roads-4k.zip"));
}

#[test]
fn the_key_is_in_no_report_and_signing_out_removes_it() {
    let mut b = Bench::signed_in(false);
    assert!(b.store.load().unwrap().unwrap().reveal().contains(GOOD_KEY));
    assert!(b.w.app().online.key_input.is_empty());
    let app = b.w.app();
    let mut everything = format!("{app:?}");
    for entry in walkdir(b.w._game.path()) {
        everything.push_str(&String::from_utf8_lossy(&fs::read(entry).unwrap()));
    }
    assert!(!everything.contains(GOOD_KEY));
    b.page(ActivePage::Preferences);
    assert!(b.sees("Signed in as Tester (free account)."));
    b.click("Sign out");
    assert_eq!(b.store.load(), Ok(None));
    b.paste("nxm://fable/mods/12/files/345");
    assert!(b.sees("Sign in to Nexus Mods under Settings."));
}

fn walkdir(dir: &Path) -> Vec<PathBuf> {
    let paths = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    paths.flat_map(|p| if p.is_dir() { walkdir(&p) } else { vec![p] }).collect()
}

#[test]
fn newer_versions_are_looked_for_only_on_a_click_and_not_twice() {
    for premium in [true, false] {
        let mut b = Bench::signed_in(premium);
        b.page(ActivePage::Updates);
        assert!(!b.sees("Check mods for updates"), "no mod came from a site");
        b.outside(&pass());
        b.until(is_ready);
        b.click_install_and_confirm("boots");
        b.sites.add_file(12, 400, "1.1", &mod_zip("boots", "1.1.0"));
        b.sites.state().updates.push((345, 400));
        let before = b.asked();
        b.page(ActivePage::Updates);
        assert_eq!(b.asked(), before);
        b.click("Check mods for updates");
        b.until(|app| app.known_mod_updates() == 1);
        assert!(b.sees("1.0.0 → 1.1") && b.sees("Fixes the boots."));
        let before = b.asked();
        b.click("Check mods for updates");
        b.w.h.run_steps(5);
        assert_eq!(b.asked(), before, "the answer is still fresh");
        b.page(ActivePage::Mods);
        assert!(b.sees("1 mod has a newer version."));
        b.page(ActivePage::Updates);
        if premium {
            b.click("Download 1.1");
            b.until(is_ready);
            b.click_install_and_confirm("boots");
            b.until(|app| app.known_mod_updates() == 0);
        } else {
            b.click("Open the mod's page…");
            b.click("Open in browser");
            let opened = b.opened.0.lock().unwrap().join("");
            assert_eq!(opened, "https://www.nexusmods.com/fable/mods/12?tab=files&file_id=400&nmm=1");
        }
    }
}
