//! Opening a modpack that **Export modpack** made, on another PC.
//!
//! A pack comes from somebody else, so nothing in it is trusted: the file goes through every check
//! that mod archives go through, names and versions lose characters that could disguise them, links
//! must pass [`SourceUrl::parse`], and settings that are not valid TOML are left out.
//!
//! [`prepare_modpack`] only reads. [`commit_modpack`] installs the mods of the pack switched off
//! and saves the friend's setup as a new loadout, so the setup in use stays as it is until the
//! player applies that loadout.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use fablex_scene::{discover_mods_dir_with_options, Diagnostic, ManifestParseOptions, Severity};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::archive;
use crate::loadouts::{
    clean_text, free_loadout_name, loadout_filename, loadouts_dir, parse_loadout, without_links,
    write_loadout_to, DecodedShareCode,
};
use crate::{
    commit_install, is_game_running, load_mods_state, load_order_path, mods_state_path,
    read_install_marker, save_mods_state, solve_with, stage_mod, transaction, ArchiveLimits,
    CommitOptions, DroppedLink, InstallError, InstallOutcome, InstallPlan, InstalledModRecord,
    Loadout, PlannedModInstall, PlannedPayload, ProgramFiles, SourceUrl, StagingDirGuard,
    INSTALL_MARKER_FILE,
};

/// File in a pack that describes it.
pub const MODPACK_FILE: &str = "fmm-modpack.json";

/// Ending of the files that **Export modpack** makes.
pub const MODPACK_ENDING: &str = ".fmmpack.zip";

/// Version of the pack format this app writes, and the newest it can read.
pub const MODPACK_SCHEMA_VERSION: u64 = 1;

/// Largest description of a pack that is read. The settings of all mods are in it.
const MAX_DESCRIPTION_BYTES: u64 = 8 * 1024 * 1024;

/// Most mods a pack may name, so a hostile one cannot freeze the preview.
const MAX_PACK_MODS: usize = 2_000;

/// Largest settings text taken over for one mod.
const MAX_SETTINGS_BYTES: usize = 256 * 1024;

const MAX_NAME_CHARS: usize = 80;

/// How a mod of a pack relates to the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackModState {
    /// In the pack and not in the library: it is installed.
    New,
    /// The library has this version already.
    Same,
    /// The library has another version.
    OtherVersion {
        /// Version in the library, if it can be read.
        installed: Option<String>,
        /// Whether the pack holds its version and may put it in place of the installed one.
        can_replace: bool,
    },
    /// Neither in the pack nor in the library.
    Missing,
}

/// One mod of a pack.
#[derive(Debug, Clone)]
pub struct PackMod {
    /// Unique mod identifier.
    pub mod_id: String,
    /// Name to show. The ID when the pack gives none.
    pub name: String,
    /// Version the pack was made with.
    pub version: String,
    /// Where the pack's author got it. Never opened without the player's click.
    pub link: Option<SourceUrl>,
    /// How it relates to the library.
    pub state: PackModState,
    /// Program files in the pack's copy.
    pub program_files: ProgramFiles,
    /// `true` if FableExt loads a DLL of the pack's copy.
    pub has_native_files: bool,
}

/// A modpack that was read and checked and waits for the player's decision.
///
/// Dropping it deletes the unpacked files and changes nothing.
#[derive(Debug)]
pub struct ModpackPlan {
    /// Name of the pack.
    pub name: String,
    /// Every mod of the pack, by name.
    pub mods: Vec<PackMod>,
    /// Links that were refused.
    pub dropped_links: Vec<DroppedLink>,
    /// How many mods lose their settings because the pack's text for them is not usable.
    pub dropped_settings: usize,
    /// Problems the setup has once the loadout is applied, keeping installed versions.
    pub problems: Vec<Diagnostic>,
    /// The same when the pack's versions replace the installed ones.
    pub problems_when_replacing: Vec<Diagnostic>,
    loadout: Loadout,
    /// Holds the mods of [`PackModState::New`] and those that can be replaced.
    install: InstallPlan,
}

