//! Whether a newer version of an installed mod was published where it came from.

use std::collections::BTreeSet;

use fablex_install::{ModOrigin, SourceUrl};

use super::download::Source;
use super::github::{find_release, GithubError, GithubLink, GithubRelease};
use super::nexus::{shown, ModFiles, Nexus, NexusError, NexusFile};
use super::nxm::NxmFile;
use super::web::Web;
use super::nexus::Limits;
use crate::fableext_setup::CancelFlag;
use crate::updater::Version;

/// How to get a newer version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Get {
    Download(Source),
    /// Only the site can start the download.
    Page(SourceUrl),
}

/// A newer version of a mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewVersion {
    pub(crate) version: String,
    /// What changed, as plain text.
    pub(crate) changes: Vec<String>,
    pub(crate) get: Get,
}

const MOST_CHANGES: usize = 40;

fn changes<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    lines.map(|l| shown(l, 400)).filter(|l| !l.is_empty()).take(MOST_CHANGES).collect()
}

/// The file that takes the place of `file_id`, as the author linked them.
fn successor(all: &ModFiles, file_id: u64) -> Option<&NexusFile> {
    let find = |id: u64| all.files.iter().find(|f| f.file_id == id);
    let (mut at, mut seen) = (file_id, BTreeSet::from([file_id]));
    let mut best = None;
    while let Some(next) = all.file_updates.iter().find(|u| u.old_file_id == at).map(|u| u.new_file_id) {
        if !seen.insert(next) {
            break;
        }
        at = next;
        best = find(at).filter(|f| !f.is_retired()).or(best);
    }
    if best.is_some() {
        return best;
    }
    // Not linked. When the installed file was put away and there is one main file, it is that.
    let old = find(file_id)?;
    let mut main = all.files.iter().filter(|f| f.category_id == Some(NexusFile::MAIN));
    let (only, None) = (main.next()?, main.next()) else {
        return None;
    };
    (old.is_retired() && only.uploaded_timestamp > old.uploaded_timestamp).then_some(only)
}

/// Looks for a newer file of a mod from Nexus Mods.
pub(crate) fn on_nexus(
    nexus: &Nexus<'_>,
    game: &str,
    mod_id: u64,
    file_id: u64,
    premium: bool,
) -> Result<Option<NewVersion>, NexusError> {
    let all = nexus.files(game, mod_id)?;
    let Some(new) = successor(&all, file_id) else {
        return Ok(None);
    };
    let version = shown(new.version.as_deref().unwrap_or("newer"), 40);
    let logs = nexus.changelogs(game, mod_id)?;
    let changes = logs
        .get(new.version.as_deref().unwrap_or_default())
        .map(|l| changes(l.iter().flat_map(|e| e.lines())))
        .unwrap_or_default();
    let source =
        Source::Nexus(NxmFile { game: game.to_owned(), mod_id, file_id: new.file_id, pass: None });
    let get = match source.page() {
        Some(page) if !premium => Get::Page(page),
        _ => Get::Download(source),
    };
    Ok(Some(NewVersion { version, changes, get }))
}

/// Whether the release `new` comes after what is installed.
fn is_newer(new: &str, installed: &str, was_a_tag: bool) -> bool {
    match (Version::parse(new), Version::parse(installed)) {
        (Some(new), Some(old)) => new.is_newer_than(&old),
        // The latest release is another one than the one that was installed.
        _ => was_a_tag && new != installed,
    }
}

/// Looks for a newer release on GitHub. `installed` is its tag, or the version of the mod.
pub(crate) fn on_github(
    web: &dyn Web,
    limits: &Limits,
    link: &GithubLink,
    installed: &str,
    cancel: &CancelFlag,
) -> Result<Option<NewVersion>, GithubError> {
    let GithubRelease { tag, notes, files } =
        find_release(web, limits, &link.owner, &link.repo, None, cancel)?;
    let was_a_tag = link.tag.is_some();
    if !is_newer(&tag, installed, was_a_tag) || files.is_empty() {
        return Ok(None);
    }
    let asset = link.asset.clone().filter(|a| files.iter().any(|f| f.name == *a));
    Ok(Some(NewVersion {
        version: shown(&tag, 40),
        changes: changes(notes.lines()),
        get: Get::Download(Source::Github(GithubLink { tag: Some(tag), asset, ..link.clone() })),
    }))
}

/// The place on GitHub to look at, and the installed version there.
pub(crate) fn github_place(
    origin: Option<&ModOrigin>,
    link: Option<&SourceUrl>,
    version: &str,
) -> Option<(GithubLink, String)> {
    if let Some(ModOrigin::Github { owner, repo, tag, asset }) = origin {
        let link = GithubLink {
            owner: owner.clone(),
            repo: repo.clone(),
            tag: Some(tag.clone()),
            asset: Some(asset.clone()),
        };
        return Some((link, tag.clone()));
    }
    if origin.is_some() {
        return None;
    }
    let link = GithubLink::parse(link?)?;
    // The link says where the mod is from, but not which release is installed.
    Some((GithubLink { tag: None, asset: None, ..link }, version.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::nexus::FileUpdate;

    fn files(list: &[(u64, u64)], links: &[(u64, u64)]) -> ModFiles {
        let text = |(id, category): &(u64, u64)| {
            serde_json::json!({"file_id": id, "category_id": category, "uploaded_timestamp": id})
        };
        ModFiles {
            files: list.iter().map(|f| serde_json::from_value(text(f)).unwrap()).collect(),
            file_updates: links.iter().map(|&(old_file_id, new_file_id)| FileUpdate { old_file_id, new_file_id }).collect(),
        }
    }

    #[test]
    fn the_newest_file_in_the_chain_of_the_author_is_found() {
        let next = |all: &ModFiles, id| successor(all, id).map(|f| f.file_id);
        let chain = files(&[(1, 4), (2, 4), (3, 1), (9, 1)], &[(1, 2), (2, 3)]);
        assert_eq!((next(&chain, 1), next(&chain, 2), next(&chain, 3)), (Some(3), Some(3), None));
        // Without a link: only when the old file was put away and there is no doubt.
        assert_eq!(next(&files(&[(1, 4), (2, 1)], &[]), 1), Some(2));
        assert_eq!(next(&files(&[(1, 1), (2, 3)], &[]), 1), None);
        assert_eq!(next(&files(&[(1, 4), (2, 1), (3, 1)], &[]), 1), None);
        assert_eq!(next(&files(&[(5, 4), (2, 1)], &[]), 5), None, "older");
        // Links in a circle, to itself, and to a file that is gone.
        assert_eq!(next(&files(&[(1, 1)], &[(1, 1)]), 1), None);
        assert_eq!(next(&files(&[(1, 4), (2, 4)], &[(1, 2), (2, 1)]), 1), None);
        assert_eq!(next(&files(&[(1, 1)], &[(1, 7)]), 1), None);
    }

    #[test]
    fn versions_are_compared_and_other_tags_only_when_the_old_one_is_known() {
        assert!(is_newer("v1.10.0", "1.9.0", false));
        assert!(!is_newer("v1.9.0", "1.9.0", false));
        assert!(!is_newer("v1.8.0", "v1.9.0", true));
        assert!(is_newer("summer", "spring", true));
        assert!(!is_newer("summer", "1.0.0", false));
        assert!(!is_newer("summer", "summer", true));
    }
}
