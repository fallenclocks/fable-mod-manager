//! One download, from the link to a checked file in the downloads folder.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use fablex_install::{ModOrigin, SourceUrl};
use md5::{Digest, Md5};

use super::account::NexusSignIn;
use super::github::{self, GithubError, GithubFile, GithubLink};
use super::nexus::{shown, Known, Limits, Nexus, NexusError};
use super::nxm::NxmFile;
use super::web::{read_file, FileError, FileSize, Secret, Site, Web, WebError};
use crate::fableext_setup::CancelFlag;
use crate::updater::Sha256;

/// What to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    Nexus(NxmFile),
    Github(GithubLink),
}

impl Source {
    /// Whether both lead to the same file, whatever pass they carry.
    pub(crate) fn same_file(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Nexus(a), Self::Nexus(b)) => {
                (&a.game, a.mod_id, a.file_id) == (&b.game, b.mod_id, b.file_id)
            }
            (Self::Github(a), Self::Github(b)) => a == b,
            _ => false,
        }
    }

    pub(crate) fn page(&self) -> Option<SourceUrl> {
        match self {
            Self::Nexus(f) => {
                let (game, mod_id, file) = (&f.game, f.mod_id, f.file_id);
                let url = format!(
                    "https://www.nexusmods.com/{game}/mods/{mod_id}?tab=files&file_id={file}&nmm=1"
                );
                SourceUrl::parse(&url).ok()
            }
            Self::Github(l) => {
                SourceUrl::parse(&format!("https://github.com/{}/{}/releases", l.owner, l.repo)).ok()
            }
        }
    }

    /// What it is called until the site has told its name.
    pub(crate) fn placeholder(&self) -> String {
        match self {
            Self::Nexus(f) => format!("File {} of mod {} on Nexus Mods", f.file_id, f.mod_id),
            Self::Github(l) => format!("{} from GitHub", shown(&l.repo, 80)),
        }
    }
}

/// What a download is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Step {
    #[default]
    Asking,
    Loading,
    Checking,
}

/// What is known about the file.
#[derive(Debug, Clone)]
struct Ticket {
    urls: Vec<Secret>,
    site: Site,
    file_name: String,
    size: FileSize,
    sha256: Option<String>,
    origin: ModOrigin,
}

/// Seen by the window while a download runs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Progress {
    pub(crate) step: Step,
    pub(crate) title: Option<String>,
    pub(crate) done: u64,
    pub(crate) total: Option<u64>,
    ticket: Option<Ticket>,
}

/// A file that arrived whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Arrived {
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
    pub(crate) origin: ModOrigin,
    /// The site has a fingerprint of the file, and it is the same.
    pub(crate) confirmed: bool,
}

/// Whether trying again can help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Again {
    Yes,
    /// Not before this time. The queue goes on by itself then.
    After(SystemTime),
    /// The page has to be opened and its button used.
    FromPage,
    No,
}

/// Why a download ended without a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stopped {
    /// The player stopped it. What has arrived is kept.
    ByPlayer,
    SignIn,
    /// The release has several files.
    Choose { tag: String, files: Vec<GithubFile> },
    Failed { why: String, again: Again },
}

fn failed(why: impl Into<String>, again: Again) -> Stopped {
    Stopped::Failed { why: why.into(), again }
}

/// A problem with the connection, in words.
pub(crate) fn web_problem(err: &WebError, site: Site) -> String {
    match err {
        WebError::Offline => {
            format!("The connection to {} broke off. Check your internet and try again.", site.name())
        }
        WebError::Blocked => {
            format!("{} answered with an address this app does not trust, so it stopped.", site.name())
        }
        WebError::TooBig => format!("{} sent more than expected, so the app stopped.", site.name()),
        WebError::Cancelled => "Stopped.".to_owned(),
        WebError::Other(why) => why.clone(),
    }
}

fn web_stop(err: &WebError, site: Site) -> Stopped {
    match err {
        WebError::Cancelled => Stopped::ByPlayer,
        WebError::Blocked | WebError::TooBig => failed(web_problem(err, site), Again::No),
        _ => failed(web_problem(err, site), Again::Yes),
    }
}

