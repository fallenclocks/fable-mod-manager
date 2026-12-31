//! Looking for new game support data after a Fable update.
//!
//! FableExt finds the game's code with a table (`fablex-ids.json`). It ships one, and publishes a
//! newer one as a GitHub release of its own (`ids-v<n>`) when the game is updated before the next
//! FableExt version is ready. This module finds that release, downloads the table to a temporary
//! folder and checks it. [`fablex_install`] puts it in place, as for a table the player has.
//!
//! Like [`crate::fableext_setup`], this has no network code of its own and only runs when asked.

use std::fs;
use std::path::Path;

use fablex_addrlib::{
    configured_trusted_keys, select_installed_table, verify_table_signature, IdTable,
    SignatureStatus, ID_TABLE_FILE,
};

use crate::fableext_setup::{parse_sums, CancelFlag, FableExtBackend, TempFolder, FABLEEXT_REPO};
use crate::update_shield::find_game_exe;
use crate::updater::{is_trusted_github_url, sha256_file_hex};

/// Largest table accepted. It is a list of names and numbers.
pub const MAX_TABLE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 4 * 1024;
const SIGNATURE_FILE: &str = "fablex-ids.json.sig";
const SUMS_FILE: &str = "SHA256SUMS.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Asset {
    url: String,
    size: u64,
}

/// A published table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportRelease {
    /// Its number. A higher one knows every game version a lower one does.
    pub version: u32,
    table: Asset,
    signature: Option<Asset>,
    checksums_url: Option<String>,
}

/// Reads GitHub's release list. Everything that is not a finished table release is left out.
pub fn parse_support_releases(json: &str) -> Result<Vec<SupportRelease>, String> {
    let raw: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("GitHub sent an unreadable answer: {e}"))?;
    let list = raw
        .as_array()
        .ok_or_else(|| "GitHub sent an unexpected answer.".to_owned())?;
    Ok(list.iter().filter_map(parse_release).collect())
}

fn parse_release(raw: &serde_json::Value) -> Option<SupportRelease> {
    let is = |key: &str| raw[key].as_bool().unwrap_or(false);
    if is("draft") || is("prerelease") {
        return None;
    }
    let tag = raw["tag_name"].as_str()?;
    let version: u32 = tag.strip_prefix("ids-v")?.parse().ok()?;
    if tag != format!("ids-v{version}") {
        return None;
    }
    let asset = |name: &str| {
        let asset = raw["assets"]
            .as_array()?
            .iter()
            .find(|a| a["name"].as_str() == Some(name))?;
        let url = asset["browser_download_url"].as_str()?;
        let expected = format!("https://github.com/{FABLEEXT_REPO}/releases/download/{tag}/{name}");
        (is_trusted_github_url(url) && url.eq_ignore_ascii_case(&expected)).then(|| Asset {
            url: url.to_owned(),
            size: asset["size"].as_u64().unwrap_or(0),
        })
    };
    let table = asset(ID_TABLE_FILE)?;
    if table.size == 0 || table.size > MAX_TABLE_BYTES {
        return None;
    }
    Some(SupportRelease {
        version,
        table,
        signature: asset(SIGNATURE_FILE),
        checksums_url: asset(SUMS_FILE).map(|a| a.url),
    })
}

/// The table FableExt uses now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstalledSupport {
    /// Its number.
    pub version: u32,
    /// Whether it lists the player's `Fable.exe`.
    pub knows_game: bool,
}

/// Reads the table FableExt uses from `mods_dir`. `exe_sha256` is the hash of the game's program.
#[must_use]
pub fn installed_support(mods_dir: &Path, exe_sha256: Option<&str>) -> Option<InstalledSupport> {
    let selection = select_installed_table(&mods_dir.join("_bin"));
    let (table, ..) = selection.table()?;
    Some(InstalledSupport {
        version: table.table_version,
        knows_game: knows(table, exe_sha256),
    })
}

fn knows(table: &IdTable, exe_sha256: Option<&str>) -> bool {
    exe_sha256.is_some_and(|sha| table.builds.contains_key(&sha.to_ascii_lowercase()))
}

