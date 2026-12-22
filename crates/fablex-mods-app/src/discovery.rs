//! Multi-store auto-discovery for *Fable* (2027) installations.
//!
//! Checks Steam (`libraryfolders.vdf` + `appmanifest_2769570.acf`), Windows
//! registry uninstall entries, Xbox/Game Pass (`XboxGames`), and Epic manifests.
//! Accepts both modded installations (containing `FableExtMods/`) and vanilla
//! installations (containing `Fable.exe`).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Official Steam AppID for *Fable* (2027).
pub const STEAM_APP_ID: &str = "2769570";

/// Known executable names for *Fable*.
pub const GAME_EXES: &[&str] = &["Fable.exe", "fable.exe"];

/// Storefront or source where an installation was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Store {
    /// Steam library manifest (`appmanifest_2769570.acf`).
    Steam,
    /// Xbox / PC Game Pass (`XboxGames/`).
    Xbox,
    /// Epic Games Store manifest (`.item`).
    Epic,
    /// Windows Uninstall registry entry.
    Registry,
}

impl Store {
    /// Human-readable storefront label for UI display.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Xbox => "Xbox / Game Pass",
            Self::Epic => "Epic Games",
            Self::Registry => "Windows Registry",
        }
    }
}

/// High-level readiness of a discovered installation folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallState {
    /// Has `FableExtMods/` and a runtime proxy or layout ready to launch.
    Modded,
    /// Valid *Fable* install (`Fable.exe` present), but `FableExtMods/` is missing.
    Vanilla,
}

impl InstallState {
    /// Human-readable readiness label for UI display.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Modded => "Modded",
            Self::Vanilla => "Vanilla",
        }
    }
}

/// A discovered *Fable* installation candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredInstall {
    /// Absolute directory path of the game installation.
    pub path: PathBuf,
    /// Storefront or registry source where the install was found.
    pub store: Store,
    /// Whether `FableExtMods/` is already initialized or the install is still vanilla.
    pub state: InstallState,
}

/// Classify a directory as a modded or vanilla *Fable* install, if valid.
#[must_use]
pub fn classify_install(dir: &Path) -> Option<InstallState> {
    if !dir.is_dir() {
        return None;
    }
    if dir.join("FableExtMods").is_dir() {
        return Some(InstallState::Modded);
    }
    if GAME_EXES.iter().any(|exe| dir.join(exe).is_file()) {
        return Some(InstallState::Vanilla);
    }
    None
}

/// Returns true if `dir` is an absolute path to a valid modded or vanilla *Fable* install.
#[must_use]
pub fn is_valid_game_or_vanilla(dir: &Path) -> bool {
    dir.is_absolute() && classify_install(dir).is_some()
}

/// Discover all *Fable* installations across supported Windows storefronts.
///
/// Deduplicates canonical paths and sorts modded installs before vanilla installs.
#[must_use]
pub fn discover_all() -> Vec<DiscoveredInstall> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();

    let mut push = |path: PathBuf, store: Store| {
        if !path.is_absolute() {
            return;
        }
        let Some(state) = classify_install(&path) else {
            return;
        };
        let key = path
            .canonicalize()
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if seen.insert(key) {
            found.push(DiscoveredInstall { path, store, state });
        }
    };

    for path in discover_steam_paths() {
        push(path, Store::Steam);
    }
    for path in discover_xbox_paths() {
        push(path, Store::Xbox);
    }
    for path in discover_epic_paths() {
        push(path, Store::Epic);
    }
    for path in discover_registry_paths() {
        push(path, Store::Registry);
    }

    found.sort_by_key(|item| {
        let state_rank = match item.state {
            InstallState::Modded => 0u8,
            InstallState::Vanilla => 1u8,
        };
        (state_rank, item.store, item.path.clone())
    });
    found
}

/// Convenience helper returning the best discovered installation, if any.
#[must_use]
pub fn discover_best() -> Option<PathBuf> {
    discover_all().into_iter().next().map(|d| d.path)
}