impl ModpackPlan {
    /// File or folder the pack was read from.
    #[must_use]
    pub fn source_path(&self) -> &Path {
        self.install.source_path()
    }

    /// The setup in the pack: which mods are off, their order and settings.
    #[must_use]
    pub const fn loadout(&self) -> &Loadout {
        &self.loadout
    }

    /// Mods in the given state, by name.
    pub fn in_state<'a>(
        &'a self,
        wanted: impl Fn(&PackModState) -> bool + 'a,
    ) -> impl Iterator<Item = &'a PackMod> {
        self.mods.iter().filter(move |m| wanted(&m.state))
    }
}

/// What [`commit_modpack`] did.
#[derive(Debug, Clone)]
pub struct AddedModpack {
    /// The new loadout, under the name it was saved as.
    pub loadout: Loadout,
    /// Name of the pack, when a loadout had it already and the new one got another.
    pub renamed_from: Option<String>,
    /// Mods that were installed or replaced.
    pub installed: Vec<InstalledModRecord>,
}

/// Whether `path` is a modpack rather than a mod. Damaged files count if they are named like one.
#[must_use]
pub fn is_modpack(path: &Path) -> bool {
    if path.is_dir() {
        return path.join(MODPACK_FILE).is_file();
    }
    path.file_name()
        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(MODPACK_ENDING))
        || File::open(path)
            .ok()
            .and_then(|file| ZipArchive::new(file).ok())
            .is_some_and(|zip| zip.index_for_name(MODPACK_FILE).is_some())
}

fn damaged(what: &str) -> InstallError {
    InstallError::InvalidModpack(format!(
        "This modpack can't be opened: {what}. Ask for the file again."
    ))
}

