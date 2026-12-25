//! `nxm://` links, which the "Mod Manager Download" button on Nexus Mods opens.
//!
//! Any web page can open such a link, so nothing in one is trusted: every part is checked, and
//! what is passed on is written again from the checked parts.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fablex_install::{is_nexus_game, SourceUrl};

use super::web::{encode, Secret};

const MAX_LINK_BYTES: usize = 2048;
const MAX_KEY_BYTES: usize = 256;

/// One file on Nexus Mods, with the pass a free account needs to download it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxmFile {
    /// The game as it is written in Nexus addresses.
    pub game: String,
    /// Number of the mod page.
    pub mod_id: u64,
    /// Number of the file.
    pub file_id: u64,
    /// What the site adds when its download button is used.
    pub pass: Option<NxmPass>,
}

/// Lets one account download one file for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NxmPass {
    /// The one-time key.
    pub key: Secret,
    /// When it stops working, in seconds since 1970.
    pub expires: u64,
    /// The account it was made for.
    pub user_id: Option<u64>,
}

impl NxmPass {
    /// Whether the time is over.
    #[must_use]
    pub fn is_over(&self, now: SystemTime) -> bool {
        now.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs() >= self.expires
    }
}

/// A link that was understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NxmLink {
    /// One file of a mod.
    File(NxmFile),
    /// Something this app does not do, such as a collection. Another mod manager may.
    Other {
        /// The game, or the word that stands in its place.
        game: String,
        /// The whole link. It has only characters that belong in one.
        link: Secret,
    },
}

/// Why a link was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadLink;

fn number(text: &str) -> Option<u64> {
    let plain = (1..=18).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| text.parse().ok()).flatten().filter(|n| *n > 0)
}

pub(crate) fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = text.get(at + 1..at + 3).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl NxmLink {
    /// Whether `text` is meant to be such a link, sound or not.
    #[must_use]
    pub fn looks_like_one(text: &str) -> bool {
        text.trim_start().get(..4).is_some_and(|s| s.eq_ignore_ascii_case("nxm:"))
    }

    /// Reads a link from the site.
    pub fn parse(text: &str) -> Result<Self, BadLink> {
        let text = text.trim();
        let sound = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/?&=%+".contains(&b);
        if text.len() > MAX_LINK_BYTES || !text.bytes().all(sound) {
            return Err(BadLink);
        }
        let rest = text
            .get(..6)
            .filter(|s| s.eq_ignore_ascii_case("nxm://"))
            .map(|_| &text[6..])
            .ok_or(BadLink)?;
        let (place, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (game, path) = place.split_once('/').unwrap_or((place, ""));
        let game = game.to_ascii_lowercase();
        if !is_nexus_game(&game) {
            return Err(BadLink);
        }
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        let ["mods", mod_id, "files", file_id] = parts[..] else {
            let link = Secret::new(format!("nxm://{game}{}", &rest[game.len()..]));
            return Ok(Self::Other { game, link });
        };
        let (mut key, mut expires, mut user) = (None, None, None);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (name, value) = pair.split_once('=').ok_or(BadLink)?;
            let slot = match name {
                "key" => &mut key,
                "expires" => &mut expires,
                "user_id" => &mut user,
                // The site says where on the page the button was, for instance.
                _ => continue,
            };
            // With two of them, two readers could see different links.
            if slot.replace(decode(value).ok_or(BadLink)?).is_some() {
                return Err(BadLink);
            }
        }
        let user_id = user.map(|u| number(&u).ok_or(BadLink)).transpose()?;
        let pass = match (key, expires) {
            (Some(key), Some(expires)) => {
                if key.is_empty() || key.len() > MAX_KEY_BYTES || !key.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err(BadLink);
                }
                let expires = number(&expires).ok_or(BadLink)?;
                Some(NxmPass { key: Secret::new(key), expires, user_id })
            }
            (None, None) => None,
            _ => return Err(BadLink),
        };
        Ok(Self::File(NxmFile {
            game,
            mod_id: number(mod_id).ok_or(BadLink)?,
            file_id: number(file_id).ok_or(BadLink)?,
            pass,
        }))
    }

    /// The game the link is for.
    #[must_use]
    pub fn game(&self) -> &str {
        match self {
            Self::File(file) => &file.game,
            Self::Other { game, .. } => game,
        }
    }

    /// The link again, for another program or another window of this one.
    #[must_use]
    pub fn to_link(&self) -> Secret {
        match self {
            Self::Other { link, .. } => link.clone(),
            Self::File(NxmFile { game, mod_id, file_id, pass }) => {
                let mut out = format!("nxm://{game}/mods/{mod_id}/files/{file_id}");
                if let Some(pass) = pass {
                    out.push_str(&format!("?key={}&expires={}", encode(pass.key.reveal()), pass.expires));
                    if let Some(user) = pass.user_id {
                        out.push_str(&format!("&user_id={user}"));
                    }
                }
                Secret::new(out)
            }
        }
    }
}

