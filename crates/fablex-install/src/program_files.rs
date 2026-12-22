//! Program files (`.dll`, `.exe`, `.asi`) inside a mod folder.

use std::fs;
use std::path::Path;

use fablex_scene::ModManifest;
use serde::{Deserialize, Serialize};

/// Program files of one mod, as paths inside its folder with `/` between the parts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramFiles {
    /// Files FableExt loads into the game: those the manifest lists under `tiers.plugins`.
    /// Being in a `plugins/` folder is not enough.
    pub loaded: Vec<String>,
    /// Every other `.dll`, `.exe` and `.asi`. FableExt does not load them itself. A loaded plugin
    /// can, and Windows does when the plugin needs a DLL that lies next to it.
    pub others: Vec<String>,
}

impl ProgramFiles {
    /// Whether the mod has no program files.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty() && self.others.is_empty()
    }
}

/// Whether `path` ends in `.dll`, `.exe` or `.asi`.
#[must_use]
pub fn is_program_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["dll", "exe", "asi"].iter().any(|p| e.eq_ignore_ascii_case(p)))
}

/// Finds the program files in `mod_dir`. Without a readable manifest FableExt loads nothing.
#[must_use]
pub fn find_program_files(mod_dir: &Path, manifest: Option<&ModManifest>) -> ProgramFiles {
    let loaded: Vec<String> = manifest
        .and_then(|m| m.tiers.as_ref())
        .map(|t| t.plugins.iter().map(|p| p.as_str().to_owned()).collect())
        .unwrap_or_default();
    let mut others = Vec::new();
    collect(mod_dir, "", &mut others);
    others.retain(|file| !loaded.iter().any(|l| l.eq_ignore_ascii_case(file)));
    others.sort();
    ProgramFiles { loaded, others }
}

fn collect(dir: &Path, prefix: &str, found: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // Links are not followed: `file_type` describes the link itself.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let rel = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if kind.is_dir() {
            collect(&entry.path(), &format!("{rel}/"), found);
        } else if kind.is_file() && is_program_file(Path::new(&rel)) {
            found.push(rel);
        }
    }
}
