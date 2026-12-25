//! The parts of the Nexus Mods API the app uses, version 1.
//!
//! Version 3 can do the same, but Nexus marks its download and file requests as experimental and
//! not for production (December 2026). Nexus's own Vortex uses version 1 for them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::nxm::NxmPass;
use super::web::{encode, read_text, FileSize, Secret, Site, Web, WebError, WebHead, WebRequest};
use crate::fableext_setup::CancelFlag;

const APP_NAME: &str = "Fable Mod Manager";

/// Why Nexus Mods did not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NexusError {
    Web(WebError),
    /// The key or sign-in is not accepted (any more).
    SignIn,
    /// A free account needs the button on the site for every download.
    NeedsButton,
    /// The pass of the link is over.
    LinkOver,
    /// The pass does not fit the account or the file.
    LinkInvalid,
    /// Removed, hidden, or waiting for a moderator.
    NotAvailable,
    /// No more requests until this time.
    Limited(SystemTime),
    Server(u16),
    /// The answer makes no sense.
    BadAnswer,
}

impl From<WebError> for NexusError {
    fn from(err: WebError) -> Self {
        Self::Web(err)
    }
}

/// How requests are signed.
#[derive(Debug, Clone)]
pub(crate) enum Credential {
    Key(Secret),
    Token(Secret),
}

/// Until when each site wants to be left alone.
#[derive(Debug, Clone, Default)]
pub(crate) struct Limits(Arc<Mutex<BTreeMap<&'static str, SystemTime>>>);

impl Limits {
    pub(crate) fn check(&self, site: Site) -> Option<SystemTime> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.get(site.name()).copied().filter(|until| *until > SystemTime::now())
    }

    pub(crate) fn hold(&self, site: Site, until: SystemTime) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(site.name(), until);
    }
}

/// `Retry-After` in seconds, at most a day.
pub(crate) fn retry_after(head: &WebHead, now: SystemTime) -> Option<SystemTime> {
    let secs = head.number("retry-after")?.clamp(1, 24 * 3600);
    Some(now + Duration::from_secs(secs))
}

/// Nexus counts again from every full hour.
fn next_hour(now: SystemTime) -> SystemTime {
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs();
    UNIX_EPOCH + Duration::from_secs((secs / 3600 + 1) * 3600)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Account {
    pub(crate) user_id: u64,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) is_premium: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ModPage {
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) available: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NexusFile {
    pub(crate) file_id: u64,
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) version: Option<String>,
    #[serde(default)]
    pub(crate) file_name: Option<String>,
    #[serde(default)]
    pub(crate) category_id: Option<u64>,
    #[serde(default)]
    pub(crate) uploaded_timestamp: u64,
    #[serde(default)]
    size_in_bytes: Option<u64>,
    #[serde(default)]
    size_kb: Option<u64>,
}

impl NexusFile {
    pub(crate) const MAIN: u64 = 1;
    const OLD: u64 = 4;
    const DELETED: u64 = 6;
    const ARCHIVED: u64 = 7;

    pub(crate) fn size(&self) -> FileSize {
        match (self.size_in_bytes, self.size_kb) {
            (Some(n @ 1..), _) => FileSize::Exactly(n),
            (_, Some(kb @ 1..)) => FileSize::AboutKb(kb),
            _ => FileSize::Unknown,
        }
    }

    /// Whether the author has put it away.
    pub(crate) fn is_retired(&self) -> bool {
        matches!(self.category_id, Some(Self::OLD | Self::DELETED | Self::ARCHIVED))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct FileUpdate {
    pub(crate) old_file_id: u64,
    pub(crate) new_file_id: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ModFiles {
    #[serde(default)]
    pub(crate) files: Vec<NexusFile>,
    #[serde(default)]
    pub(crate) file_updates: Vec<FileUpdate>,
}

/// What Nexus says about the fingerprint of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Known {
    /// It is the file that was asked for.
    Same,
    /// It is another file.
    Other,
    /// Nexus has no fingerprint of it, for instance because it is new.
    No,
}

/// Asks Nexus Mods in the name of one account.
pub(crate) struct Nexus<'a> {
    pub(crate) web: &'a dyn Web,
    pub(crate) limits: &'a Limits,
    pub(crate) credential: Credential,
    pub(crate) cancel: &'a CancelFlag,
}

impl Nexus<'_> {
    fn ask(&self, path: &str) -> Result<(u16, String), NexusError> {
        if let Some(until) = self.limits.check(Site::NexusApi) {
            return Err(NexusError::Limited(until));
        }
        let request = WebRequest::get(Site::NexusApi, &format!("https://api.nexusmods.com/v1/{path}"))?
            .header("Accept", &Secret::new("application/json"))?
            .header("Application-Name", &Secret::new(APP_NAME))?
            .header("Application-Version", &Secret::new(env!("CARGO_PKG_VERSION")))?;
        let request = match &self.credential {
            Credential::Key(key) => request.header("apikey", key)?,
            Credential::Token(token) => {
                request.header("Authorization", &Secret::new(format!("Bearer {}", token.reveal())))?
            }
        };
        let (head, body) = read_text(self.web, &request, self.cancel)?;
        let now = SystemTime::now();
        let used_up = |name: &str| head.number(name) == Some(0);
        let all_used = used_up("x-rl-hourly-remaining") && used_up("x-rl-daily-remaining");
        if head.status == 429 || all_used {
            let until = retry_after(&head, now).unwrap_or_else(|| {
                // Too many at once is over sooner than a used-up hour.
                if all_used || used_up("x-rl-hourly-remaining") {
                    next_hour(now)
                } else {
                    now + Duration::from_secs(60)
                }
            });
            self.limits.hold(Site::NexusApi, until);
            if head.status == 429 {
                return Err(NexusError::Limited(until));
            }
        }
        match head.status {
            401 => Err(NexusError::SignIn),
            status => Ok((status, body)),
        }
    }

    fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T, NexusError> {
        match self.ask(path)? {
            (200, body) => serde_json::from_str(&body).map_err(|_| NexusError::BadAnswer),
            (403 | 404 | 410 | 451, _) => Err(NexusError::NotAvailable),
            (status, _) => Err(NexusError::Server(status)),
        }
    }

    pub(crate) fn account(&self) -> Result<Account, NexusError> {
        let mut account: Account = self.read("users/validate.json")?;
        account.name = shown(&account.name, 60);
        Ok(account)
    }

    pub(crate) fn mod_page(&self, game: &str, mod_id: u64) -> Result<ModPage, NexusError> {
        self.read(&format!("games/{game}/mods/{mod_id}.json"))
    }

    pub(crate) fn file(&self, game: &str, mod_id: u64, file_id: u64) -> Result<NexusFile, NexusError> {
        let file: NexusFile = self.read(&format!("games/{game}/mods/{mod_id}/files/{file_id}.json"))?;
        if file.file_id == file_id { Ok(file) } else { Err(NexusError::BadAnswer) }
    }

    pub(crate) fn files(&self, game: &str, mod_id: u64) -> Result<ModFiles, NexusError> {
        self.read(&format!("games/{game}/mods/{mod_id}/files.json"))
    }

    /// What changed in each version.
    pub(crate) fn changelogs(
        &self,
        game: &str,
        mod_id: u64,
    ) -> Result<BTreeMap<String, Vec<String>>, NexusError> {
        // Without any, Nexus sends an empty list instead of an empty object.
        let all: serde_json::Value = self.read(&format!("games/{game}/mods/{mod_id}/changelogs.json"))?;
        Ok(serde_json::from_value(all).unwrap_or_default())
    }

    /// Where the file can be fetched, best server first.
    pub(crate) fn download_links(
        &self,
        game: &str,
        mod_id: u64,
        file_id: u64,
        pass: Option<&NxmPass>,
    ) -> Result<Vec<Secret>, NexusError> {
        #[derive(Deserialize)]
        struct Link {
            #[serde(rename = "URI")]
            uri: String,
        }
        let mut path = format!("games/{game}/mods/{mod_id}/files/{file_id}/download_link.json");
        if let Some(pass) = pass {
            path.push_str(&format!("?key={}&expires={}", encode(pass.key.reveal()), pass.expires));
        }
        let links: Vec<Link> = match self.ask(&path)? {
            (200, body) => serde_json::from_str(&body).map_err(|_| NexusError::BadAnswer)?,
            (400, _) => return Err(NexusError::LinkInvalid),
            (403, _) if pass.is_none() => return Err(NexusError::NeedsButton),
            (410, _) => return Err(NexusError::LinkOver),
            (403 | 404 | 451, _) => return Err(NexusError::NotAvailable),
            (status, _) => return Err(NexusError::Server(status)),
        };
        if links.is_empty() {
            return Err(NexusError::NotAvailable);
        }
        Ok(links.into_iter().map(|l| Secret::new(l.uri)).collect())
    }

    /// Looks up the MD5 of a download. That is the only fingerprint Nexus publishes.
    pub(crate) fn look_up(&self, game: &str, md5: &str, file_id: u64) -> Result<Known, NexusError> {
        #[derive(Deserialize)]
        struct Found {
            file_details: Details,
        }
        #[derive(Deserialize)]
        struct Details {
            file_id: u64,
        }
        let found: Vec<Found> = match self.read(&format!("games/{game}/mods/md5_search/{md5}.json")) {
            Err(NexusError::NotAvailable) => return Ok(Known::No),
            other => other?,
        };
        Ok(if found.iter().any(|f| f.file_details.file_id == file_id) {
            Known::Same
        } else if found.is_empty() {
            Known::No
        } else {
            Known::Other
        })
    }
}

/// Text from a site, made safe to show in one line.
pub(crate) fn shown(text: &str, most: usize) -> String {
    // Marks that turn the direction of text around can make a name look like another one.
    let turns = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let clean: String = text
        .chars()
        .filter(|c| !turns(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(most)
        .collect();
    clean.trim().to_owned()
}
