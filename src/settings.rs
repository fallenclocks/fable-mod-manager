//! The folder picker is the only source of persisted preferences.
//! A versioned UTF-8 record keeps Unicode paths intact without lossy conversion.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const HEADER: &str = "fable-mod-manager/1\n";
const MAX_BYTES: u64 = 128 * 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct Preferences(PathBuf);

fn valid_game(game: &Path) -> bool {
    fablex_mods_app::discovery::is_valid_game_or_vanilla(game)
}

impl Preferences {
    #[cfg(windows)]
    pub fn local() -> Option<Self> {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        base.is_absolute()
            .then(|| Self(base.join("FableModManager")))
    }

    fn file(&self) -> PathBuf {
        self.0.join("game-folder.txt")
    }

    fn theme_file(&self) -> PathBuf {
        self.0.join("theme.txt")
    }

    fn density_file(&self) -> PathBuf {
        self.0.join("density.txt")
    }

    fn accent_file(&self) -> PathBuf {
        self.0.join("accent.txt")
    }

    fn scale_file(&self) -> PathBuf {
        self.0.join("scale.txt")
    }

    fn notes_file(&self) -> PathBuf {
        self.0.join("whats-new.txt")
    }

    fn auto_update_file(&self) -> PathBuf {
        self.0.join("auto-update.txt")
    }

    #[cfg(windows)]
    pub fn load_theme(&self) -> fablex_mods_app::ThemeMode {
        fs::read_to_string(self.theme_file())
            .ok()
            .and_then(|raw| fablex_mods_app::ThemeMode::parse(&raw))
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub fn save_theme(&self, mode: fablex_mods_app::ThemeMode) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        fs::write(self.theme_file(), mode.as_str())
    }

    #[cfg(windows)]
    pub fn load_density(&self) -> fablex_mods_app::ViewDensity {
        fs::read_to_string(self.density_file())
            .ok()
            .and_then(|raw| fablex_mods_app::ViewDensity::parse(&raw))
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub fn save_density(&self, density: fablex_mods_app::ViewDensity) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        fs::write(self.density_file(), density.as_str())
    }

    #[cfg(windows)]
    pub fn load_accent(&self) -> fablex_mods_app::AccentColor {
        fs::read_to_string(self.accent_file())
            .ok()
            .and_then(|raw| fablex_mods_app::AccentColor::parse(&raw))
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub fn save_accent(&self, accent: fablex_mods_app::AccentColor) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        fs::write(self.accent_file(), accent.as_str())
    }

    #[cfg(windows)]
    pub fn load_scale(&self) -> fablex_mods_app::UiScale {
        fs::read_to_string(self.scale_file())
            .ok()
            .and_then(|raw| fablex_mods_app::UiScale::parse(&raw))
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub fn save_scale(&self, scale: fablex_mods_app::UiScale) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        fs::write(self.scale_file(), scale.as_str())
    }

    /// The newest "What's new" notes that were shown. `None` means the app was not used before.
    /// Versions without notes left other preferences behind.
    #[cfg(windows)]
    pub fn load_seen_notes(&self) -> Option<u32> {
        if let Ok(raw) = fs::read_to_string(self.notes_file()) {
            return Some(raw.trim().parse().unwrap_or(u32::MAX));
        }
        let used = [
            self.file(),
            self.theme_file(),
            self.density_file(),
            self.accent_file(),
            self.scale_file(),
            self.auto_update_file(),
        ];
        used.iter().any(|f| f.is_file()).then_some(0)
    }