impl NexusError {
    /// What the player reads.
    pub(crate) fn words(&self) -> String {
        match self {
            Self::Web(err) => web_problem(err, Site::NexusApi),
            Self::SignIn => "Nexus Mods does not accept the sign-in. Sign in again under Settings.".to_owned(),
            Self::NeedsButton => {
                "Free accounts download through the site: use Mod Manager Download there.".to_owned()
            }
            Self::LinkOver => "This download link is too old. Get a new one from the mod's page.".to_owned(),
            Self::LinkInvalid => {
                "Nexus Mods does not accept this link. Get a new one from the mod's page, signed in to the same account."
                    .to_owned()
            }
            Self::NotAvailable => {
                "This file is not available. It may be hidden, removed or waiting for a moderator.".to_owned()
            }
            Self::Limited(_) => "Nexus Mods accepts no more requests for now.".to_owned(),
            Self::Server(status) => format!("Nexus Mods has a problem (error {status}). Try again later."),
            Self::BadAnswer => "Nexus Mods sent an answer this app does not understand.".to_owned(),
        }
    }
}

impl From<NexusError> for Stopped {
    fn from(err: NexusError) -> Self {
        let again = match &err {
            NexusError::Web(web) => return web_stop(web, Site::NexusApi),
            NexusError::SignIn => return Self::SignIn,
            NexusError::NeedsButton | NexusError::LinkOver | NexusError::LinkInvalid => Again::FromPage,
            NexusError::Limited(until) => Again::After(*until),
            NexusError::Server(_) => Again::Yes,
            NexusError::NotAvailable | NexusError::BadAnswer => Again::No,
        };
        failed(err.words(), again)
    }
}

impl GithubError {
    /// What the player reads.
    pub(crate) fn words(&self) -> String {
        match self {
            Self::Web(err) => web_problem(err, Site::GitHubApi),
            Self::NoRelease => "GitHub has no such release. If the mod has only pre-releases, use the link of one of them.".to_owned(),
            Self::Limited(_) => "GitHub accepts no more requests for now.".to_owned(),
            Self::Server(status) => format!("GitHub has a problem (error {status}). Try again later."),
            Self::BadAnswer => "GitHub sent an answer this app does not understand.".to_owned(),
        }
    }
}

impl From<GithubError> for Stopped {
    fn from(err: GithubError) -> Self {
        let again = match &err {
            GithubError::Web(web) => return web_stop(web, Site::GitHubApi),
            GithubError::Limited(until) => Again::After(*until),
            GithubError::Server(_) => Again::Yes,
            GithubError::NoRelease | GithubError::BadAnswer => Again::No,
        };
        failed(err.words(), again)
    }
}

/// Everything a download needs. It runs on a thread of its own.
pub(crate) struct Task {
    pub(crate) web: Arc<dyn Web>,
    pub(crate) limits: Limits,
    pub(crate) sign_in: Option<NexusSignIn>,
    pub(crate) source: Source,
    /// Where finished files go.
    pub(crate) folder: PathBuf,
    /// Where this one is written until it is complete and checked.
    pub(crate) part: PathBuf,
    pub(crate) progress: Arc<Mutex<Progress>>,
    pub(crate) cancel: CancelFlag,
}

impl Task {
    fn tell(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.progress.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn nexus(&self) -> Result<Nexus<'_>, Stopped> {
        let sign_in = self.sign_in.as_ref().ok_or(Stopped::SignIn)?;
        let credential = sign_in.credential(&*self.web, &self.cancel)?;
        Ok(Nexus { web: &*self.web, limits: &self.limits, credential, cancel: &self.cancel })
    }

    fn ask(&self) -> Result<Ticket, Stopped> {
        match &self.source {
            Source::Nexus(file) => self.ask_nexus(file),
            Source::Github(link) => self.ask_github(link),
        }
    }

