//! What the app may ask of the internet, and of whom.
//!
//! This crate contains no HTTP code. It describes a request, and [`Web`], implemented by the
//! desktop shell, carries it out. A [`WebRequest`] can only be made for a [`Site`] that owns the
//! address, so no answer from anybody can lead the app to another host.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use crate::fableext_setup::CancelFlag;

const MAX_ADDRESS_BYTES: usize = 8 * 1024;
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// The largest mod file the app downloads.
pub(crate) const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Text that must never be shown, logged or saved in a file.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wraps a secret.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The secret itself, for the one place that sends or stores it.
    #[must_use]
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<secret>")
    }
}

/// A service the app talks to, with the hosts that belong to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    /// The Nexus Mods API.
    NexusApi,
    /// Sign-in at Nexus Mods.
    NexusAccounts,
    /// The servers Nexus Mods sends its files from.
    NexusFiles,
    /// The GitHub API.
    GitHubApi,
    /// Files of GitHub releases.
    GitHubFiles,
}

impl Site {
    fn owns(self, host: &str) -> bool {
        let under = |domain: &str| {
            host.strip_suffix(domain).is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
        };
        match self {
            Self::NexusApi => host == "api.nexusmods.com",
            Self::NexusAccounts => host == "users.nexusmods.com",
            Self::NexusFiles => under("nexusmods.com") || under("nexus-cdn.com"),
            Self::GitHubApi => host == "api.github.com",
            Self::GitHubFiles => host == "github.com" || under("githubusercontent.com"),
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::NexusApi | Self::NexusAccounts | Self::NexusFiles => "Nexus Mods",
            Self::GitHubApi | Self::GitHubFiles => "GitHub",
        }
    }
}

/// Why a request had no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebError {
    /// No connection, or it broke off.
    Offline,
    /// The address is not one the app may use.
    Blocked,
    /// The player stopped it.
    Cancelled,
    /// More data than the app accepts.
    TooBig,
    /// Something else, in words for the player.
    Other(String),
}

/// One request to one address. Redirects are never followed by [`Web`].
#[derive(Debug, Clone)]
pub struct WebRequest {
    url: Secret,
    headers: Vec<(&'static str, Secret)>,
    form: Option<Secret>,
    from_byte: u64,
    file: bool,
}

impl WebRequest {
    /// A request for `url`, which must be an `https` address of `site`.
    pub fn get(site: Site, url: &str) -> Result<Self, WebError> {
        let url = checked_address(site, url).ok_or(WebError::Blocked)?;
        Ok(Self { url: Secret(url), headers: Vec::new(), form: None, from_byte: 0, file: false })
    }

    /// Adds a header. Text that could end the header is refused.
    pub fn header(mut self, name: &'static str, value: &Secret) -> Result<Self, WebError> {
        if value.0.is_empty() || !value.0.bytes().all(|b| (0x20..0x7f).contains(&b)) {
            return Err(WebError::Blocked);
        }
        self.headers.push((name, value.clone()));
        Ok(self)
    }

    /// Sends `fields` as a form.
    #[must_use]
    pub fn form(mut self, fields: &[(&str, &str)]) -> Self {
        let pairs: Vec<String> =
            fields.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect();
        self.form = Some(Secret(pairs.join("&")));
        self
    }

    /// The address. It can hold a one-time key, so it is not for logs or command lines.
    #[must_use]
    pub fn url(&self) -> &Secret {
        &self.url
    }

    /// The headers to send.
    #[must_use]
    pub fn headers(&self) -> &[(&'static str, Secret)] {
        &self.headers
    }

    /// The form to post, if this is not a plain read.
    #[must_use]
    pub fn posted_form(&self) -> Option<&Secret> {
        self.form.as_ref()
    }

    /// The first byte to send, for going on with a file.
    #[must_use]
    pub const fn from_byte(&self) -> u64 {
        self.from_byte
    }

    /// Whether the answer is a file, which may take long as long as something arrives.
    #[must_use]
    pub const fn is_file(&self) -> bool {
        self.file
    }
}

/// Status and headers of an answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebHead {
    /// HTTP status.
    pub status: u16,
    /// Header names in lower case, with their values.
    pub headers: Vec<(String, String)>,
}

impl WebHead {
    /// The value of a header, by its lower-case name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub(crate) fn number(&self, name: &str) -> Option<u64> {
        self.get(name)?.trim().parse().ok()
    }
}