/// Unpacks a modpack into a temporary folder, checks everything in it and compares it with the
/// library. Changes neither mods nor settings.
pub fn prepare_modpack(
    mods_dir: &Path,
    source: &Path,
    limits: &ArchiveLimits,
) -> Result<ModpackPlan, InstallError> {
    if is_game_running(mods_dir) {
        return Err(InstallError::GameRunning);
    }
    let staging = StagingDirGuard::create(mods_dir)?;
    let staged = archive::stage_input(source, &staging.path().join("extract"), limits)
        .map_err(|err| match err {
            InstallError::UnsafeArchive { reason, .. } if reason.starts_with("could not open") => {
                damaged("the file is damaged or was not downloaded completely")
            }
            InstallError::UnsafeArchive { reason, .. } if reason.starts_with("failed decomp") => {
                damaged("the file is damaged or was not downloaded completely")
            }
            other => other,
        })?;
    let (decoded, dropped_settings) = read_description(&staged.extract_dir)?;
    let DecodedShareCode { mut loadout, dropped_links } = decoded;

    let ready_root = staging.path().join("ready");
    fs::create_dir_all(&ready_root).map_err(|e| InstallError::io(&ready_root, e))?;
    let mut bundled: BTreeMap<String, PlannedModInstall> = BTreeMap::new();
    for dir in bundled_folders(&staged.extract_dir)? {
        let folder = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut item = stage_mod(mods_dir, &dir, &ready_root, &staged).map_err(|err| match err {
            InstallError::Io { .. } => err,
            InstallError::DuplicateModId(_) => damaged("it holds the same mod twice"),
            _ => damaged(&format!("the mod in its folder '{}' is damaged", clean_text(&folder, 60))),
        })?;
        let id = item.manifest.mod_id.clone();
        
        if item.source_url.is_none() {
            item.source_url = loadout.source_links.get(&id).cloned();
        }
        // The copy in the pack decides, not what the list says about it.
        loadout.pinned_versions.insert(id.clone(), item.manifest.version.clone());
        loadout.mod_names.insert(id.clone(), clean_text(&item.manifest.name, MAX_NAME_CHARS));
        bundled.insert(id, item);
    }
    if loadout.pinned_versions.len() > MAX_PACK_MODS {
        return Err(damaged(&format!("it names more than {MAX_PACK_MODS} mods")));
    }

    // The pack also remembers switches and places of mods its author had removed.
    let known: BTreeSet<String> = loadout.pinned_versions.keys().cloned().collect();
    loadout.off.retain(|id| known.contains(id));
    loadout.load_order.retain(|id| known.contains(id));
    loadout.configs.retain(|id, _| known.contains(id));
    loadout.source_links.retain(|id, _| known.contains(id));
    loadout.mod_names.retain(|id, _| known.contains(id));

    let installed = installed_mods(mods_dir);
    let mut mods = Vec::with_capacity(known.len());
    let mut planned = Vec::new();
    for (id, version) in &loadout.pinned_versions {
        let copy = bundled.remove(id);
        let target = mods_dir.join(id);
        let here = installed.get(id);
        let state = if here.is_some_and(|m| m.version == *version) {
            PackModState::Same
        } else if here.is_some() || transaction::occupied(&target) {
            PackModState::OtherVersion {
                installed: here.map(|m| m.version.clone()),
                can_replace: copy.is_some()
                    && here.is_none_or(|m| m.dir.as_deref() == Some(target.as_path()))
                    && read_install_marker(&target).is_some(),
            }
        } else if copy.is_some() {
            PackModState::New
        } else {
            PackModState::Missing
        };
        mods.push(PackMod {
            mod_id: id.clone(),
            name: here
                .map(|m| m.name.clone())
                .or_else(|| loadout.mod_names.get(id).cloned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| id.clone()),
            version: version.clone(),
            link: loadout.source_links.get(id).cloned(),
            program_files: copy.as_ref().map(|c| c.program_files.clone()).unwrap_or_default(),
            has_native_files: copy.as_ref().is_some_and(|c| c.has_native_files),
            state: state.clone(),
        });
        let goes_in = matches!(
            state,
            PackModState::New | PackModState::OtherVersion { can_replace: true, .. }
        );
        planned.extend(copy.filter(|_| goes_in));
    }
    mods.sort_by_cached_key(|m| (m.name.to_lowercase(), m.mod_id.clone()));

    let off = off_with_pack(&loadout, installed.keys());
    let new_only: Vec<PlannedModInstall> =
        planned.iter().filter(|m| !m.already_installed).cloned().collect();
    let (order, problems) = solve_with(mods_dir, &new_only, &off);
    let problems_when_replacing = if new_only.len() == planned.len() {
        problems.clone()
    } else {
        solve_with(mods_dir, &planned, &off).1
    };
    if loadout.load_order.is_empty() && load_order_path(mods_dir).is_file() {
        // An order file that does not list a mod keeps it from loading.
        loadout.load_order = order.into_iter().filter(|id| known.contains(id)).collect();
    }

    let worth_telling = |list: Vec<Diagnostic>| {
        list.into_iter().filter(|d| d.severity != Severity::Info).collect()
    };
    Ok(ModpackPlan {
        name: loadout.name.clone(),
        mods,
        dropped_links,
        dropped_settings,
        problems: worth_telling(problems),
        problems_when_replacing: worth_telling(problems_when_replacing),
        loadout,
        install: InstallPlan::of_mods(mods_dir, source, staging, planned),
    })
}

