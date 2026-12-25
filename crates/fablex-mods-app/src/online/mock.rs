//! A stand-in for Nexus Mods and GitHub. For tests: it answers in memory, and the desktop shell's
//! tests put it behind a port of this PC to try the real transport.

#![allow(clippy::unwrap_used, missing_docs)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use md5::{Digest, Md5};
use serde_json::json;

use super::web::{Receiver, Web, WebError, WebHead, WebRequest};
use crate::fableext_setup::CancelFlag;
use crate::updater::Sha256;

/// A key that works, for account 9.
pub const GOOD_KEY: &str = "good-key-of-a-tester";
/// The pass that works for a free account.
pub const GOOD_PASS: &str = "pass-1";
/// Codes and tokens of the sign-in through the browser.
pub const GOOD_CODE: &str = "code/1";

/// What goes wrong.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trouble {
    #[default]
    None,
    Offline,
    /// The site says that the pass is over.
    LinkOver,
    /// Too many requests.
    Limited,
    /// The mod waits for a moderator.
    Moderated,
    /// The file is shorter than announced.
    WrongSize,
    /// The file has the right size and another content.
    WrongContent,
    /// Nexus has no fingerprint of the file.
    NoFingerprint,
    /// The file is said to be on somebody else's server.
    OtherHost,
    /// The file's server sends the app to somebody else.
    Redirect,
    /// An answer that is no JSON.
    Garbage,
    /// Names that try to leave the folder or to mislead.
    EvilNames,
    ServerError,
    /// The connection breaks in the middle of the file.
    BreaksOff,
}

#[derive(Debug, Clone)]
pub struct MockFile {
    pub name: String,
    pub version: String,
    pub category: u64,
    pub uploaded: u64,
    pub body: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct State {
    pub premium: bool,
    pub trouble: Trouble,
    /// Files by the numbers of the mod and the file.
    pub files: BTreeMap<(u64, u64), MockFile>,
    /// From the old to the new file.
    pub updates: Vec<(u64, u64)>,
    pub changelog: BTreeMap<String, Vec<String>>,
    /// Files of the only release of `github.com/me/roads`.
    pub release: Vec<(String, Vec<u8>)>,
    pub release_tag: String,
    /// Every address that was asked for, without its query.
    pub asked: Vec<String>,
    /// Refresh tokens are good once.
    pub refresh: u64,
}

/// The stand-in.
#[derive(Debug, Clone, Default)]
pub struct MockSites(Arc<Mutex<State>>);

type Answer = (u16, Vec<(String, String)>, Vec<u8>);

fn json(status: u16, value: &serde_json::Value) -> Answer {
    let headers = vec![
        ("content-type".to_owned(), "application/json".to_owned()),
        ("x-rl-hourly-remaining".to_owned(), "499".to_owned()),
        ("x-rl-daily-remaining".to_owned(), "19999".to_owned()),
    ];
    (status, headers, value.to_string().into_bytes())
}

fn error(status: u16) -> Answer {
    json(status, &json!({"code": status, "message": "no"}))
}

fn md5(bytes: &[u8]) -> String {
    Md5::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize_hex()
}

/// The fields of a query or a form.
fn fields(text: &str) -> BTreeMap<String, String> {
    text.split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_owned(), super::nxm::decode(v).unwrap_or_default()))
        .collect()
}

/// One request as the stand-in sees it.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    /// With the host, without the scheme.
    pub url: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub form: Option<String>,
    pub from_byte: u64,
}

impl Asked {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

impl MockSites {
    #[must_use]
    pub fn new() -> Self {
        let sites = Self::default();
        let mut s = sites.state();
        s.release_tag = "v2.0.0".to_owned();
        s.changelog.insert("1.1".to_owned(), vec!["Fixes the boots.".to_owned()]);
        drop(s);
        sites
    }

    #[must_use]
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn add_file(&self, mod_id: u64, file_id: u64, version: &str, body: &[u8]) {
        let file = MockFile {
            name: format!("Boots-{mod_id}-{file_id}.zip"),
            version: version.to_owned(),
            category: 1,
            uploaded: file_id,
            body: body.to_vec(),
        };
        self.state().files.insert((mod_id, file_id), file);
    }