/// Takes an answer as it arrives. An error ends the request.
pub trait Receiver {
    /// Called once, before any data.
    fn head(&mut self, head: &WebHead) -> Result<(), WebError>;
    /// The next piece of the body.
    fn data(&mut self, bytes: &[u8]) -> Result<(), WebError>;
}

/// Carries out requests. Implementations send exactly what is asked, over HTTPS only, never follow
/// a redirect, and stop soon after `cancel` is set.
pub trait Web: std::fmt::Debug + Send + Sync {
    /// Sends `request` and hands the answer to `to`.
    fn send(
        &self,
        request: &WebRequest,
        cancel: &CancelFlag,
        to: &mut dyn Receiver,
    ) -> Result<(), WebError>;
}

/// Percent-encodes `text` for use in a query or a form.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The address as it is sent, or `None` when `site` does not own it.
fn checked_address(site: Site, url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let (host, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-';
    // Without user names, ports and capitals there is only one way to read the host.
    if !host.bytes().all(plain) || !site.owns(host) || url.contains(['\\', '#']) {
        return None;
    }
    // Nexus sends file names with spaces in them.
    let mut out = format!("https://{host}");
    for b in tail.bytes() {
        match b {
            0..=0x1f | 0x7f => return None,
            b' ' | b'"' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}' | b'[' | b']' | 0x80.. => {
                out.push_str(&format!("%{b:02X}"));
            }
            _ => out.push(char::from(b)),
        }
    }
    (out.len() <= MAX_ADDRESS_BYTES).then_some(out)
}

/// Reads a whole answer as text.
pub(crate) fn read_text(
    web: &dyn Web,
    request: &WebRequest,
    cancel: &CancelFlag,
) -> Result<(WebHead, String), WebError> {
    #[derive(Default)]
    struct Text(WebHead, Vec<u8>);
    impl Receiver for Text {
        fn head(&mut self, head: &WebHead) -> Result<(), WebError> {
            self.0 = head.clone();
            Ok(())
        }
        fn data(&mut self, bytes: &[u8]) -> Result<(), WebError> {
            if self.1.len() + bytes.len() > MAX_TEXT_BYTES {
                return Err(WebError::TooBig);
            }
            self.1.extend_from_slice(bytes);
            Ok(())
        }
    }
    let mut text = Text::default();
    web.send(request, cancel, &mut text)?;
    Ok((text.0, String::from_utf8_lossy(&text.1).into_owned()))
}

/// Why a file did not arrive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileError {
    Web(WebError),
    /// The server refused, with this status.
    Refused(u16),
    /// What arrives is not the file that was announced.
    WrongSize,
}

impl From<WebError> for FileError {
    fn from(err: WebError) -> Self {
        Self::Web(err)
    }
}

/// How large a file has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileSize {
    Exactly(u64),
    /// Only known in units of 1,000 or 1,024 bytes.
    AboutKb(u64),
    Unknown,
}

impl FileSize {
    /// The largest size that still fits.
    fn most(self) -> u64 {
        match self {
            Self::Exactly(n) => n.min(MAX_FILE_BYTES),
            Self::AboutKb(kb) => kb.saturating_add(1).saturating_mul(1024).min(MAX_FILE_BYTES),
            Self::Unknown => MAX_FILE_BYTES,
        }
    }

    pub(crate) fn fits(self, bytes: u64) -> bool {
        match self {
            Self::Exactly(n) => bytes == n,
            Self::AboutKb(kb) => bytes <= self.most() && bytes >= kb.saturating_sub(1).saturating_mul(1000),
            Self::Unknown => bytes > 0,
        }
    }

    /// For showing progress.
    pub(crate) fn total(self) -> Option<u64> {
        match self {
            Self::Exactly(n) => Some(n),
            Self::AboutKb(kb) => Some(kb.saturating_mul(1024)),
            Self::Unknown => None,
        }
    }
}

struct ToFile<'a> {
    file: fs::File,
    at: u64,
    size: FileSize,
    head: WebHead,
    keep: bool,
    progress: &'a dyn Fn(u64),
}

