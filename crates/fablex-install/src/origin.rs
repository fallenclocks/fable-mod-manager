//! Which published file a mod was installed from.
//!
//! [`SourceUrl`] is a page for the player to read and to share. A [`ModOrigin`] names the exact
//! file, so the app can look for a newer one. It is written only for files the app downloaded
//! itself. The fingerprint of that file is [`InstallMarker::sha256`](crate::InstallMarker::sha256).

use serde::{Deserialize, Deserializer, Serialize};

use crate::source_link::SourceUrl;

/// Longest accepted name in an origin, in bytes.
const MAX_NAME_BYTES: usize = 200;

/// A file on Nexus Mods or in a GitHub release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ModOrigin {
    /// A file of a mod page on Nexus Mods.
    Nexus {
        /// The game as it is written in Nexus addresses.
        game: String,
        /// Number of the mod page.
        mod_id: u64,
        /// Number of the file.
        file_id: u64,
        /// The version the author gave the file.
        #[serde(default)]
        version: String,
    },
    /// A file attached to a GitHub release.
    Github {
        /// Account the repository belongs to.
        owner: String,
        /// Name of the repository.
        repo: String,
        /// Tag of the release.
        tag: String,
        /// Name of the file.
        asset: String,
    },
}

fn name(raw: &str, more: &[u8]) -> bool {
    (1..=MAX_NAME_BYTES).contains(&raw.len())
        && raw.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b))
}

/// Whether `raw` can be a game in a Nexus address, such as `skyrimspecialedition`.
#[must_use]
pub fn is_nexus_game(raw: &str) -> bool {
    raw.len() <= 64
        && name(raw, b"_-")
        && !raw.bytes().any(|b| b.is_ascii_uppercase())
}

/// Whether `raw` can be the name of a GitHub account or repository.
#[must_use]
pub fn is_github_name(raw: &str) -> bool {
    raw.len() <= 100 && name(raw, b"_-.") && raw.bytes().any(|b| b != b'.')
}

/// Text that is only shown or compared: no control characters, not too long.
fn plain(raw: &str) -> bool {
    raw.len() <= MAX_NAME_BYTES && !raw.chars().any(char::is_control)
}

impl ModOrigin {
    /// Whether every part has the form it has on the site. Records can come from anywhere, such as
    /// a backup of another PC.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Nexus { game, mod_id, file_id, version } => {
                is_nexus_game(game) && *mod_id > 0 && *file_id > 0 && plain(version)
            }
            Self::Github { owner, repo, tag, asset } => {
                is_github_name(owner)
                    && is_github_name(repo)
                    && [tag, asset].iter().all(|t| !t.is_empty() && plain(t))
            }
        }
    }

    /// The page to read about the mod.
    #[must_use]
    pub fn page(&self) -> Option<SourceUrl> {
        if !self.is_valid() {
            return None;
        }
        let url = match self {
            Self::Nexus { game, mod_id, .. } => format!("https://www.nexusmods.com/{game}/mods/{mod_id}"),
            Self::Github { owner, repo, .. } => format!("https://github.com/{owner}/{repo}/releases"),
        };
        SourceUrl::parse(&url).ok()
    }
}

/// Reads an origin that may be broken or of a kind this version does not know.
pub(crate) fn lenient_origin<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ModOrigin>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok().filter(ModOrigin::is_valid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{read_install_marker, set_source_url, write_install_marker, InstallMarker};

    fn nexus(game: &str, mod_id: u64) -> ModOrigin {
        ModOrigin::Nexus { game: game.to_owned(), mod_id, file_id: 7, version: "1.0".to_owned() }
    }

    fn github(owner: &str, repo: &str) -> ModOrigin {
        ModOrigin::Github {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            tag: "v1".to_owned(),
            asset: "a mod.zip".to_owned(),
        }
    }

    #[test]
    fn an_origin_names_its_page_only_when_every_part_is_sound() {
        let page = |o: ModOrigin| o.page().map(|u| u.to_string());
        assert_eq!(page(nexus("fable", 12)).unwrap(), "https://www.nexusmods.com/fable/mods/12");
        assert_eq!(page(github("me", "my.mod")).unwrap(), "https://github.com/me/my.mod/releases");
        for bad in [
            nexus("fable", 0),
            nexus("", 1),
            nexus("Fable", 1),
            nexus("a/../b", 1),
            nexus("a?b", 1),
            github("me", ".."),
            github("me/x", "y"),
            github("", "y"),
        ] {
            assert!(!bad.is_valid() && page(bad.clone()).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_record_keeps_an_origin_and_ignores_a_broken_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut marker = InstallMarker::new("mod_a", "a.zip", "ab");
        marker.origin = Some(nexus("fable", 12));
        write_install_marker(dir.path(), &marker).unwrap();
        // Editing the link leaves the rest alone.
        set_source_url(dir.path(), SourceUrl::parse("https://example.com/x").ok()).unwrap();
        assert_eq!(read_install_marker(dir.path()).unwrap().origin, marker.origin);

        let file = dir.path().join(crate::INSTALL_MARKER_FILE);
        for origin in [
            r#"{"type":"nexus","game":"../x","mod_id":1,"file_id":2}"#,
            r#"{"type":"someday"}"#,
            r#"{"type":"nexus","game":"fable","mod_id":-1,"file_id":2}"#,
            "3",
            "null",
        ] {
            let text = format!(
                r#"{{"schema_version":1,"mod_id":"mod_a","archive_name":"a.zip","sha256":"ab","installed_unix_secs":1,"fablex_version":"0","origin":{origin}}}"#
            );
            std::fs::write(&file, text).unwrap();
            assert_eq!(read_install_marker(dir.path()).expect(origin).origin, None);
        }
    }
}