    fn ask_nexus(&self, want: &NxmFile) -> Result<Ticket, Stopped> {
        if want.pass.as_ref().is_some_and(|p| p.is_over(SystemTime::now())) {
            return Err(NexusError::LinkOver.into());
        }
        let nexus = self.nexus()?;
        let page = nexus.mod_page(&want.game, want.mod_id)?;
        if page.available == Some(false) {
            return Err(NexusError::NotAvailable.into());
        }
        let file = nexus.file(&want.game, want.mod_id, want.file_id)?;
        let name = page.name.or_else(|| file.name.clone()).map(|n| shown(&n, 100));
        let version = shown(file.version.as_deref().unwrap_or_default(), 40);
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            let title = if version.is_empty() { name } else { format!("{name} {version}") };
            self.tell(|p| p.title = Some(title));
        }
        let urls = nexus.download_links(&want.game, want.mod_id, want.file_id, want.pass.as_ref())?;
        Ok(Ticket {
            urls,
            site: Site::NexusFiles,
            file_name: file.file_name.clone().unwrap_or_default(),
            size: file.size(),
            sha256: None,
            origin: ModOrigin::Nexus {
                game: want.game.clone(),
                mod_id: want.mod_id,
                file_id: want.file_id,
                version,
            },
        })
    }

    fn ask_github(&self, link: &GithubLink) -> Result<Ticket, Stopped> {
        let release = github::find_release(
            &*self.web,
            &self.limits,
            &link.owner,
            &link.repo,
            link.tag.as_deref(),
            &self.cancel,
        )?;
        self.tell(|p| p.title = Some(github::title(&link.repo, &release.tag)));
        let mut files = release.files;
        if let Some(name) = &link.asset {
            files.retain(|f| &f.name == name);
        }
        let file = match files.len() {
            0 => return Err(failed("This release has no .zip, .7z or .rar file.", Again::No)),
            1 => files.remove(0),
            _ => return Err(Stopped::Choose { tag: release.tag, files }),
        };
        Ok(Ticket {
            urls: vec![Secret::new(&file.url)],
            site: Site::GitHubFiles,
            size: FileSize::Exactly(file.size),
            sha256: file.sha256,
            origin: ModOrigin::Github {
                owner: link.owner.clone(),
                repo: link.repo.clone(),
                tag: release.tag,
                asset: file.name.clone(),
            },
            file_name: file.name,
        })
    }

    /// Fetches the file into the part file.
    fn load(&self, ticket: &Ticket) -> Result<(), FileError> {
        self.tell(|p| {
            p.step = Step::Loading;
            p.total = ticket.size.total();
        });
        let mut last = FileError::Web(WebError::Offline);
        for url in ticket.urls.iter().take(3) {
            let done = |n| self.tell(|p| p.done = n);
            let (web, size) = (&*self.web, ticket.size);
            match read_file(web, ticket.site, url.reveal(), &self.part, size, &self.cancel, &done) {
                Ok(()) => return Ok(()),
                // Another server may do better.
                Err(err @ (FileError::Refused(_) | FileError::Web(WebError::Offline))) => last = err,
                Err(err) => return Err(err),
            }
        }
        Err(last)
    }

    /// Downloads, checks and puts the file in place.
    pub(crate) fn run(&self) -> Result<Arrived, Stopped> {
        let known = self.progress.lock().unwrap_or_else(PoisonError::into_inner).ticket.clone();
        let resumed = known.is_some();
        let mut ticket = known.map_or_else(|| self.ask(), Ok)?;
        self.tell(|p| p.ticket = Some(ticket.clone()));
        let mut loaded = self.load(&ticket);
        if resumed && matches!(loaded, Err(FileError::Refused(_))) {
            // The address was good for a few hours only.
            ticket = self.ask()?;
            self.tell(|p| p.ticket = Some(ticket.clone()));
            loaded = self.load(&ticket);
        }
        match loaded {
            Ok(()) => {}
            Err(FileError::Web(err)) => {
                if matches!(err, WebError::Blocked | WebError::TooBig) {
                    // The site may give another address the next time.
                    self.tell(|p| p.ticket = None);
                }
                return Err(web_stop(&err, ticket.site));
            }
            Err(FileError::Refused(status)) => {
                self.tell(|p| p.ticket = None);
                let site = ticket.site.name();
                return Err(failed(
                    format!("{site} did not send the file (error {status}). Try again later."),
                    Again::Yes,
                ));
            }
            Err(FileError::WrongSize) => return Err(self.throw_away("does not have the announced size")),
        }
        self.tell(|p| p.step = Step::Checking);
        let (sha256, md5) = self.fingerprints()?;
        let confirmed = match (&ticket.sha256, &self.source) {
            (Some(expected), _) => {
                if *expected != sha256 {
                    return Err(self.throw_away("is not the one that was published"));
                }
                true
            }
            (None, Source::Nexus(want)) => match self.nexus()?.look_up(&want.game, &md5, want.file_id)? {
                Known::Same => true,
                Known::Other => return Err(self.throw_away("is not the one that was published")),
                Known::No => false,
            },
            (None, Source::Github(_)) => false,
        };
        let path = self.put_in_place(&ticket.file_name)?;
        Ok(Arrived { path, sha256, origin: ticket.origin, confirmed })
    }

    fn throw_away(&self, what: &str) -> Stopped {
        let _ = fs::remove_file(&self.part);
        self.tell(|p| {
            p.ticket = None;
            p.done = 0;
        });
        failed(format!("The file that arrived {what}. It was deleted."), Again::Yes)
    }

    fn fingerprints(&self) -> Result<(String, String), Stopped> {
        let cannot = |e: std::io::Error| failed(format!("The download could not be read: {e}"), Again::Yes);
        let mut file = fs::File::open(&self.part).map_err(cannot)?;
        let (mut sha, mut md5) = (Sha256::new(), Md5::new());
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if self.cancel.is_cancelled() {
                return Err(Stopped::ByPlayer);
            }
            let n = file.read(&mut buf).map_err(cannot)?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
            md5.update(&buf[..n]);
        }
        let md5 = md5.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Ok((sha.finalize_hex(), md5))
    }

    /// Moves the finished file to the downloads folder, without replacing anything there.
    fn put_in_place(&self, name: &str) -> Result<PathBuf, Stopped> {
        let name = safe_name(name);
        let cannot = |e: &std::io::Error| failed(format!("The download could not be saved: {e}"), Again::Yes);
        for n in 1..1000 {
            let path = self.folder.join(numbered(&name, n));
            // Takes the name first, so two downloads can never end up in one file.
            match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => drop(file),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(cannot(&err)),
            }
            return match fs::rename(&self.part, &path) {
                Ok(()) => Ok(path),
                Err(err) => {
                    let _ = fs::remove_file(&path);
                    Err(cannot(&err))
                }
            };
        }
        Err(failed("The downloads folder has too many files of this name.", Again::No))
    }
}

