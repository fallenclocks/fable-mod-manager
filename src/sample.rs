//! A persistent practice library, created only from the welcome-screen action.
//! Sample mods are the same MIT-licensed sources shipped in the FableExt SDK.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MARKER: &str = ".fable-mod-manager-samples";
const VERSION: &[u8] = b"fable-mod-manager/samples/1\n";
static SERIAL: AtomicU64 = AtomicU64::new(0);

macro_rules! example {
    ($path:literal) => {
        (
            concat!("FableExtMods/", $path),
            include_bytes!(concat!("../../fable-ext/examples/", $path)),
        )
    };
}

const FILES: &[(&str, &[u8])] = &[
    (
        "LICENSE-MIT",
        include_bytes!("../../fable-ext/examples/LICENSE"),
    ),
    example!("first-lua-mod/manifest.json"),
    example!("first-lua-mod/config.defaults.toml"),
    example!("first-lua-mod/scripts/init.lua"),
    example!("lua-timers-and-saves/manifest.json"),
    example!("lua-timers-and-saves/scripts/init.lua"),
    example!("lua-npc-inspector/manifest.json"),
    example!("lua-npc-inspector/config.defaults.toml"),
    example!("lua-npc-inspector/scripts/init.lua"),
    example!("lua-npc-inspector/.luarc.json"),
    example!("lua-muscle-morph/manifest.json"),
    example!("lua-muscle-morph/scripts/init.lua"),
    example!("lua-muscle-morph/character/morphs.json"),
];

pub fn open() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or("Windows could not locate your local app data folder.")?;
    open_in(Path::new(&base)).map_err(|err| format!("Could not open the sample library. {err}"))
}

/// Also recognize manual folder picks and aliases so they cannot replace a real preference.
pub fn is_sample(game: &Path) -> bool {
    if game.join(MARKER).try_exists().unwrap_or(true) {
        return true;
    }
    std::env::var_os("LOCALAPPDATA").is_some_and(|base| {
        let sample = PathBuf::from(base).join("FableModManager/Samples");
        game == sample
            || matches!((game.canonicalize(), sample.canonicalize()), (Ok(a), Ok(b)) if a == b)
    })
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}

fn inspect(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        // Reject junctions and all other reparse points as well as symbolic links.
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = metadata.is_symlink();
    if linked {
        return Err(invalid(
            "The sample location contains a link. Choose a regular local folder.",
        ));
    }
    Ok(metadata)
}

fn directory(path: &Path) -> io::Result<()> {
    if !inspect(path)?.is_dir() {
        return Err(invalid("Expected a sample folder but found a file."));
    }
    Ok(())
}