fn disk(err: &std::io::Error) -> WebError {
    WebError::Other(format!("The download could not be saved: {err}"))
}

/// The error for a wrong size, told apart by the caller through [`FileError::WrongSize`].
const WRONG_SIZE: &str = "wrong size";

impl Receiver for ToFile<'_> {
    fn head(&mut self, head: &WebHead) -> Result<(), WebError> {
        self.head = head.clone();
        self.keep = match head.status {
            200 => {
                // The server sends it all, whatever was asked for.
                self.at = 0;
                true
            }
            206 => {
                let start = format!("bytes {}-", self.at);
                if !head.get("content-range").is_some_and(|r| r.starts_with(&start)) {
                    return Err(WebError::Other(WRONG_SIZE.to_owned()));
                }
                true
            }
            _ => false,
        };
        if self.keep {
            self.file.set_len(self.at).map_err(|e| disk(&e))?;
            self.file.seek(SeekFrom::Start(self.at)).map_err(|e| disk(&e))?;
            if let Some(coming) = head.number("content-length") {
                if !self.size.fits(self.at.saturating_add(coming)) {
                    return Err(WebError::Other(WRONG_SIZE.to_owned()));
                }
            }
        }
        Ok(())
    }

    fn data(&mut self, bytes: &[u8]) -> Result<(), WebError> {
        if !self.keep {
            return Ok(());
        }
        self.at += bytes.len() as u64;
        if self.at > self.size.most() {
            return Err(WebError::Other(WRONG_SIZE.to_owned()));
        }
        self.file.write_all(bytes).map_err(|e| disk(&e))?;
        (self.progress)(self.at);
        Ok(())
    }
}

