//! Play Modded / Play Vanilla launcher with safe proxy toggling.
//!
//! Launches *Fable* via Steam protocol (`steam://rungameid/2769570`) or directly
//! via `Fable.exe` with optional custom launch arguments.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::discovery::{GAME_EXES, STEAM_APP_ID};

const PROXY_ACTIVE: &str = "version.dll";
const PROXY_DISABLED: &str = "version.dll.fmm-disabled";

/// How to launch *Fable*.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    /// Ensure FableExt proxy DLL is active before launching.
    Modded,
    /// Temporarily park `version.dll` so *Fable* boots cleanly without mods.
    Vanilla,
}

impl LaunchMode {
    /// Human-readable label for status messages.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Modded => "Modded",
            Self::Vanilla => "Vanilla",
        }
    }
}

/// Strategy used to start the game process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTarget {
    /// Steam URI launch (`steam://rungameid/2769570`).
    SteamProtocol(String),
    /// Direct executable launch (`Fable.exe`) with optional arguments.
    DirectExe {
        /// Path to the game executable.
        exe: PathBuf,
        /// Optional command-line arguments passed to the game.
        args: Vec<String>,
    },
}

/// Build the launch target for a game directory and requested mode.
pub fn build_launch_target(
    game_dir: &Path,
    use_steam: bool,
    extra_args: &[String],
) -> io::Result<LaunchTarget> {
    if use_steam {
        return Ok(LaunchTarget::SteamProtocol(format!(
            "steam://rungameid/{STEAM_APP_ID}"
        )));
    }
    let exe = GAME_EXES
        .iter()
        .map(|name| game_dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Fable.exe not found."))?;
    Ok(LaunchTarget::DirectExe {
        exe,
        args: extra_args.to_vec(),
    })
}

/// Apply the proxy state for `mode` without deleting any files or touching mods.
///
/// Returns `true` if `version.dll` was moved to switch modes.
pub fn prepare_launch_mode(game_dir: &Path, mode: LaunchMode) -> io::Result<bool> {
    let active = game_dir.join(PROXY_ACTIVE);
    let disabled = game_dir.join(PROXY_DISABLED);
    match mode {
        LaunchMode::Vanilla => {
            if active.is_file() && !disabled.exists() {
                fs::rename(&active, &disabled)?;
                return Ok(true);
            }
            Ok(false)
        }
        LaunchMode::Modded => {
            if disabled.is_file() && !active.exists() {
                fs::rename(&disabled, &active)?;
                return Ok(true);
            }
            Ok(false)
        }
    }
}

/// Report whether the game is currently parked in Vanilla bypass mode.
#[must_use]
pub fn is_vanilla_bypassed(game_dir: &Path) -> bool {
    !game_dir.join(PROXY_ACTIVE).is_file() && game_dir.join(PROXY_DISABLED).is_file()
}

/// Launch *Fable* using the requested mode and target.
#[cfg(windows)]
pub fn launch(
    game_dir: &Path,
    mode: LaunchMode,
    use_steam: bool,
    extra_args: &[String],
) -> io::Result<()> {
    prepare_launch_mode(game_dir, mode)?;
    let target = build_launch_target(game_dir, use_steam, extra_args)?;
    match target {
        LaunchTarget::SteamProtocol(uri) => {
            std::process::Command::new("cmd")
                .args(["/C", "start", "", &uri])
                .spawn()?;
        }
        LaunchTarget::DirectExe { exe, args } => {
            std::process::Command::new(&exe)
                .current_dir(game_dir)
                .args(&args)
                .spawn()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "fmm-launch-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn toggles_vanilla_bypass_safely_and_restores_modded() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join(PROXY_ACTIVE), b"dll").unwrap();
        assert!(!is_vanilla_bypassed(&scratch.0));

        assert!(prepare_launch_mode(&scratch.0, LaunchMode::Vanilla).unwrap());
        assert!(is_vanilla_bypassed(&scratch.0));
        assert!(!prepare_launch_mode(&scratch.0, LaunchMode::Vanilla).unwrap());

        assert!(prepare_launch_mode(&scratch.0, LaunchMode::Modded).unwrap());
        assert!(!is_vanilla_bypassed(&scratch.0));
        assert_eq!(fs::read(scratch.0.join(PROXY_ACTIVE)).unwrap(), b"dll");
    }

    #[test]
    fn builds_steam_and_direct_launch_targets() {
        let scratch = Scratch::new();
        fs::write(scratch.0.join("Fable.exe"), b"MZ").unwrap();

        assert_eq!(
            build_launch_target(&scratch.0, true, &[]).unwrap(),
            LaunchTarget::SteamProtocol("steam://rungameid/2769570".to_owned())
        );
        assert_eq!(
            build_launch_target(&scratch.0, false, &["-windowed".to_owned()]).unwrap(),
            LaunchTarget::DirectExe {
                exe: scratch.0.join("Fable.exe"),
                args: vec!["-windowed".to_owned()],
            }
        );
    }
}
