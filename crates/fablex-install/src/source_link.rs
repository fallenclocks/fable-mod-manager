//! Web addresses a mod came from, kept in its install record and carried by share codes.
//!
//! An address can come from a stranger's share code, so [`SourceUrl`] can only be built by
//! [`SourceUrl::parse`] and every reader (dialogs, install records, loadout files, share codes)
//! goes through it. This crate never opens or contacts an address.
//!
//! The rules aim at one thing: the address shown is the address opened, and its host is what it
//! looks like.
//!
//! - `https://` only. Scheme and host are stored in lower case.
//! - ASCII only. Browsers copy addresses in ASCII form, and other alphabets allow lookalikes and
//!   text that changes direction.
//! - The host must be a normal name with a dot, such as `www.example.com`. Refused: internationalised
//!   names in their `xn--` form (a browser may show them as something else), IP addresses in any
//!   notation, and names that only mean something on the player's own network (`localhost`,
//!   `*.local`).
//! - No port and no user name or password: mod pages need neither, and both are used to dress up
//!   a host.
//! - No whitespace, control characters (also percent-encoded), quotes, backslashes, or broken
//!   percent-escapes, and at most [`MAX_SOURCE_URL_BYTES`] bytes.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use fablex_sdk::validate_mod_id;
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::InstallError;
use crate::loadouts::Loadout;
use crate::marker::{read_install_marker, write_install_marker};

/// Longest accepted address, in bytes.
pub const MAX_SOURCE_URL_BYTES: usize = 1024;

const SCHEME: &str = "https://";

/// Endings that name something on the player's own machine or network.
const LOCAL_SUFFIXES: [&str; 6] = ["localhost", "local", "internal", "lan", "intranet", "home"];

/// Why [`SourceUrl::parse`] refused an address. The messages are written for players.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SourceUrlError {
    /// Longer than [`MAX_SOURCE_URL_BYTES`].
    #[error("the address is too long")]
    TooLong,
    /// Any scheme other than `https`, or none.
    #[error("the address must start with https://")]
    NotHttps,
    /// Whitespace, control characters, quotes, backslashes, or a broken percent-escape.
    #[error("the address contains spaces or characters that don't belong in a web address")]
    BadCharacter,
    /// Characters outside ASCII, or an `xn--` host.
    #[error("the address uses special letters that can imitate another site")]
    Lookalike,
    /// `user:pass@` in front of the host.
    #[error("the address contains a user name or password")]
    Credentials,
    /// A port after the host.
    #[error("the address contains a port number")]
    Port,
    /// The host is empty or not a valid name.
    #[error("the address has no valid site name")]
    BadHost,
    /// The host is an IP address or a name on the player's own network.
    #[error("the address points to a numeric or local network address, not a website")]
    NotAWebsite,
}

/// A checked `https` address. See the [module documentation](self) for the rules.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct SourceUrl(String);

impl SourceUrl {
    /// Checks `raw` and puts its scheme and host in lower case.
    ///
    /// Surrounding whitespace is refused like any other; trim typed input first.
    pub fn parse(raw: &str) -> Result<Self, SourceUrlError> {
        if raw.len() > MAX_SOURCE_URL_BYTES {
            return Err(SourceUrlError::TooLong);
        }
        if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(SourceUrlError::BadCharacter);
        }
        if !raw.is_ascii() {
            return Err(SourceUrlError::Lookalike);
        }
        if raw.contains(['\\', '"', '<', '>', '^', '`', '{', '|', '}']) || !valid_escapes(raw) {
            return Err(SourceUrlError::BadCharacter);
        }
        let rest = raw
            .get(..SCHEME.len())
            .filter(|s| s.eq_ignore_ascii_case(SCHEME))
            .map(|_| &raw[SCHEME.len()..])
            .ok_or(SourceUrlError::NotHttps)?;
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(host_end);
        let host = authority.to_ascii_lowercase();
        check_host(&host)?;
        Ok(Self(format!("{SCHEME}{host}{tail}")))
    }

    /// The full address.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The address split into scheme, host, and everything after the host.
    #[must_use]
    pub fn parts(&self) -> (&str, &str, &str) {
        let (scheme, rest) = self.0.split_at(SCHEME.len());
        let (host, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        (scheme, host, tail)
    }

    /// The site name, such as `www.example.com`.
    #[must_use]
    pub fn host(&self) -> &str {
        self.parts().1
    }
}

impl fmt::Display for SourceUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Every `%` starts a two-digit escape, and none of them stands for a control character.
fn valid_escapes(raw: &str) -> bool {
    raw.split('%').skip(1).all(|after| {
        after
            .get(..2)
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .is_some_and(|byte| !byte.is_ascii_control())
    })
}