/// Parse Steam `libraryfolders.vdf` content and return all library root paths.
#[must_use]
pub fn parse_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for line in content.lines() {
        let pairs = extract_quoted_pairs(line);
        if let Some((key, value)) = pairs {
            if key.eq_ignore_ascii_case("path") && !value.is_empty() {
                roots.push(PathBuf::from(unescape_vdf(&value)));
            }
        }
    }
    roots
}

/// Parse Steam `appmanifest_2769570.acf` content and return the `installdir` folder name.
#[must_use]
pub fn parse_appmanifest_installdir(content: &str) -> Option<String> {
    let mut chars = content.chars().peekable();
    let mut prev: Option<String> = None;
    while let Some(token) = read_quoted(&mut chars) {
        if let Some(ref key) = prev {
            if key.eq_ignore_ascii_case("installdir") && !token.is_empty() {
                return Some(unescape_vdf(&token));
            }
        }
        prev = Some(token);
    }
    None
}

/// Inspect a list of Steam library roots for `appmanifest_2769570.acf`.
#[must_use]
pub fn find_steam_installs_in_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut installs = Vec::new();
    for root in roots {
        let steamapps = root.join("steamapps");
        let manifest = steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf"));
        if let Ok(content) = fs::read_to_string(&manifest) {
            if let Some(dir_name) = parse_appmanifest_installdir(&content) {
                if !dir_name.contains("..") {
                    let candidate = steamapps.join("common").join(dir_name);
                    if candidate.is_dir() {
                        installs.push(candidate);
                    }
                }
            }
        }
    }
    installs
}

fn discover_steam_paths() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    #[cfg(windows)]
    {
        for key in [
            r"HKCU\Software\Valve\Steam",
            r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam",
            r"HKLM\SOFTWARE\Valve\Steam",
        ] {
            if let Some(val) = query_registry_value(key, "SteamPath")
                .or_else(|| query_registry_value(key, "InstallPath"))
            {
                roots.push(PathBuf::from(val));
            }
        }
    }

    for env_var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = std::env::var_os(env_var) {
            roots.push(PathBuf::from(base).join("Steam"));
        }
    }

    let mut all_libraries = Vec::new();
    let mut seen_roots = HashSet::new();
    for root in roots {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(content) = fs::read_to_string(&vdf) {
            for lib in parse_library_folders_vdf(&content) {
                let key = lib.to_string_lossy().to_ascii_lowercase();
                if seen_roots.insert(key) {
                    all_libraries.push(lib);
                }
            }
        }
        let key = root.to_string_lossy().to_ascii_lowercase();
        if seen_roots.insert(key) {
            all_libraries.push(root);
        }
    }

    find_steam_installs_in_roots(&all_libraries)
}

fn discover_xbox_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for drive in 'C'..='Z' {
        let root = PathBuf::from(format!("{drive}:\\XboxGames"));
        if !root.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("fable") {
                    let candidate = entry.path();
                    let content = candidate.join("Content");
                    if content.is_dir() {
                        paths.push(content);
                    }
                    paths.push(candidate);
                }
            }
        }
    }
    paths
}

fn discover_epic_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Some(program_data) = std::env::var_os("ProgramData") else {
        return paths;
    };
    let manifests = PathBuf::from(program_data)
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    let Ok(entries) = fs::read_dir(&manifests) else {
        return paths;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("item") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let lower = content.to_ascii_lowercase();
        if !lower.contains("fable") {
            continue;
        }
        if let Some(install_loc) = extract_json_string_field(&content, "InstallLocation") {
            paths.push(PathBuf::from(install_loc));
        }
    }
    paths
}

fn discover_registry_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(windows)]
    {
        let key = format!(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App {STEAM_APP_ID}"
        );
        if let Some(val) = query_registry_value(&key, "InstallLocation") {
            paths.push(PathBuf::from(val));
        }
    }
    paths
}

#[cfg(windows)]
fn query_registry_value(key: &str, value_name: &str) -> Option<String> {
    let output = std::process::Command::new("reg")
        .args(["query", key, "/v", value_name])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_reg_query_output(&stdout, value_name)
}