fn reopen(root: &Path) -> io::Result<()> {
    directory(root)?;
    let marker = root.join(MARKER);
    let valid = inspect(&marker).is_ok_and(|m| m.is_file() && m.len() == VERSION.len() as u64)
        && fs::read(marker)? == VERSION;
    if !valid || root.join("Fable.exe").try_exists()? {
        return Err(invalid(
            "The Samples folder is unrecognized. Move it aside to create a new library.",
        ));
    }
    // Do not assume a marker guarantees that the mod and config folders are
    // still local. The installer may write through any directory it is given.
    let mods = root.join("FableExtMods");
    directory(&mods)?;
    let mut pending = vec![mods];
    while let Some(dir) = pending.pop() {
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if inspect(&path)?.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

fn open_in(base: &Path) -> io::Result<PathBuf> {
    if !base.is_absolute() || base.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(invalid(
            "Windows returned an invalid local app data folder.",
        ));
    }
    for parent in base.ancestors() {
        directory(parent)?;
    }
    let profile = base.join("FableModManager");
    match fs::create_dir(&profile) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::AlreadyExists => directory(&profile)?,
        Err(err) => return Err(err),
    }
    let samples = profile.join("Samples");
    match fs::symlink_metadata(&samples) {
        Ok(_) => {
            reopen(&samples)?;
            return Ok(samples);
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    // Publish a complete directory in a single same-volume rename. Never
    // repair, reseed or merge an existing player's practice library.
    let stage = profile.join(format!(
        ".samples-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&stage)?;
    let result = (|| {
        for (relative, bytes) in FILES {
            let file = stage.join(relative);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(file, bytes)?;
        }
        #[cfg(windows)]
        for entry in fs::read_dir(stage.join("FableExtMods"))? {
            use fablex_install::{write_install_marker, InstallMarker};
            let entry = entry?;
            let marker = InstallMarker::new(
                entry.file_name().to_string_lossy(),
                "FableExt SDK examples",
                "folder",
            );
            write_install_marker(&entry.path(), &marker).map_err(io::Error::other)?;
        }
        fs::write(stage.join(MARKER), VERSION)?;
        fs::rename(&stage, &samples)
    })();
    if let Err(err) = result {
        let _ = fs::remove_dir_all(&stage);
        if !samples.try_exists()? {
            return Err(err);
        }
        // A second manager may have won the race to publish.
        reopen(&samples)?;
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    mod desktop;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "fmm-samples-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_examples_on_demand_and_preserves_changes() {
        let base = Scratch::new();
        let profile = base.0.join("FableModManager");
        let samples = profile.join("Samples");
        assert!(!is_sample(&samples));
        assert!(!profile.exists());
        assert_eq!(open_in(&base.0).unwrap(), samples);
        assert!(is_sample(&samples));
        for (path, bytes) in FILES {
            assert_eq!(fs::read(samples.join(path)).unwrap(), *bytes);
        }
        let mods = samples.join("FableExtMods");
        #[cfg(windows)]
        {
            let report = fablex_install::list_mods(&mods).unwrap();
            assert_eq!(report.mods.len(), 4);
            assert!(
                report.mods.iter().all(|m| m.managed_by_installer
                    && !m.has_native_files
                    && m.state == fablex_install::ModLoadState::On),
                "{report:#?}"
            );
        }
        let edit = mods.join("first-lua-mod/scripts/init.lua");
        fs::write(&edit, "-- local edit").unwrap();
        fs::remove_dir_all(mods.join("lua-muscle-morph")).unwrap();
        fs::create_dir(mods.join("_config")).unwrap();
        let switches = mods.join("_config/disabled_mods.toml");
        fs::write(&switches, b"local profile").unwrap();
        assert_eq!(open_in(&base.0).unwrap(), samples);
        assert_eq!(fs::read_to_string(edit).unwrap(), "-- local edit");
        assert_eq!(fs::read(switches).unwrap(), b"local profile");
        assert!(!mods.join("lua-muscle-morph").exists());
    }

    #[test]
    fn unknown_or_damaged_library_is_never_reseeded() {
        let base = Scratch::new();
        let samples = base.0.join("FableModManager/Samples");
        fs::create_dir_all(&samples).unwrap();
        assert!(open_in(&base.0).is_err());
        fs::write(samples.join(MARKER), "damaged").unwrap();
        assert!(open_in(&base.0).is_err());
        assert!(!samples.join("FableExtMods").exists());
        fs::write(samples.join(MARKER), VERSION).unwrap();
        assert!(open_in(&base.0).is_err());
        assert!(!samples.join("FableExtMods").exists());
    }

    #[test]
    fn practice_never_changes_the_real_game_or_saved_preference() {
        let base = Scratch::new();
        let game = base.0.join("Game");
        fs::create_dir_all(game.join("FableExtMods")).unwrap();
        let profile = base.0.join("FableModManager");
        fs::create_dir(&profile).unwrap();
        let preference = profile.join("game-folder.txt");
        fs::write(&preference, b"previous choice").unwrap();
        let samples = open_in(&base.0).unwrap();
        assert_ne!(samples, game);
        assert!(!is_sample(&game));
        assert_eq!(fs::read(preference).unwrap(), b"previous choice");
        assert_eq!(fs::read_dir(game.join("FableExtMods")).unwrap().count(), 0);
        assert!(open_in(Path::new("relative")).is_err());
    }
}