    #[cfg(windows)]
    pub fn save_seen_notes(&self, seen: u32) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        fs::write(self.notes_file(), seen.to_string())
    }

    /// The saved answer to the update question. `None` means the player has not been asked.
    #[cfg(windows)]
    pub fn load_auto_update_check(&self) -> Option<bool> {
        match fs::read_to_string(self.auto_update_file()).ok()?.trim() {
            "on" | "true" | "1" => Some(true),
            "off" | "false" | "0" => Some(false),
            _ => None,
        }
    }

    #[cfg(windows)]
    pub fn save_auto_update_check(&self, enabled: bool) -> io::Result<()> {
        fs::create_dir_all(&self.0)?;
        fs::write(self.auto_update_file(), if enabled { "on" } else { "off" })
    }

    pub fn load(&self) -> Option<PathBuf> {
        let mut data = String::new();
        let len = fs::File::open(self.file())
            .ok()?
            .take(MAX_BYTES + 1)
            .read_to_string(&mut data)
            .ok()?;
        if len as u64 > MAX_BYTES {
            return None;
        }
        let text = data.strip_prefix(HEADER)?;
        if text.chars().any(char::is_control) {
            return None;
        }
        let game = PathBuf::from(text);
        valid_game(&game).then_some(game)
    }

    pub fn save(&self, game: &Path) -> io::Result<()> {
        let text = game
            .to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .filter(|s| (HEADER.len() + s.len()) as u64 <= MAX_BYTES && valid_game(game))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid game folder"))?;
        fs::create_dir_all(&self.0)?;
        let tmp = self.0.join(format!(
            ".game-folder-{}-{}.tmp",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let result = (|| {
            file.write_all(HEADER.as_bytes())?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, self.file())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "fmm-test-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn game(&self, name: &str) -> PathBuf {
            let game = self.0.join(name);
            fs::create_dir_all(game.join("FableExtMods")).unwrap();
            game
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn remembers_only_valid_picks_and_replaces_previous_path() {
        let root = Scratch::new();
        let prefs = Preferences(root.0.join("profile"));
        assert_eq!(prefs.load(), None);
        assert!(!prefs.0.exists());
        let first = root.game("Gáme 一");
        let second = root.game("第二 installation");
        prefs.save(&first).unwrap();
        assert_eq!(prefs.load().as_ref(), Some(&first));
        assert!(prefs.save(&root.0).is_err());
        assert!(prefs.save(Path::new("relative")).is_err());
        assert_eq!(prefs.load(), Some(first));
        prefs.save(&second).unwrap();
        assert_eq!(prefs.load().as_ref(), Some(&second));
        assert_eq!(fs::read_dir(&prefs.0).unwrap().count(), 1);
        fs::remove_dir(second.join("FableExtMods")).unwrap();
        assert_eq!(prefs.load(), None);
    }

    #[cfg(windows)]
    #[test]
    fn missing_update_choice_means_not_asked_and_saved_choices_are_kept() {
        let root = Scratch::new();
        let prefs = Preferences(root.0.join("profile"));
        assert_eq!(prefs.load_auto_update_check(), None);
        for choice in [true, false] {
            prefs.save_auto_update_check(choice).unwrap();
            assert_eq!(prefs.load_auto_update_check(), Some(choice));
        }
        fs::write(prefs.auto_update_file(), "maybe").unwrap();
        assert_eq!(prefs.load_auto_update_check(), None);
    }

    #[cfg(windows)]
    #[test]
    fn rows_are_compact_unless_another_density_was_saved() {
        use fablex_mods_app::ViewDensity;
        let root = Scratch::new();
        let prefs = Preferences(root.0.join("profile"));
        assert_eq!(prefs.load_density(), ViewDensity::Compact);
        prefs.save_density(ViewDensity::Comfortable).unwrap();
        assert_eq!(prefs.load_density(), ViewDensity::Comfortable);
    }

    #[cfg(windows)]
    #[test]
    fn notes_are_for_people_who_used_the_app_before() {
        let root = Scratch::new();
        let prefs = Preferences(root.0.join("profile"));
        assert_eq!(prefs.load_seen_notes(), None);
        prefs.save_auto_update_check(false).unwrap();
        assert_eq!(prefs.load_seen_notes(), Some(0));
        prefs.save_seen_notes(3).unwrap();
        assert_eq!(prefs.load_seen_notes(), Some(3));
        // A damaged file does not bring the notes back at every start.
        fs::write(prefs.notes_file(), "?").unwrap();
        assert_eq!(prefs.load_seen_notes(), Some(u32::MAX));
    }

    #[test]
    fn ignores_damaged_unknown_and_oversized_records() {
        let root = Scratch::new();
        let prefs = Preferences(root.0.clone());
        for data in [
            b"\xff".as_slice(),
            b"fable-mod-manager/2\n.",
            b"fable-mod-manager/1\nrelative",
            b"",
        ] {
            fs::write(prefs.file(), data).unwrap();
            assert_eq!(prefs.load(), None);
        }
        fs::write(prefs.file(), vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(prefs.load(), None);
    }

    #[test]
    fn failed_replacement_leaves_no_temporary_file() {
        let root = Scratch::new();
        let prefs = Preferences(root.0.join("profile"));
        fs::create_dir_all(prefs.file()).unwrap();
        assert!(prefs.save(&root.game("test")).is_err());
        assert_eq!(prefs.load(), None);
        assert_eq!(fs::read_dir(&prefs.0).unwrap().count(), 1);
    }
}
