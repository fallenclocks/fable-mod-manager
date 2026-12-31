//! Which unpacked files an installer copies where.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use fablex_sdk::validate_mod_id;

use super::config::FileRule;
use crate::archive::{is_ignored_metadata_dir, ArchiveLimits};
use crate::{InstallError, UnpackProgress};

/// Manifests that are read to find out which mods an archive may install.
const MANIFESTS_READ: usize = 32;
const MAX_MANIFEST_BYTES: u64 = 128 * 1024;

#[derive(Debug)]
pub(super) struct Entry {
    segments: Vec<String>,
    path: PathBuf,
    bytes: u64,
}

/// Every file of the archive, by its path in lowercase.
#[derive(Debug)]
pub(super) struct Unpacked {
    files: BTreeMap<String, Entry>,
}

/// A file and its place below `FableExtMods`.
#[derive(Debug)]
pub(super) struct PickedFile {
    from: PathBuf,
    to: Vec<String>,
}

impl PickedFile {
    pub(super) fn place(&self, root: &Path) -> PathBuf {
        self.to.iter().fold(root.to_path_buf(), |path, segment| path.join(segment))
    }
}

fn key(segments: &[String]) -> String {
    segments.join("/").to_lowercase()
}

impl Unpacked {
    pub(super) fn read(base: &Path) -> Result<Self, InstallError> {
        fn walk(
            dir: &Path,
            segments: &mut Vec<String>,
            files: &mut BTreeMap<String, Entry>,
        ) -> Result<(), InstallError> {
            for entry in fs::read_dir(dir).map_err(|e| InstallError::io(dir, e))? {
                let entry = entry.map_err(|e| InstallError::io(dir, e))?;
                let path = entry.path();
                let meta = entry.metadata().map_err(|e| InstallError::io(&path, e))?;
                segments.push(entry.file_name().to_string_lossy().into_owned());
                if meta.is_dir() {
                    walk(&path, segments, files)?;
                } else if meta.is_file() {
                    let entry = Entry { segments: segments.clone(), path, bytes: meta.len() };
                    files.insert(key(segments), entry);
                }
                segments.pop();
            }
            Ok(())
        }
        let mut files = BTreeMap::new();
        walk(base, &mut Vec::new(), &mut files)?;
        Ok(Self { files })
    }

    pub(super) fn file(&self, segments: &[String]) -> Option<PathBuf> {
        self.files.get(&key(segments)).map(|entry| entry.path.clone())
    }

    /// IDs of the mods in the archive, also of those only some options install.
    pub(super) fn mod_ids(&self) -> Vec<String> {
        let manifests = self.files.values().filter(|e| {
            e.bytes <= MAX_MANIFEST_BYTES
                && e.segments.last().is_some_and(|n| n.eq_ignore_ascii_case("manifest.json"))
        });
        let mut ids: Vec<String> = manifests
            .take(MANIFESTS_READ)
            .filter_map(|e| {
                let json: serde_json::Value = serde_json::from_slice(&fs::read(&e.path).ok()?).ok()?;
                Some(json.get("mod_id")?.as_str()?.to_owned())
            })
            .filter(|id| validate_mod_id(id).is_ok())
            .collect();
        ids.dedup();
        ids
    }

    /// Everything below a folder, with the path from there.
    pub(super) fn below(&self, folder: &[String]) -> impl Iterator<Item = (&Entry, &[String])> {
        let prefix = if folder.is_empty() { String::new() } else { format!("{}/", key(folder)) };
        let depth = folder.len();
        self.files
            .range(prefix.clone()..)
            .take_while(move |(path, _)| path.starts_with(&prefix))
            .map(move |(_, entry)| (entry, &entry.segments[depth..]))
            // The installer itself is no part of the mod.
            .filter(move |(_, rest)| {
                depth > 0 || rest.len() < 2 || !is_ignored_metadata_dir(&rest[0])
            })
    }

    /// Follows `rules` in their order. The result obeys the same limits as an archive, because a
    /// short installer can copy a big folder many times.
    pub(super) fn pick(
        &self,
        rules: &[&FileRule],
        limits: &ArchiveLimits,
    ) -> Result<Vec<PickedFile>, String> {
        let mut places: BTreeMap<String, (Vec<String>, &Entry)> = BTreeMap::new();
        let mut copies = 0_usize;
        for rule in rules {
            let mut add = |entry, to: Vec<String>| {
                copies += 1;
                places.insert(key(&to), (to, entry));
                if places.len() > limits.max_entries || copies > limits.max_entries.saturating_mul(10) {
                    return Err("they copy too many files".to_owned());
                }
                Ok(())
            };
            let name = || rule.source.join("/");
            if !rule.is_folder {
                let entry = self.files.get(&key(&rule.source));
                let entry = entry.ok_or_else(|| format!("the file '{}' is missing", name()))?;
                add(entry, rule.destination.clone())?;
                continue;
            }
            let mut found = false;
            for (entry, rest) in self.below(&rule.source) {
                found = true;
                add(entry, [rule.destination.as_slice(), rest].concat())?;
            }
            if !found {
                return Err(format!("the folder '{}' is missing or empty", name()));
            }
        }
        let bytes = places.values().fold(0_u64, |sum, (_, e)| sum.saturating_add(e.bytes));
        if bytes > limits.max_unpacked_bytes {
            return Err("the picked files are too big together".to_owned());
        }

        // Windows takes `Scripts` and `scripts` for one folder, so the first spelling is used.
        let mut folders: HashMap<String, String> = HashMap::new();
        let mut picked = Vec::with_capacity(places.len());
        for (mut to, entry) in places.values().map(|(to, entry)| (to.clone(), entry)) {
            for depth in 1..to.len() {
                let folder = key(&to[..depth]);
                if places.contains_key(&folder) {
                    return Err(format!("'{folder}' would be a file and a folder"));
                }
                let spelled = folders.entry(folder).or_insert_with(|| to[depth - 1].clone());
                to[depth - 1].clone_from(spelled);
            }
            picked.push(PickedFile { from: entry.path.clone(), to });
        }
        Ok(picked)
    }
}

/// Puts the files into `root`. The first copy of a file is a second name for the unpacked one, which
/// takes no time or room.
pub(super) fn put_together(
    files: &[PickedFile],
    root: &Path,
    progress: &UnpackProgress,
) -> Result<(), InstallError> {
    fs::create_dir_all(root).map_err(|e| InstallError::io(root, e))?;
    progress.set_total(files.len() as u64);
    let mut linked = std::collections::HashSet::new();
    for file in files {
        progress.check()?;
        let to = file.place(root);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
        }
        // Not twice: two names for one file would change together later.
        if !linked.insert(&file.from) || fs::hard_link(&file.from, &to).is_err() {
            fs::copy(&file.from, &to).map_err(|e| InstallError::io(&to, e))?;
        }
        progress.add(1);
    }
    Ok(())
}