/// The mod page of Nexus Mods that `url` shows, with the file it names. `Some(None)` is a page
/// without a file.
#[allow(clippy::option_option)]
pub(crate) fn nexus_page(url: &SourceUrl) -> Option<Option<NxmFile>> {
    let (_, host, tail) = url.parts();
    if !matches!(host, "nexusmods.com" | "www.nexusmods.com" | "next.nexusmods.com") {
        return None;
    }
    let tail = tail.split('#').next()?;
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let (["games", game, "mods", mod_id] | [game, "mods", mod_id]) = parts[..] else {
        return Some(None);
    };
    let file_id = query.split('&').find_map(|p| p.strip_prefix("file_id=")).and_then(number);
    let game = game.to_ascii_lowercase();
    Some(file_id.zip(number(mod_id)).filter(|_| is_nexus_game(&game)).map(|(file_id, mod_id)| {
        NxmFile { game, mod_id, file_id, pass: None }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "nxm://Fable/mods/12/files/345?key=aB-_%3D&expires=1700000000&user_id=9&placement=top";

    fn file(text: &str) -> NxmFile {
        match NxmLink::parse(text) {
            Ok(NxmLink::File(file)) => file,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn a_link_from_the_site_is_read_and_written_again() {
        let got = file(GOOD);
        assert_eq!((got.game.as_str(), got.mod_id, got.file_id), ("fable", 12, 345));
        let pass = got.pass.clone().unwrap();
        assert_eq!((pass.key.reveal(), pass.expires, pass.user_id), ("aB-_=", 1_700_000_000, Some(9)));
        let at = |s| UNIX_EPOCH + Duration::from_secs(s);
        assert!(!pass.is_over(at(1_699_999_999)) && pass.is_over(at(1_700_000_000)));
        let again = NxmLink::File(got).to_link();
        assert_eq!(again.reveal(), "nxm://fable/mods/12/files/345?key=aB-_%3D&expires=1700000000&user_id=9");
        assert_eq!(file("nxm://fable/mods/1/files/2/").pass, None);
        assert!(!format!("{:?}", NxmLink::parse(GOOD)).contains("aB-"));
    }

    #[test]
    fn hostile_links_are_refused() {
        for bad in [
            "",
            "nxm:",
            "nxm://",
            "nxm:///mods/1/files/2",
            "https://fable/mods/1/files/2",
            "nxm://fable/mods/0/files/2",
            "nxm://fable/mods/-1/files/2",
            "nxm://fable/mods/1e3/files/2",
            "nxm://fable/mods/9999999999999999999999/files/2",
            "nxm://fable@evil.example/mods/1/files/2",
            "nxm://../mods/1/files/2",
            "nxm://fable/mods/1/files/2?key=a",
            "nxm://fable/mods/1/files/2?expires=1",
            "nxm://fable/mods/1/files/2?key=&expires=1",
            "nxm://fable/mods/1/files/2?key=a&key=b&expires=1",
            "nxm://fable/mods/1/files/2?key=a%0d%0aHost&expires=1",
            "nxm://fable/mods/1/files/2?key=%zz&expires=1",
            "nxm://fable/mods/1/files/2?key=a&expires=soon",
            "nxm://fable/mods/1/files/2\" --game-dir=C:/x",
            "nxm://fable/mods/1/files/2 calc.exe",
            "nxm://fable/mods/1/files/2\nnxm://x",
            "nxm://f\u{430}ble/mods/1/files/2",
        ] {
            assert_eq!(NxmLink::parse(bad), Err(BadLink), "{bad:?}");
        }
        let long = format!("nxm://fable/mods/1/files/2?x={}", "a".repeat(MAX_LINK_BYTES));
        assert_eq!(NxmLink::parse(&long), Err(BadLink));
    }

    #[test]
    fn the_file_in_an_address_of_the_site_is_found() {
        let page = |url: &str| nexus_page(&SourceUrl::parse(url).unwrap());
        let file = |t: &str| page(&format!("https://www.nexusmods.com/{t}")).unwrap().map(|f| (f.mod_id, f.file_id));
        assert_eq!(file("fable/mods/12?tab=files&file_id=345"), Some((12, 345)));
        assert_eq!(file("games/fable/mods/12?file_id=345#x"), Some((12, 345)));
        for none in ["fable/mods/12", "fable/mods/12?file_id=x", "users/1", "fable/mods/x?file_id=1"] {
            assert_eq!(file(none), None);
        }
        assert_eq!(page("https://nexusmods.com.example.com/fable/mods/12?file_id=1"), None);
    }

    #[test]
    fn links_for_things_only_others_do_are_kept_whole() {
        for (text, game) in [
            ("nxm://skyrim/collections/abc123/revisions/4", "skyrim"),
            ("nxm://oauth/callback?code=1&state=2", "oauth"),
            ("nxm://premium", "premium"),
        ] {
            let link = NxmLink::parse(text).unwrap();
            assert_eq!((link.game(), link.to_link().reveal()), (game, text.trim()));
            assert!(matches!(link, NxmLink::Other { .. }));
        }
    }
}