/// Reads the pack's description. Also returns how many settings had to be left out.
fn read_description(dir: &Path) -> Result<(DecodedShareCode, usize), InstallError> {
    let path = dir.join(MODPACK_FILE);
    let size = fs::metadata(&path)
        .map_err(|_| damaged("the list of its mods is missing"))?
        .len();
    if size > MAX_DESCRIPTION_BYTES {
        return Err(damaged("the list of its mods is too large"));
    }
    let bytes = fs::read(&path).map_err(|e| InstallError::io(&path, e))?;
    let unreadable = || damaged("the list of its mods is damaged");
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
    let version = value.get("schema_version").and_then(serde_json::Value::as_u64);
    if version.ok_or_else(unreadable)? > MODPACK_SCHEMA_VERSION {
        return Err(InstallError::InvalidModpack(
            "This modpack was made with a newer version of Fable Mod Manager. Update the app, then open it again."
                .to_owned(),
        ));
    }
    let mut loadout = value.get("loadout").cloned().ok_or_else(unreadable)?;
    // An unusable name is no reason to refuse the whole pack.
    let fields = loadout.as_object_mut().ok_or_else(unreadable)?;
    let name = fields.get("name").and_then(|n| n.as_str()).unwrap_or_default();
    let name = match clean_text(name, MAX_NAME_CHARS) {
        blank if blank.is_empty() => "Modpack".to_owned(),
        name => name,
    };
    fields.insert("name".to_owned(), name.into());
    let raw = serde_json::to_vec(&loadout)?;
    let mut decoded = parse_loadout(&raw).map_err(|_| unreadable())?;
    let before = decoded.loadout.configs.len();
    decoded.loadout.configs.retain(|_, text| {
        text.len() <= MAX_SETTINGS_BYTES && toml::from_str::<toml::Table>(text).is_ok()
    });
    let dropped = before - decoded.loadout.configs.len();
    Ok((decoded, dropped))
}

/// Folders of the mods in an unpacked pack.
fn bundled_folders(extract_dir: &Path) -> Result<Vec<PathBuf>, InstallError> {
    let root = extract_dir.join("mods");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .map_err(|e| InstallError::io(&root, e))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    if dirs.len() > MAX_PACK_MODS {
        return Err(damaged(&format!("it holds more than {MAX_PACK_MODS} mods")));
    }
    Ok(dirs)
}

struct InstalledMod {
    name: String,
    version: String,
    dir: Option<PathBuf>,
}

fn installed_mods(mods_dir: &Path) -> BTreeMap<String, InstalledMod> {
    discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::runtime())
        .unwrap_or_default()
        .candidates
        .into_iter()
        .map(|c| {
            let found = InstalledMod {
                name: c.manifest.name,
                version: c.manifest.version,
                dir: c.mod_dir,
            };
            (c.manifest.mod_id, found)
        })
        .collect()
}

/// What is off in the friend's setup on this PC: their switched-off mods, and every mod they do
/// not have.
fn off_with_pack<'a>(
    loadout: &'a Loadout,
    installed: impl Iterator<Item = &'a String>,
) -> BTreeSet<String> {
    let others = installed.filter(|id| !loadout.pinned_versions.contains_key(*id));
    loadout.off.iter().chain(others).cloned().collect()
}

/// Installs the mods of the pack, switched off, and saves its setup as a new loadout.
///
/// `replace` puts the pack's versions in place of installed ones where
/// [`PackModState::OtherVersion`] allows it. Either everything happens or nothing: when a mod
/// cannot be placed, the others are taken out again and there is no new loadout.
pub fn commit_modpack(
    plan: ModpackPlan,
    replace: bool,
    options: CommitOptions,
) -> Result<AddedModpack, InstallError> {
    let ModpackPlan { mut loadout, mut install, .. } = plan;
    let mods_dir = install.mods_dir().to_path_buf();
    if is_game_running(&mods_dir) {
        return Err(InstallError::GameRunning);
    }
    let mut new_ids = Vec::new();
    if let PlannedPayload::Mods { mods, .. } = &mut install.payload {
        mods.retain(|m| replace || !m.already_installed);
        new_ids.extend(
            mods.iter()
                .filter(|m| !m.already_installed)
                .map(|m| m.manifest.mod_id.clone()),
        );
    }

    let installed = installed_mods(&mods_dir);
    loadout.off = off_with_pack(&loadout, installed.keys());
    let dir = loadouts_dir(&mods_dir);
    fs::create_dir_all(&dir).map_err(|e| InstallError::io(&dir, e))?;
    let free = free_loadout_name(&mods_dir, &loadout.name);
    let original = std::mem::replace(&mut loadout.name, free);
    let loadout_file = dir.join(loadout_filename(&loadout.name));

    let state_file = mods_state_path(&mods_dir);
    let switches_before = fs::read(&state_file).ok();
    let result = (|| {
        write_loadout_to(&loadout_file, &loadout)?;
        if !new_ids.is_empty() {
            // Off before they arrive, so the setup in use never changes.
            let (mut state, _) = load_mods_state(&mods_dir);
            state.off.extend(new_ids.iter().cloned());
            save_mods_state(&mods_dir, &state)?;
        }
        if matches!(&install.payload, PlannedPayload::Mods { mods, .. } if mods.is_empty()) {
            return Ok(Vec::new());
        }
        match commit_install(install, options)? {
            InstallOutcome::Mods(records) => Ok(records),
            InstallOutcome::IdTable { .. } => Ok(Vec::new()),
        }
    })();
    match result {
        Ok(installed) => Ok(AddedModpack {
            renamed_from: (original != loadout.name).then_some(original),
            loadout,
            installed,
        }),
        Err(err) => {
            let _ = fs::remove_file(&loadout_file);
            if !new_ids.is_empty() {
                let _ = match switches_before {
                    Some(bytes) => crate::state::atomic_write(&state_file, &bytes),
                    None => fs::remove_file(&state_file).map_err(|e| InstallError::io(&state_file, e)),
                };
            }
            Err(err)
        }
    }
}