/// Parse `reg.exe query` output for the value of `value_name`.
#[must_use]
pub fn parse_reg_query_output(stdout: &str, value_name: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(value_name) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest
            .strip_prefix("REG_SZ")
            .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))
        else {
            continue;
        };
        let val = rest.trim();
        if !val.is_empty() {
            return Some(val.to_owned());
        }
    }
    None
}

fn extract_quoted_pairs(line: &str) -> Option<(String, String)> {
    let mut chars = line.chars().peekable();
    let first = read_quoted(&mut chars)?;
    let second = read_quoted(&mut chars)?;
    Some((first, second))
}

fn read_quoted(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    while let Some(&c) = chars.peek() {
        if c == '"' {
            chars.next();
            break;
        }
        chars.next();
    }
    let mut out = String::new();
    let mut closed = false;
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push('\\');
                out.push(next);
            }
            continue;
        }
        if c == '"' {
            closed = true;
            break;
        }
        out.push(c);
    }
    closed.then_some(out)
}

fn unescape_vdf(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn extract_json_string_field(content: &str, field: &str) -> Option<String> {
    let needle = format!("\"{field}\"");
    let start = content.find(&needle)?;
    let after_key = content[start + needle.len()..].trim_start();
    let after_colon = after_key.strip_prefix(':')?.trim_start();
    let mut chars = after_colon.chars().peekable();
    if chars.peek() != Some(&'"') {
        return None;
    }
    read_quoted(&mut chars).map(|s| unescape_vdf(&s))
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
                "fmm-disc-{}-{}",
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
    fn parses_steam_library_folders_vdf() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
    }
    "1"
    {
        "path"      "D:\\SteamLibrary"
    }
}
"#;
        let libs = parse_library_folders_vdf(vdf);
        assert_eq!(
            libs,
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"D:\SteamLibrary"),
            ]
        );
    }

    #[test]
    fn parses_appmanifest_and_finds_install() {
        let scratch = Scratch::new();
        let steamapps = scratch.0.join("steamapps");
        let game = steamapps.join("common").join("Fable");
        fs::create_dir_all(&game).unwrap();
        fs::write(
            steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf")),
            r#""AppState" { "appid" "2769570" "installdir" "Fable" }"#,
        )
        .unwrap();

        let installs = find_steam_installs_in_roots(std::slice::from_ref(&scratch.0));
        assert_eq!(installs, vec![game]);
    }

    #[test]
    fn classifies_modded_and_vanilla_installs() {
        let scratch = Scratch::new();
        let empty = scratch.0.join("empty");
        let vanilla = scratch.0.join("vanilla");
        let modded = scratch.0.join("modded");
        fs::create_dir_all(&empty).unwrap();
        fs::create_dir_all(&vanilla).unwrap();
        fs::write(vanilla.join("Fable.exe"), b"MZ").unwrap();
        fs::create_dir_all(modded.join("FableExtMods")).unwrap();

        assert_eq!(classify_install(&empty), None);
        assert_eq!(classify_install(&vanilla), Some(InstallState::Vanilla));
        assert_eq!(classify_install(&modded), Some(InstallState::Modded));
        assert!(is_valid_game_or_vanilla(&vanilla));
        assert!(is_valid_game_or_vanilla(&modded));
        assert!(!is_valid_game_or_vanilla(&empty));
    }

    #[test]
    fn parses_reg_query_and_epic_json_field() {
        let out = "HKEY_CURRENT_USER\\Software\\Valve\\Steam\r\n    SteamPath    REG_SZ    C:\\Steam\r\n";
        assert_eq!(
            parse_reg_query_output(out, "SteamPath").as_deref(),
            Some(r"C:\Steam")
        );
        let epic = r#"{ "DisplayName": "Fable", "InstallLocation": "E:\\Epic\\Fable" }"#;
        assert_eq!(
            extract_json_string_field(epic, "InstallLocation").as_deref(),
            Some(r"E:\Epic\Fable")
        );
    }
}