/// Downloads `url` into `part`, going on after what is already in it. What has arrived stays there
/// when it stops, unless it cannot be part of the file.
pub(crate) fn read_file(
    web: &dyn Web,
    site: Site,
    url: &str,
    part: &Path,
    size: FileSize,
    cancel: &CancelFlag,
    progress: &dyn Fn(u64),
) -> Result<(), FileError> {
    let mut url = url.to_owned();
    let mut started_again = false;
    let mut hops = 0;
    loop {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(part)
            .map_err(|e| disk(&e))?;
        let have = file.metadata().map_err(|e| disk(&e))?.len();
        if size.total() == Some(have) && matches!(size, FileSize::Exactly(_)) {
            return Ok(());
        }
        let mut request = WebRequest::get(site, &url)?;
        request.file = true;
        request.from_byte = have;
        let mut to = ToFile { file, at: have, size, head: WebHead::default(), keep: false, progress };
        let sent = web.send(&request, cancel, &mut to);
        let ToFile { file, at, head, .. } = to;
        let discard = || file.set_len(0).map_err(|e| FileError::Web(disk(&e)));
        match sent {
            Err(WebError::Other(why)) if why == WRONG_SIZE => {
                discard()?;
                return Err(FileError::WrongSize);
            }
            Err(err) => return Err(err.into()),
            Ok(()) => {}
        }
        match head.status {
            200 | 206 if size.fits(at) => return Ok(()),
            // Broke off early: it can go on from here.
            200 | 206 if at < size.total().unwrap_or(0) => return Err(WebError::Offline.into()),
            200 | 206 => {
                discard()?;
                return Err(FileError::WrongSize);
            }
            301 | 302 | 303 | 307 | 308 if hops < MAX_REDIRECTS => {
                hops += 1;
                url = head.get("location").unwrap_or_default().to_owned();
            }
            // What is there does not belong to the file as it is now.
            416 if have > 0 && !started_again => {
                started_again = true;
                discard()?;
            }
            status => return Err(FileError::Refused(status)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[test]
    fn only_addresses_of_the_site_are_accepted() {
        use Site::{GitHubApi, GitHubFiles, NexusApi, NexusFiles};
        for (site, good) in [
            (NexusApi, "https://api.nexusmods.com/v1/x.json"),
            (NexusFiles, "https://cf-files.nexusmods.com/cdn/1/a.zip?md5=x&expires=1"),
            (NexusFiles, "https://amsterdam.nexus-cdn.com/a"),
            (GitHubApi, "https://api.github.com/repos/a/b"),
            (GitHubFiles, "https://github.com/a/b/releases/download/v1/x.zip"),
            (GitHubFiles, "https://release-assets.githubusercontent.com/x?sig=1"),
        ] {
            assert!(WebRequest::get(site, good).is_ok(), "{good}");
        }
        for bad in [
            "http://cf-files.nexusmods.com/a",
            "HTTPS://cf-files.nexusmods.com/a",
            "https://evil.example/a",
            "https://nexusmods.com.evil.example/a",
            "https://evilnexusmods.com/a",
            "https://.nexusmods.com/a",
            "https://cf-files.nexusmods.com@evil.example/a",
            "https://evil.example\\.nexusmods.com/a",
            "https://cf-files.nexusmods.com:444/a",
            "https://evil.example#.nexusmods.com/a",
            "https://evil.example?.nexusmods.com/a",
            "https://cf-files.nexusmods.com/a\r\nHost: evil.example",
            "file:///C:/a",
            "",
        ] {
            assert_eq!(WebRequest::get(NexusFiles, bad).unwrap_err(), WebError::Blocked, "{bad}");
        }
        assert!(WebRequest::get(NexusApi, "https://cf-files.nexusmods.com/a").is_err());
        let long = format!("https://api.github.com/{}", "a".repeat(MAX_ADDRESS_BYTES));
        assert!(WebRequest::get(GitHubApi, &long).is_err());
        let spaced = WebRequest::get(NexusFiles, "https://a.nexusmods.com/My \"Mod\" é.zip").unwrap();
        assert_eq!(spaced.url().reveal(), "https://a.nexusmods.com/My%20%22Mod%22%20%C3%A9.zip");
    }

    #[test]
    fn a_header_cannot_be_ended_early_and_secrets_are_not_printed() {
        let request = WebRequest::get(Site::NexusApi, "https://api.nexusmods.com/?key=abc").unwrap();
        for bad in ["", "a\r\nHost: x", "a\u{e9}", "a\0"] {
            assert!(request.clone().header("apikey", &Secret::new(bad)).is_err());
        }
        let request = request.header("apikey", &Secret::new("hunter2")).unwrap();
        let request = request.form(&[("code", "se cret&x=1")]);
        assert_eq!(request.posted_form().unwrap().reveal(), "code=se%20cret%26x%3D1");
        let shown = format!("{request:?}");
        assert!(!shown.contains("hunter2") && !shown.contains("abc") && !shown.contains("se%20"));
    }

    type Prepared = (u16, Vec<(&'static str, String)>, Vec<u8>, Option<WebError>);

    /// Gives prepared answers in turn, and remembers what was asked.
    #[derive(Debug)]
    struct Script {
        answers: Mutex<VecDeque<Prepared>>,
        asked: Mutex<Vec<(String, u64)>>,
    }

    impl Web for Script {
        fn send(&self, r: &WebRequest, _: &CancelFlag, to: &mut dyn Receiver) -> Result<(), WebError> {
            self.asked.lock().unwrap().push((r.url().reveal().to_owned(), r.from_byte()));
            let (status, headers, body, end) = self.answers.lock().unwrap().pop_front().unwrap();
            let headers = headers.into_iter().map(|(n, v)| (n.to_owned(), v)).collect();
            to.head(&WebHead { status, headers })?;
            for piece in body.chunks(3) {
                to.data(piece)?;
            }
            end.map_or(Ok(()), Err)
        }
    }

    type Answer = (u16, Vec<(&'static str, String)>, Vec<u8>, Option<WebError>);

    fn run(
        part: &Path,
        size: FileSize,
        answers: Vec<Answer>,
    ) -> (Result<(), FileError>, Vec<(String, u64)>) {
        let web = Script { answers: Mutex::new(answers.into()), asked: Mutex::default() };
        let url = "https://a.nexusmods.com/f.zip";
        let result =
            read_file(&web, Site::NexusFiles, url, part, size, &CancelFlag::default(), &|_| {});
        (result, web.asked.into_inner().unwrap())
    }

    #[test]
    fn a_download_goes_on_where_it_stopped_and_starts_again_when_it_has_to() {
        let dir = tempfile::TempDir::new().unwrap();
        let part = dir.path().join("f.part");
        let ten = FileSize::Exactly(10);
        let (got, _) = run(&part, ten, vec![(200, vec![], b"01234".to_vec(), Some(WebError::Offline))]);
        assert_eq!(got, Err(WebError::Offline.into()));
        assert_eq!(fs::read(&part).unwrap(), b"01234");
        let range = vec![("content-range", "bytes 5-9/10".to_owned())];
        let (got, asked) = run(&part, ten, vec![(206, range, b"56789".to_vec(), None)]);
        assert_eq!((got, asked[0].1), (Ok(()), 5));
        assert_eq!(fs::read(&part).unwrap(), b"0123456789");
        // Complete already: nobody is asked.
        assert_eq!(run(&part, ten, vec![]), (Ok(()), vec![]));

        // A server without ranges sends everything again.
        fs::write(&part, b"01234").unwrap();
        let (got, _) = run(&part, ten, vec![(200, vec![], b"0123456789".to_vec(), None)]);
        assert_eq!((got, fs::read(&part).unwrap().len()), (Ok(()), 10));
        // The wrong part of the file is never joined on.
        fs::write(&part, b"01234").unwrap();
        let range = vec![("content-range", "bytes 0-9/10".to_owned())];
        let (got, _) = run(&part, ten, vec![(206, range, b"0123456789".to_vec(), None)]);
        assert_eq!((got, fs::read(&part).unwrap().len()), (Err(FileError::WrongSize), 0));
        fs::write(&part, b"01234").unwrap();
        let (got, asked) =
            run(&part, ten, vec![(416, vec![], vec![], None), (200, vec![], b"0123456789".to_vec(), None)]);
        assert_eq!((got, asked[1].1), (Ok(()), 0));
    }

    #[test]
    fn a_file_of_the_wrong_size_is_refused_and_thrown_away() {
        let dir = tempfile::TempDir::new().unwrap();
        let part = dir.path().join("f.part");
        let ten = FileSize::Exactly(10);
        let length = |n: &str| vec![("content-length", n.to_owned())];
        for answer in [
            (200, length("11"), vec![1; 11], None),
            (200, vec![], vec![1; 11], None),
            (200, length("9"), vec![1; 9], None),
        ] {
            let (got, _) = run(&part, ten, vec![answer]);
            assert_eq!(got, Err(FileError::WrongSize));
            assert_eq!(fs::metadata(&part).unwrap().len(), 0);
        }
        assert!(FileSize::AboutKb(10).fits(10_240) && FileSize::AboutKb(10).fits(10_000));
        assert!(!FileSize::AboutKb(10).fits(12_000) && !FileSize::AboutKb(10).fits(5_000));
    }

    #[test]
    fn redirects_stay_with_the_site_and_an_error_page_is_not_saved() {
        let dir = tempfile::TempDir::new().unwrap();
        let part = dir.path().join("f.part");
        let to = |url: &str| (302, vec![("location", url.to_owned())], b"moved".to_vec(), None);
        let (got, asked) = run(
            &part,
            FileSize::Unknown,
            vec![to("https://b.nexus-cdn.com/f"), (200, vec![], b"file".to_vec(), None)],
        );
        assert_eq!((got, asked[1].0.as_str()), (Ok(()), "https://b.nexus-cdn.com/f"));
        assert_eq!(fs::read(&part).unwrap(), b"file");
        fs::remove_file(&part).unwrap();
        for away in ["https://evil.example/f", "http://b.nexus-cdn.com/f", "/f", ""] {
            let (got, asked) = run(&part, FileSize::Unknown, vec![to(away)]);
            assert_eq!((got, asked.len()), (Err(WebError::Blocked.into()), 1), "{away}");
        }
        let around = (0..=MAX_REDIRECTS).map(|_| to("https://a.nexusmods.com/f")).collect();
        assert_eq!(run(&part, FileSize::Unknown, around).0, Err(FileError::Refused(302)));
        let (got, _) = run(&part, FileSize::Unknown, vec![(403, vec![], b"<html>".to_vec(), None)]);
        assert_eq!(got, Err(FileError::Refused(403)));
        assert_eq!(fs::metadata(&part).unwrap().len(), 0);
    }
}