/// A checked table in a temporary folder, which is deleted with this.
#[derive(Debug)]
pub struct SupportDownload {
    folder: TempFolder,
    /// Its number.
    pub version: u32,
    /// Whether it lists the player's `Fable.exe`.
    pub knows_game: bool,
    /// Where it came from.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
}

impl SupportDownload {
    /// The folder to install from.
    #[must_use]
    pub fn folder(&self) -> &Path {
        self.folder.path()
    }
}

/// What a look at GitHub found.
#[derive(Debug)]
pub struct SupportCheck {
    /// What the player has.
    pub installed: Option<InstalledSupport>,
    /// Something newer, ready to install.
    pub newer: Option<SupportDownload>,
}

/// Looks for a table that is newer than the installed one, then downloads and checks it. Nothing
/// in the game folder is changed.
pub fn check(
    backend: &dyn FableExtBackend,
    game_dir: &Path,
    mods_dir: &Path,
    cancel: &CancelFlag,
) -> Result<SupportCheck, String> {
    let newest = parse_support_releases(&backend.releases_json(cancel)?)?
        .into_iter()
        .max_by_key(|r| r.version);
    cancel.check()?;
    let exe = match find_game_exe(game_dir) {
        Some((name, path)) => Some(
            sha256_file_hex(&path).map_err(|e| format!("Could not read {name}: {e}"))?,
        ),
        None => None,
    };
    cancel.check()?;
    let installed = installed_support(mods_dir, exe.as_deref());
    let newer = match newest {
        Some(release) if installed.is_none_or(|i| release.version > i.version) => {
            Some(download(backend, &release, exe.as_deref(), cancel)?)
        }
        _ => None,
    };
    Ok(SupportCheck { installed, newer })
}