fn numbered(name: &str, n: u32) -> String {
    match (n, Path::new(name).file_stem(), Path::new(name).extension()) {
        (2.., Some(stem), Some(ext)) => {
            format!("{} ({n}).{}", stem.to_string_lossy(), ext.to_string_lossy())
        }
        _ => name.to_owned(),
    }
}

/// A file name that stays in its folder and that Windows accepts. Only archives keep their ending.
fn safe_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = shown(last, 300)
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    let (stem, ext) = clean.rsplit_once('.').unwrap_or((&clean, ""));
    let ext = ["zip", "7z", "rar"].into_iter().find(|e| ext.eq_ignore_ascii_case(e));
    let stem: String = stem.trim_matches(['.', ' ']).chars().take(120).collect();
    let device = stem.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (device.starts_with("COM") || device.starts_with("LPT")) && device.chars().count() == 4;
    let stem = if stem.is_empty() || reserved { format!("mod {stem}") } else { stem };
    // The installer looks at the content. An ending it does not know gets the commonest one.
    format!("{}.{}", stem.trim_end(), ext.unwrap_or("zip"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_from_a_site_stays_in_its_folder() {
        for (raw, want) in [
            ("Better Boots-12-1-0.zip", "Better Boots-12-1-0.zip"),
            ("../../Windows/evil.ZIP", "evil.zip"),
            (r"C:\x\evil.rar", "evil.rar"),
            ("a:b.7z", "a_b.7z"),
            ("setup.exe", "setup.zip"),
            ("mod\u{202e}piz.exe", "modpiz.zip"),
            ("nul.zip", "mod nul.zip"),
            ("com1.x.zip", "mod com1.x.zip"),
            ("...", "mod.zip"),
            ("", "mod.zip"),
        ] {
            assert_eq!(safe_name(raw), want, "{raw:?}");
        }
        assert!(safe_name(&"a".repeat(5000)).len() < 130);
        assert_eq!((numbered("a.zip", 1).as_str(), numbered("a.zip", 3).as_str()), ("a.zip", "a (3).zip"));
    }
}