/// Adds the whole folder of a mod to a pack.
///
/// Every file goes in whatever its size, in a way that passes the limits on opening the pack.
pub(crate) fn add_mod_folder(
    writer: &mut ZipWriter<File>,
    dir: &Path,
    prefix: &str,
    keep_links: bool,
) -> Result<(), InstallError> {
    /// Larger files are stored as they are. They are mostly textures, which hardly get smaller.
    const LARGEST_COMPRESSED: u64 = 24 * 1024 * 1024;
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| InstallError::io(dir, e))?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        let meta = fs::symlink_metadata(&path).map_err(|e| InstallError::io(&path, e))?;
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let entry = format!("{prefix}/{name}");
        if meta.is_dir() {
            add_mod_folder(writer, &path, &entry, keep_links)?;
        } else if meta.is_file() {
            let failed = |e: std::io::Error| InstallError::io(&path, e);
            let stored = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(meta.len() >= u64::from(u32::MAX));
            if meta.len() > LARGEST_COMPRESSED {
                writer.start_file(entry, stored).map_err(|e| failed(e.into()))?;
                let mut file = File::open(&path).map_err(failed)?;
                std::io::copy(&mut file, writer).map_err(failed)?;
                continue;
            }
            let mut bytes = fs::read(&path).map_err(failed)?;
            if name == INSTALL_MARKER_FILE && !keep_links {
                let Some(stripped) = without_links(&bytes) else {
                    continue;
                };
                bytes = stripped;
            }
            add_file(writer, &entry, &bytes).map_err(failed)?;
        }
    }
    Ok(())
}

/// Adds one file, compressed unless it gets so small that opening the pack would take it for an
/// attack.
pub(crate) fn add_file(
    writer: &mut ZipWriter<File>,
    entry: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    let limits = ArchiveLimits::default();
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = stored.compression_method(CompressionMethod::Deflated);
    if (bytes.len() as u64) < limits.ratio_min_bytes {
        writer.start_file(entry, deflated)?;
        return writer.write_all(bytes);
    }
    let mut one = ZipWriter::new(Cursor::new(Vec::new()));
    one.start_file(entry, deflated)?;
    one.write_all(bytes)?;
    let mut one = ZipArchive::new(one.finish()?)?;
    let file = one.by_index(0)?;
    if bytes.len() as f64 / file.compressed_size().max(1) as f64 > limits.max_compression_ratio * 0.9 {
        writer.start_file(entry, stored)?;
        writer.write_all(bytes)
    } else {
        Ok(writer.raw_copy_file(file)?)
    }
}

#[cfg(test)]
#[path = "modpack_tests.rs"]
mod tests;