    /// Answers one request.
    #[must_use]
    pub fn answer(&self, asked: &Asked) -> Answer {
        let (address, query) = asked.url.split_once('?').unwrap_or((&asked.url, ""));
        let (host, path) = address.split_once('/').unwrap_or((address, ""));
        let mut s = self.state();
        s.asked.push(address.to_owned());
        match host {
            "api.nexusmods.com" => nexus(&s, asked, path, &fields(query)),
            "users.nexusmods.com" => accounts(&mut s, asked, path),
            "files.nexus-cdn.com" => file_server(&s, asked, path),
            "api.github.com" => github(&s, path),
            "github.com" => {
                let to = format!("https://release-assets.githubusercontent.com/{path}?sig=x");
                (302, vec![("location".to_owned(), to)], b"moved".to_vec())
            }
            "release-assets.githubusercontent.com" => {
                let name = path.rsplit('/').next().unwrap_or_default();
                match s.release.iter().find(|(n, _)| n == name) {
                    Some((_, body)) => send_file(&s, asked, body),
                    None => error(404),
                }
            }
            other => panic!("nobody may ask {other}"),
        }
    }
}

fn nexus(s: &State, asked: &Asked, path: &str, query: &BTreeMap<String, String>) -> Answer {
    assert_eq!(asked.header("application-name"), Some("Fable Mod Manager"));
    assert_eq!(asked.header("application-version"), Some(env!("CARGO_PKG_VERSION")));
    let token = format!("Bearer access-{}", s.refresh);
    if asked.header("apikey") != Some(GOOD_KEY) && asked.header("authorization") != Some(&token) {
        return error(401);
    }
    match s.trouble {
        Trouble::Limited => {
            let mut answer = error(429);
            answer.1.retain(|(n, _)| !n.starts_with("x-rl"));
            answer.1.push(("x-rl-hourly-remaining".to_owned(), "0".to_owned()));
            return answer;
        }
        Trouble::Garbage => return (200, Vec::new(), b"<html>Welcome to the hotel".to_vec()),
        Trouble::ServerError => return error(503),
        _ => {}
    }
    let parts: Vec<&str> = path.split('/').collect();
    let evil = s.trouble == Trouble::EvilNames;
    let about = |mod_id: u64, file_id: u64| {
        let f = s.files.get(&(mod_id, file_id))?;
        let name = if evil { r"..\..\con.exe".to_owned() } else { f.name.clone() };
        Some(json!({
            "file_id": file_id, "name": f.name, "version": f.version, "category_id": f.category,
            "file_name": name, "uploaded_timestamp": f.uploaded,
            "size_kb": f.body.len() / 1024, "size_in_bytes": f.body.len(),
        }))
    };
    let number = |t: &str| t.trim_end_matches(".json").parse::<u64>().unwrap_or(0);
    match parts[..] {
        ["v1", "users", "validate.json"] => json(
            200,
            &json!({"user_id": 9, "name": "Tester", "is_premium": s.premium, "email": "private@example.com", "key": GOOD_KEY}),
        ),
        ["v1", "games", "fable", "mods", "md5_search", hash] => {
            let hash = hash.trim_end_matches(".json");
            let found: Vec<_> = s
                .files
                .iter()
                .filter(|(_, f)| md5(&f.body) == hash)
                .map(|((_, id), _)| json!({"mod": {}, "file_details": {"file_id": id}}))
                .collect();
            match (s.trouble, found.is_empty()) {
                (Trouble::NoFingerprint, _) => error(404),
                (Trouble::WrongContent, _) => {
                    json(200, &json!([{"mod": {}, "file_details": {"file_id": 999}}]))
                }
                (_, true) => error(404),
                (_, false) => json(200, &json!(found)),
            }
        }
        ["v1", "games", "fable", "mods", one] => {
            let id = number(one);
            if !s.files.keys().any(|(m, _)| *m == id) {
                return error(404);
            }
            if s.trouble == Trouble::Moderated {
                return json(200, &json!({"mod_id": id, "available": false, "status": "under_moderation"}));
            }
            let name = if evil { "Boots\u{202e}\r\nof evil".to_owned() } else { "Better Boots".to_owned() };
            json(200, &json!({"mod_id": id, "name": name, "available": true, "status": "published"}))
        }
        ["v1", "games", "fable", "mods", m, "files", f, "download_link.json"] => {
            let (m, f) = (number(m), number(f));
            if !s.files.contains_key(&(m, f)) {
                return error(404);
            }
            match (query.get("key").map(String::as_str), s.trouble) {
                (Some(_), Trouble::LinkOver) => return error(410),
                (Some(GOOD_PASS), _) => {}
                (Some(_), _) => return error(400),
                (None, _) if !s.premium => return error(403),
                (None, _) => {}
            }
            let host = if s.trouble == Trouble::OtherHost { "evil.example" } else { "files.nexus-cdn.com" };
            json(200, &json!([{"name": "CDN", "short_name": "CDN", "URI": format!("https://{host}/{m}/{f}/My File.zip?md5=x&expires=1")}]))
        }
        ["v1", "games", "fable", "mods", m, "files.json"] => {
            let m = number(m);
            let files: Vec<_> =
                s.files.keys().filter(|(id, _)| *id == m).filter_map(|(m, f)| about(*m, *f)).collect();
            let updates: Vec<_> =
                s.updates.iter().map(|(o, n)| json!({"old_file_id": o, "new_file_id": n})).collect();
            json(200, &json!({"files": files, "file_updates": updates}))
        }
        ["v1", "games", "fable", "mods", _, "changelogs.json"] => {
            if s.changelog.is_empty() { json(200, &json!([])) } else { json(200, &json!(s.changelog)) }
        }
        ["v1", "games", "fable", "mods", m, "files", f] => {
            about(number(m), number(f)).map_or_else(|| error(404), |f| json(200, &f))
        }
        _ => error(404),
    }
}

fn accounts(s: &mut State, asked: &Asked, path: &str) -> Answer {
    match path {
        "oauth/token" => {
            let form = fields(asked.form.as_deref().unwrap_or_default());
            let get = |n: &str| form.get(n).map(String::as_str).unwrap_or_default();
            assert_eq!(get("client_id"), "test-client");
            let good = match get("grant_type") {
                "authorization_code" => get("code") == GOOD_CODE && get("code_verifier").len() >= 43,
                "refresh_token" => get("refresh_token") == format!("refresh-{}", s.refresh),
                _ => false,
            };
            if !good {
                return error(400);
            }
            s.refresh += 1;
            json(
                200,
                &json!({
                    "access_token": format!("access-{}", s.refresh),
                    "refresh_token": format!("refresh-{}", s.refresh),
                    "expires_in": 60, "token_type": "Bearer",
                }),
            )
        }
        "oauth/userinfo" => {
            let roles = if s.premium { json!(["member", "premium"]) } else { json!(["member"]) };
            json(200, &json!({"sub": "9", "name": "Tester", "membership_roles": roles}))
        }
        _ => error(404),
    }
}

fn file_server(s: &State, asked: &Asked, path: &str) -> Answer {
    for secret in ["apikey", "authorization"] {
        assert_eq!(asked.header(secret), None, "the file servers never see the key");
    }
    let parts: Vec<u64> = path.split('/').filter_map(|p| p.parse().ok()).collect();
    let Some(file) = parts.get(1).and_then(|f| s.files.get(&(parts[0], *f))) else {
        return error(404);
    };
    match s.trouble {
        Trouble::Redirect => {
            (302, vec![("location".to_owned(), "https://evil.example/x.zip".to_owned())], Vec::new())
        }
        Trouble::WrongSize => send_file(s, asked, &file.body[1..]),
        Trouble::WrongContent => {
            let mut other = file.body.clone();
            other[0] ^= 1;
            send_file(s, asked, &other)
        }
        _ => send_file(s, asked, &file.body),
    }
}

fn length(bytes: usize) -> (String, String) {
    ("content-length".to_owned(), bytes.to_string())
}

fn send_file(_: &State, asked: &Asked, body: &[u8]) -> Answer {
    let from = usize::try_from(asked.from_byte).unwrap();
    if from == 0 {
        return (200, vec![length(body.len())], body.to_vec());
    }
    if from >= body.len() {
        return error(416);
    }
    let range = format!("bytes {from}-{}/{}", body.len() - 1, body.len());
    (206, vec![length(body.len() - from), ("content-range".to_owned(), range)], body[from..].to_vec())
}

fn github(s: &State, path: &str) -> Answer {
    match s.trouble {
        Trouble::Limited => {
            let mut answer = error(403);
            answer.1 = vec![("x-ratelimit-remaining".to_owned(), "0".to_owned()), ("retry-after".to_owned(), "120".to_owned())];
            return answer;
        }
        Trouble::Garbage => return (200, Vec::new(), b"{".to_vec()),
        _ => {}
    }
    let tag = path.strip_prefix("repos/me/roads/releases/tags/");
    if path != "repos/me/roads/releases/latest" && tag != Some(&s.release_tag) {
        return error(404);
    }
    let assets: Vec<_> = s
        .release
        .iter()
        .map(|(name, body)| {
            let mut hash = sha256(body);
            if s.trouble == Trouble::WrongContent {
                hash = "0".repeat(64);
            }
            let host = if s.trouble == Trouble::OtherHost { "https://evil.example" } else { "https://github.com" };
            json!({
                "name": name, "size": body.len(), "state": "uploaded",
                "digest": format!("sha256:{hash}"),
                "browser_download_url": format!("{host}/me/roads/releases/download/{}/{name}", s.release_tag),
            })
        })
        .collect();
    json(200, &json!({"tag_name": s.release_tag, "body": "New roads.", "draft": false, "assets": assets}))
}

impl Web for MockSites {
    fn send(&self, request: &WebRequest, _: &CancelFlag, to: &mut dyn Receiver) -> Result<(), WebError> {
        let trouble = self.state().trouble;
        if trouble == Trouble::Offline {
            return Err(WebError::Offline);
        }
        let (status, headers, body) = self.answer(&Asked {
            url: request.url().reveal().trim_start_matches("https://").to_owned(),
            headers: request
                .headers()
                .iter()
                .map(|(n, v)| (n.to_ascii_lowercase(), v.reveal().to_owned()))
                .collect(),
            form: request.posted_form().map(|f| f.reveal().to_owned()),
            from_byte: request.from_byte(),
        });
        to.head(&WebHead { status, headers })?;
        let breaks = trouble == Trouble::BreaksOff && request.is_file();
        let end = if breaks { body.len() / 2 } else { body.len() };
        for piece in body[..end].chunks(1000) {
            to.data(piece)?;
        }
        if breaks { Err(WebError::Offline) } else { Ok(()) }
    }
}