fn download(
    backend: &dyn FableExtBackend,
    release: &SupportRelease,
    exe_sha256: Option<&str>,
    cancel: &CancelFlag,
) -> Result<SupportDownload, String> {
    let version = release.version;
    let missing = || {
        format!("Game support data v{version} has no published checksum, so it cannot be checked and will not be installed.")
    };
    // The checksums come first: without them there is no point in downloading.
    let url = release.checksums_url.as_deref().ok_or_else(missing)?;
    let sums = parse_sums(&backend.checksums(url, cancel)?)?;
    cancel.check()?;

    let folder = TempFolder::create()?;
    let fetch = |name: &str, asset: &Asset| {
        let expected = sums.get(name).ok_or_else(missing)?;
        let path = folder.path().join(name);
        backend.download(&asset.url, asset.size, &path, cancel)?;
        cancel.check()?;
        let actual =
            sha256_file_hex(&path).map_err(|e| format!("Could not read the download: {e}"))?;
        if &actual != expected {
            return Err("The download does not match the checksum published on GitHub. It may be damaged or tampered with. Nothing was installed.".to_owned());
        }
        Ok(path)
    };
    let path = fetch(ID_TABLE_FILE, &release.table)?;
    if let Some(signature) = &release.signature {
        if signature.size == 0 || signature.size > MAX_SIGNATURE_BYTES {
            return Err("The signature of the download is not usable. Nothing was installed.".to_owned());
        }
        fetch(SIGNATURE_FILE, signature)?;
    }
    if let SignatureStatus::Invalid(why) = verify_table_signature(&path, &configured_trusted_keys()) {
        return Err(format!(
            "The download is not signed by FableExt's makers. Nothing was installed. ({why})"
        ));
    }

    let text = fs::read_to_string(&path).map_err(|e| format!("Could not read the download: {e}"))?;
    // Read like FableExt does: it leaves out what only a later version understands.
    let (table, _) = IdTable::from_json_tolerant(&text).map_err(|e| {
        let why = e.to_string();
        if why.contains("needs a newer FableExt") {
            format!("Game support data v{version} needs a newer FableExt. Update FableExt instead.")
        } else {
            format!("Game support data v{version} could not be read: {why}")
        }
    })?;
    if table.table_version != version {
        return Err(format!(
            "The download says it is v{}, not v{version}. Nothing was installed.",
            table.table_version
        ));
    }
    Ok(SupportDownload {
        knows_game: knows(&table, exe_sha256),
        folder,
        version,
        url: release.table.url.clone(),
        size: release.table.size,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use tempfile::TempDir;

    use super::*;

    /// A table that knows the game programs `exes`.
    pub(crate) fn table(version: u32, exes: &[&[u8]]) -> String {
        let builds: serde_json::Map<String, serde_json::Value> = exes
            .iter()
            .map(|exe| {
                let mut hash = crate::updater::Sha256::new();
                hash.update(exe);
                (hash.finalize_hex(), serde_json::json!({"exe_version": "1.0", "offsets": {}}))
            })
            .collect();
        serde_json::json!({
            "format": 1, "game": "fable", "table_version": version, "ids": {}, "builds": builds
        })
        .to_string()
    }

    fn sha(text: &str) -> String {
        let mut hash = crate::updater::Sha256::new();
        hash.update(text.as_bytes());
        hash.finalize_hex()
    }

    /// Serves one table release and notes what was asked for.
    pub(crate) struct FakeTables {
        pub(crate) version: u32,
        pub(crate) table: String,
        pub(crate) signature: Option<String>,
        pub(crate) sums: String,
        pub(crate) calls: Mutex<Vec<&'static str>>,
    }

    impl FakeTables {
        pub(crate) fn new(version: u32, table: String) -> Self {
            Self {
                version,
                sums: format!("{}  fablex-ids.json\n", sha(&table)),
                table,
                signature: None,
                calls: Mutex::default(),
            }
        }

        fn json(&self) -> String {
            let tag = format!("ids-v{}", self.version);
            let asset = |name: &str, size: usize| {
                serde_json::json!({"name": name, "size": size, "browser_download_url":
                    format!("https://github.com/{FABLEEXT_REPO}/releases/download/{tag}/{name}")})
            };
            let mut assets = vec![asset(ID_TABLE_FILE, self.table.len()), asset(SUMS_FILE, 9)];
            if let Some(sig) = &self.signature {
                assets.push(asset(SIGNATURE_FILE, sig.len()));
            }
            serde_json::json!([
                {"tag_name": "selftest-latest", "prerelease": true, "assets": []},
                {"tag_name": "v0.1.0-alpha.2", "prerelease": true, "assets": []},
                {"tag_name": tag, "prerelease": false, "draft": false, "assets": assets},
            ])
            .to_string()
        }
    }

    impl FableExtBackend for FakeTables {
        fn releases_json(&self, _: &CancelFlag) -> Result<String, String> {
            self.calls.lock().unwrap().push("list");
            Ok(self.json())
        }
        fn checksums(&self, _: &str, _: &CancelFlag) -> Result<String, String> {
            self.calls.lock().unwrap().push("sums");
            Ok(self.sums.clone())
        }
        fn download(&self, url: &str, _: u64, dest: &Path, _: &CancelFlag) -> Result<(), String> {
            self.calls.lock().unwrap().push("download");
            let text = if url.ends_with(".sig") {
                self.signature.as_ref().unwrap()
            } else {
                &self.table
            };
            fs::write(dest, text).map_err(|e| e.to_string())
        }
    }

    fn game(installed: Option<u32>) -> TempDir {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Fable.exe"), b"patched").unwrap();
        let bin = tmp.path().join("FableExtMods/_bin");
        fs::create_dir_all(&bin).unwrap();
        if let Some(version) = installed {
            fs::write(bin.join("fablex-ids.bundled.json"), table(version, &[b"old"])).unwrap();
        }
        tmp
    }

    fn look(backend: &FakeTables, game: &TempDir) -> Result<SupportCheck, String> {
        let mods = game.path().join("FableExtMods");
        check(backend, game.path(), &mods, &CancelFlag::default())
    }

    #[test]
    fn only_finished_table_releases_with_their_own_addresses_count() {
        let good = FakeTables::new(7, table(7, &[])).json();
        assert_eq!(parse_support_releases(&good).unwrap().len(), 1);
        for (from, to) in [
            ("ids-v7\"", "ids-v07\""),
            ("ids-v7\"", "ids-v7-test\""),
            ("ids-v7\"", "ids-v+7\""),
            ("\"draft\":false", "\"draft\":true"),
            ("\"prerelease\":false", "\"prerelease\":true"),
            ("ids-v7/fablex-ids.json", "ids-v6/fablex-ids.json"),
            ("https://github.com/", "https://evil.example/"),
        ] {
            let changed = good.replace(from, to);
            assert_ne!(changed, good, "{from}");
            assert!(parse_support_releases(&changed).unwrap().is_empty(), "{to}");
        }
        assert!(parse_support_releases("{}").is_err());
    }

    #[test]
    fn a_newer_table_is_downloaded_checked_and_compared_with_the_game() {
        let game = game(Some(3));
        let backend = FakeTables::new(4, table(4, &[b"old", b"patched"]));
        let found = look(&backend, &game).unwrap();
        assert_eq!(found.installed, Some(InstalledSupport { version: 3, knows_game: false }));
        let newer = found.newer.unwrap();
        assert_eq!((newer.version, newer.knows_game), (4, true));
        assert!(newer.folder().join("fablex-ids.json").is_file());
        assert!(!game.path().join("FableExtMods/_bin/fablex-ids.json").exists());
        let folder = newer.folder().to_path_buf();
        drop(newer);
        assert!(!folder.exists());
    }

    #[test]
    fn nothing_is_downloaded_when_the_installed_table_is_as_new() {
        for installed in [4, 5] {
            let backend = FakeTables::new(4, table(4, &[]));
            let found = look(&backend, &game(Some(installed))).unwrap();
            assert!(found.newer.is_none());
            assert_eq!(*backend.calls.lock().unwrap(), ["list"]);
        }
    }

    #[test]
    fn a_download_that_is_not_what_was_published_is_refused() {
        let refused = |change: fn(&mut FakeTables)| {
            let mut backend = FakeTables::new(4, table(4, &[]));
            change(&mut backend);
            look(&backend, &game(None)).unwrap_err()
        };
        let err = refused(|b| b.sums = format!("{}  fablex-ids.json\n", "0".repeat(64)));
        assert!(err.contains("does not match the checksum"), "{err}");
        let err = refused(|b| b.sums = String::new());
        assert!(err.contains("no published checksum"), "{err}");
        let err = refused(|b| *b = FakeTables { version: 4, ..FakeTables::new(5, table(5, &[])) });
        assert!(err.contains("says it is v5, not v4"), "{err}");
        let err = refused(|b| *b = FakeTables::new(4, "{}".to_owned()));
        assert!(err.contains("could not be read"), "{err}");
        let err = refused(|b| {
            let newer = table(4, &[]).replacen('{', r#"{"min_reader":99,"#, 1);
            *b = FakeTables::new(4, newer);
        });
        assert!(err.contains("Update FableExt instead"), "{err}");
        let err = refused(|b| {
            b.signature = Some("not a signature".to_owned());
            b.sums.push_str(&format!("{}  fablex-ids.json.sig\n", sha("not a signature")));
        });
        assert!(err.contains("not signed"), "{err}");
    }

    #[test]
    fn a_table_with_parts_from_a_later_fableext_is_accepted() {
        let later = table(4, &[]).replacen('{', r#"{"from_later":[1],"#, 1);
        let found = look(&FakeTables::new(4, later), &game(None)).unwrap();
        assert_eq!(found.newer.unwrap().version, 4);
    }

    #[test]
    fn a_cancelled_look_stops() {
        let cancel = CancelFlag::default();
        cancel.cancel();
        let game = game(None);
        let backend = FakeTables::new(4, table(4, &[]));
        assert!(check(&backend, game.path(), game.path(), &cancel).is_err());
        assert_eq!(*backend.calls.lock().unwrap(), ["list"]);
    }
}