fn check_host(host: &str) -> Result<(), SourceUrlError> {
    if host.contains('@') {
        return Err(SourceUrlError::Credentials);
    }
    if host.starts_with('[') {
        return Err(SourceUrlError::NotAWebsite);
    }
    if host.contains(':') {
        return Err(SourceUrlError::Port);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let valid_label = |label: &&str| {
        (1..=63).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    if host.len() > 253 || !labels.iter().all(valid_label) {
        return Err(SourceUrlError::BadHost);
    }
    if labels.iter().any(|label| label.starts_with("xn--")) {
        return Err(SourceUrlError::Lookalike);
    }
    // Browsers read a host whose last part is a number (also `0x7f`) as an IP address.
    let last = labels[labels.len() - 1];
    if labels.len() < 2
        || LOCAL_SUFFIXES.contains(&last)
        || !last.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return Err(SourceUrlError::NotAWebsite);
    }
    Ok(())
}

/// Reads an optional address from a file, treating a refused one as absent so that it can never
/// make the whole file unreadable.
pub(crate) fn lenient_url<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SourceUrl>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_str().and_then(|raw| SourceUrl::parse(raw).ok()))
}

/// Reads a `mod_id -> address` map from a file, leaving out refused entries.
pub(crate) fn lenient_links<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, SourceUrl>, D::Error> {
    Ok(check_links(&serde_json::Value::deserialize(d)?).0)
}

/// A link that was left out while reading a share code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedLink {
    /// Mod the link was for, or `None` when the code did not name a valid one.
    pub mod_id: Option<String>,
    /// Why it was left out, written for players.
    pub reason: String,
}

/// Splits an untrusted `mod_id -> address` object into usable links and left-out ones.
pub(crate) fn check_links(
    value: &serde_json::Value,
) -> (BTreeMap<String, SourceUrl>, Vec<DroppedLink>) {
    let mut links = BTreeMap::new();
    let mut dropped = Vec::new();
    let mut drop_link = |mod_id: Option<&String>, reason: String| {
        dropped.push(DroppedLink {
            mod_id: mod_id.cloned(),
            reason,
        });
    };
    match value {
        serde_json::Value::Null => {}
        serde_json::Value::Object(entries) => {
            for (mod_id, raw) in entries {
                if validate_mod_id(mod_id).is_err() {
                    drop_link(None, "it is not for a valid mod".to_owned());
                    continue;
                }
                match raw.as_str().map(SourceUrl::parse) {
                    Some(Ok(url)) => {
                        links.insert(mod_id.clone(), url);
                    }
                    Some(Err(err)) => drop_link(Some(mod_id), err.to_string()),
                    None => drop_link(Some(mod_id), SourceUrlError::NotHttps.to_string()),
                }
            }
        }
        _ => drop_link(None, "the list of links could not be read".to_owned()),
    }
    (links, dropped)
}

/// Sets or clears (`None`) the link in the install record of the mod in `mod_dir`.
///
/// Fails with [`InstallError::UnmanagedMod`] when there is no install record: creating one would
/// make this app treat a mod it did not install as its own.
pub fn set_source_url(mod_dir: &Path, url: Option<SourceUrl>) -> Result<(), InstallError> {
    let Some(mut marker) = read_install_marker(mod_dir) else {
        return Err(InstallError::UnmanagedMod {
            mod_id: mod_dir
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            path: mod_dir.to_path_buf(),
        });
    };
    marker.source_url = url;
    write_install_marker(mod_dir, &marker)
}

/// The links a share code for `loadout` would carry.
///
/// For an installed mod its install record decides, so a link the player changed or cleared after
/// saving the loadout is not shared in its old form. For other mods the loadout's own link is
/// used, so an imported loadout can be passed on.
#[must_use]
pub fn links_to_share(mods_dir: &Path, loadout: &Loadout) -> BTreeMap<String, SourceUrl> {
    loadout
        .pinned_versions
        .keys()
        .chain(loadout.source_links.keys())
        .filter(|mod_id| validate_mod_id(mod_id).is_ok())
        .filter_map(|mod_id| {
            let url = match read_install_marker(&mods_dir.join(mod_id)) {
                Some(marker) => marker.source_url,
                None => loadout.source_links.get(mod_id).cloned(),
            };
            Some((mod_id.clone(), url?))
        })
        .collect()
}

#[cfg(test)]
#[path = "source_link_tests.rs"]
mod tests;
