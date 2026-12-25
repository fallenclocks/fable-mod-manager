//! Mod files attached to GitHub releases. Public, so no account is needed.

use fablex_install::{is_github_name, SourceUrl};
use serde::Deserialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::nexus::{retry_after, shown, Limits};
use super::nxm::decode;
use super::web::{encode, read_text, Secret, Site, Web, WebError, WebRequest};
use crate::fableext_setup::CancelFlag;

/// What a link to GitHub points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GithubLink {
    pub(crate) owner: String,
    pub(crate) repo: String,
    /// One release, or the latest.
    pub(crate) tag: Option<String>,
    /// One file of the release.
    pub(crate) asset: Option<String>,
}

fn plain(text: String) -> Option<String> {
    let ok = !text.is_empty() && text.len() <= 200 && !text.chars().any(char::is_control);
    ok.then_some(text)
}

impl GithubLink {
    /// Reads the address of a repository, a release, or a file of a release.
    pub(crate) fn parse(url: &SourceUrl) -> Option<Self> {
        let (_, host, tail) = url.parts();
        if !matches!(host, "github.com" | "www.github.com") {
            return None;
        }
        let path = tail.split(['?', '#']).next()?;
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let [owner, repo, rest @ ..] = &parts[..] else {
            return None;
        };
        if !is_github_name(owner) || !is_github_name(repo) {
            return None;
        }
        let (tag, asset) = match rest {
            [] | ["releases"] | ["releases", "latest"] => (None, None),
            ["releases", "latest", "download", asset] => (None, Some(*asset)),
            ["releases", "download", tag, asset] => (Some(*tag), Some(*asset)),
            // A tag can contain slashes.
            ["releases", "tag", tag @ ..] if !tag.is_empty() => {
                let tag = plain(decode(&tag.join("/"))?)?;
                return Some(Self {
                    owner: (*owner).to_owned(),
                    repo: (*repo).to_owned(),
                    tag: Some(tag),
                    asset: None,
                });
            }
            _ => return None,
        };
        let read = |t: Option<&str>| t.map(|t| decode(t).and_then(plain).ok_or(())).transpose().ok();
        Some(Self {
            owner: (*owner).to_owned(),
            repo: (*repo).to_owned(),
            tag: read(tag)?,
            asset: read(asset)?,
        })
    }
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GithubFile {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) size: u64,
    pub(crate) sha256: Option<String>,
}

/// A published release with the files that can be mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GithubRelease {
    pub(crate) tag: String,
    pub(crate) notes: String,
    pub(crate) files: Vec<GithubFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GithubError {
    Web(WebError),
    /// No such repository, or no release for everybody.
    NoRelease,
    Limited(SystemTime),
    Server(u16),
    BadAnswer,
}

impl From<WebError> for GithubError {
    fn from(err: WebError) -> Self {
        Self::Web(err)
    }
}

pub(crate) fn find_release(
    web: &dyn Web,
    limits: &Limits,
    owner: &str,
    repo: &str,
    tag: Option<&str>,
    cancel: &CancelFlag,
) -> Result<GithubRelease, GithubError> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        assets: Vec<Asset>,
    }
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
        size: u64,
        #[serde(default)]
        digest: Option<String>,
        #[serde(default)]
        state: Option<String>,
    }
    if let Some(until) = limits.check(Site::GitHubApi) {
        return Err(GithubError::Limited(until));
    }
    let which = tag.map_or_else(|| "latest".to_owned(), |t| format!("tags/{}", encode(t)));
    let url = format!("https://api.github.com/repos/{owner}/{repo}/releases/{which}");
    let request = WebRequest::get(Site::GitHubApi, &url)?
        .header("Accept", &Secret::new("application/vnd.github+json"))?
        .header("X-GitHub-Api-Version", &Secret::new("2022-11-28"))?;
    let (head, body) = read_text(web, &request, cancel)?;
    let none_left = head.number("x-ratelimit-remaining") == Some(0);
    match head.status {
        200 => {}
        404 => return Err(GithubError::NoRelease),
        429 | 403 if head.status == 429 || none_left || head.get("retry-after").is_some() => {
            let now = SystemTime::now();
            let reset = head
                .number("x-ratelimit-reset")
                .map(|at| UNIX_EPOCH + Duration::from_secs(at.min(1 << 40)))
                .filter(|_| none_left);
            let until = retry_after(&head, now)
                .or(reset)
                .unwrap_or(now + Duration::from_secs(60))
                .min(now + Duration::from_secs(24 * 3600));
            limits.hold(Site::GitHubApi, until);
            return Err(GithubError::Limited(until));
        }
        status => return Err(GithubError::Server(status)),
    }
    let release: Release = serde_json::from_str(&body).map_err(|_| GithubError::BadAnswer)?;
    let tag = plain(release.tag_name).ok_or(GithubError::BadAnswer)?;
    if release.draft {
        return Err(GithubError::NoRelease);
    }
    let is_archive = |name: &str| {
        let name = name.to_ascii_lowercase();
        [".zip", ".7z", ".rar"].iter().any(|e| name.ends_with(e))
    };
    let own = format!("https://github.com/{owner}/{repo}/releases/download/").to_ascii_lowercase();
    let files = release
        .assets
        .into_iter()
        .filter(|a| a.state.as_deref().is_none_or(|s| s == "uploaded"))
        .filter(|a| is_archive(&a.name) && plain(a.name.clone()).is_some() && a.size > 0)
        .filter(|a| a.browser_download_url.to_ascii_lowercase().starts_with(&own))
        .map(|a| GithubFile {
            sha256: a
                .digest
                .and_then(|d| d.strip_prefix("sha256:").map(str::to_ascii_lowercase))
                .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())),
            name: a.name,
            url: a.browser_download_url,
            size: a.size,
        })
        .collect();
    Ok(GithubRelease { tag, notes: release.body.unwrap_or_default(), files })
}

/// A release's name for the player.
pub(crate) fn title(repo: &str, tag: &str) -> String {
    format!("{} {}", shown(repo, 80), shown(tag, 40))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(url: &str) -> Option<(String, String, Option<String>, Option<String>)> {
        let link = GithubLink::parse(&SourceUrl::parse(url).unwrap())?;
        Some((link.owner, link.repo, link.tag, link.asset))
    }

    #[test]
    fn github_addresses_are_told_apart() {
        let is = |tag: Option<&str>, asset: Option<&str>| {
            Some(("me".to_owned(), "my-mod".to_owned(), tag.map(Into::into), asset.map(Into::into)))
        };
        let at = |tail: &str| read(&format!("https://github.com/me/my-mod{tail}"));
        assert_eq!(at(""), is(None, None));
        assert_eq!(at("/releases/latest?x=1"), is(None, None));
        assert_eq!(at("/releases/tag/v1.0"), is(Some("v1.0"), None));
        assert_eq!(at("/releases/tag/mod/v1.0"), is(Some("mod/v1.0"), None));
        assert_eq!(at("/releases/download/v1%2B2/a%20b.zip"), is(Some("v1+2"), Some("a b.zip")));
        assert_eq!(at("/issues/1"), None);
        assert_eq!(read("https://github.com/me"), None);
        assert_eq!(read("https://github.com/me/.."), None);
        assert_eq!(read("https://github.com.example.com/me/my-mod"), None);
    }
}
