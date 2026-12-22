//! Mod format / authoring-tier auto-detection for at-a-glance badges and filtering.

use std::fs;
use std::path::Path;

use fablex_scene::{ManifestParseOptions, ModManifest};

/// Detected content format / tier shipped by an installed mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ModFormatTag {
    /// Tier 2 Lua 5.4 scripts (`scripts/` or `tiers.scripts`).
    Lua,
    /// Tier 1 declarative JSON patches (`*.patch.json` or `tiers.patches`).
    Patch,
    /// Tier 1 virtual asset, character, or world overrides (`assets/`, `character/`, `world/`).
    Assets,
    /// Tier 3 native C-ABI plugin DLL (`plugins/` or `tiers.plugins`).
    NativeDll,
    /// Ships a `config.defaults.toml` editable in the visual Settings tab.
    Configurable,
}

impl ModFormatTag {
    /// Concise display label shown on mod cards and filter chips.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lua => "Lua",
            Self::Patch => "Patch",
            Self::Assets => "Assets",
            Self::NativeDll => "Native DLL",
            Self::Configurable => "Config",
        }
    }
}

/// Auto-detects the format/tier tags of an installed mod folder.
#[must_use]
pub fn detect_mod_formats(mod_dir: &Path, has_native_files: bool) -> Vec<ModFormatTag> {
    let mut tags = Vec::new();
    let manifest = ModManifest::from_file_with_options(
        &mod_dir.join("manifest.json"),
        None,
        &ManifestParseOptions::runtime(),
    )
    .ok();

    let has_lua = manifest
        .as_ref()
        .and_then(|m| m.tiers.as_ref())
        .is_some_and(|t| !t.scripts.is_empty())
        || dir_has_files(&mod_dir.join("scripts"));
    if has_lua {
        tags.push(ModFormatTag::Lua);
    }

    let has_patch = manifest
        .as_ref()
        .and_then(|m| m.tiers.as_ref())
        .is_some_and(|t| !t.patches.is_empty())
        || dir_has_files(&mod_dir.join("patches"))
        || has_patch_json(mod_dir);
    if has_patch {
        tags.push(ModFormatTag::Patch);
    }

    let has_assets = manifest
        .as_ref()
        .and_then(|m| m.tiers.as_ref())
        .is_some_and(|t| t.assets)
        || dir_has_files(&mod_dir.join("assets"))
        || dir_has_files(&mod_dir.join("character"))
        || dir_has_files(&mod_dir.join("world"))
        || dir_has_files(&mod_dir.join("data"));
    if has_assets {
        tags.push(ModFormatTag::Assets);
    }

    if has_native_files || dir_has_files(&mod_dir.join("plugins")) {
        tags.push(ModFormatTag::NativeDll);
    }

    if mod_dir.join("config.defaults.toml").is_file() {
        tags.push(ModFormatTag::Configurable);
    }

    tags
}

fn dir_has_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().next().is_some()
}

fn has_patch_json(mod_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(mod_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".patch.json") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn detects_lua_assets_patch_native_and_configurable_formats() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("demo_mod");
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("scripts/init.lua"), "-- ok").unwrap();
        fs::write(dir.join("assets/hero.dds"), b"dds").unwrap();
        fs::write(dir.join("balance.patch.json"), "{}").unwrap();
        fs::write(dir.join("config.defaults.toml"), "enabled = true\n").unwrap();

        let tags = detect_mod_formats(&dir, true);
        assert_eq!(
            tags,
            vec![
                ModFormatTag::Lua,
                ModFormatTag::Patch,
                ModFormatTag::Assets,
                ModFormatTag::NativeDll,
                ModFormatTag::Configurable,
            ]
        );
    }
}
