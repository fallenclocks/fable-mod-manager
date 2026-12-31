//! What a player can choose about FableExt's in-game menu, in `_config/fablex.toml`: its keys,
//! controller buttons and size. Missing and invalid settings read as what FableExt uses instead.

use std::fs;
use std::io;
use std::path::Path;

use fablex_bridge_api::KeyChord;

use crate::config_editor::ConfigValue;
use crate::f10_bridge::{parse_fablex_toml, set_runtime_values};

/// Text sizes FableExt accepts, in pixels.
pub(crate) const FONT_SIZES: std::ops::RangeInclusive<f64> = 10.0..=36.0;
/// Menu sizes FableExt accepts. 0 follows Windows.
const SCALES: std::ops::RangeInclusive<f64> = 0.5..=4.0;

/// Controller buttons in the order they are shown: FableExt's name and the one for players.
pub(crate) const PAD_BUTTONS: [(&str, &str); 14] = [
    ("LB", "LB"),
    ("RB", "RB"),
    ("Back", "View"),
    ("Start", "Menu"),
    ("LS", "Left stick"),
    ("RS", "Right stick"),
    ("Up", "D-pad up"),
    ("Down", "D-pad down"),
    ("Left", "D-pad left"),
    ("Right", "D-pad right"),
    ("A", "A"),
    ("B", "B"),
    ("X", "X"),
    ("Y", "Y"),
];

/// Everything the dialog can change.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GameMenuSettings {
    /// FableExt draws in the game at all: menu, console and warnings.
    pub(crate) overlay: bool,
    /// The settings menu exists.
    pub(crate) menu: bool,
    /// `None` leaves the menu without a key.
    pub(crate) menu_key: Option<KeyChord>,
    pub(crate) console: bool,
    pub(crate) console_key: KeyChord,
    pub(crate) explorer: bool,
    pub(crate) explorer_key: KeyChord,
    /// One bit for each of [`PAD_BUTTONS`]. 0 opens nothing.
    pub(crate) pad: u16,
    pub(crate) font_size: f64,
    /// `None` follows the display scale of Windows.
    pub(crate) scale: Option<f64>,
    pub(crate) keep_layout: bool,
}

fn chord(text: &str) -> KeyChord {
    KeyChord::parse(text).expect("a default key is valid")
}

impl Default for GameMenuSettings {
    fn default() -> Self {
        Self {
            overlay: true,
            menu: true,
            menu_key: Some(chord("F10")),
            console: true,
            console_key: chord("Grave"),
            explorer: true,
            explorer_key: chord("F9"),
            pad: parse_pad("LB+RB+Back").unwrap_or_default(),
            font_size: 16.0,
            scale: None,
            keep_layout: true,
        }
    }
}

impl GameMenuSettings {
    /// Reads the settings. A missing file means all defaults.
    pub(crate) fn load(mods_dir: &Path) -> io::Result<Self> {
        match fs::read_to_string(mods_dir.join("_config").join("fablex.toml")) {
            Ok(text) => Ok(Self::from_toml(&parse_fablex_toml(&text)?)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    fn from_toml(root: &toml::Table) -> Self {
        let get = |section: &str, key: &str| root.get(section).and_then(|t| t.get(key));
        let flag = |section, key| get(section, key).and_then(toml::Value::as_bool);
        let text = |section, key| get(section, key).and_then(toml::Value::as_str);
        let number = |key| {
            get("ui", key)
                .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
                .filter(|n| n.is_finite())
        };
        let normal = Self::default();
        Self {
            // Anything but `true` keeps the overlay off, like in FableExt.
            overlay: get("ui", "overlay_enabled").is_none_or(|v| v.as_bool() == Some(true)),
            menu: flag("settings_menu", "enabled").unwrap_or(normal.menu),
            menu_key: match text("settings_menu", "hotkey") {
                Some(t) if t.trim().is_empty() => None,
                Some(t) => KeyChord::parse(t).ok().or(normal.menu_key),
                None => normal.menu_key,
            },
            console: flag("ui", "console_enabled").unwrap_or(normal.console),
            console_key: text("ui", "console_hotkey")
                .and_then(|t| KeyChord::parse(t).ok())
                .unwrap_or(normal.console_key),
            explorer: flag("ui", "explorer_enabled").unwrap_or(normal.explorer),
            explorer_key: text("ui", "explorer_hotkey")
                .and_then(|t| KeyChord::parse(t).ok())
                .unwrap_or(normal.explorer_key),
            pad: text("ui", "gamepad_menu_chord")
                .and_then(parse_pad)
                .unwrap_or(normal.pad),
            font_size: number("font_size")
                .filter(|n| *n > 0.0)
                .map_or(normal.font_size, |n| n.clamp(*FONT_SIZES.start(), *FONT_SIZES.end())),
            scale: number("ui_scale")
                .filter(|n| *n > 0.0)
                .map(|n| n.clamp(*SCALES.start(), *SCALES.end())),
            keep_layout: flag("ui", "persist_layout").unwrap_or(normal.keep_layout),
        }
    }

    /// Writes what differs from `before` and leaves the rest of the file alone.
    pub(crate) fn save(&self, before: &Self, mods_dir: &Path) -> io::Result<()> {
        let values = |s: &Self| {
            let key = |k: Option<KeyChord>| ConfigValue::Text(k.map(|k| k.to_string()).unwrap_or_default());
            [
                ("ui", "overlay_enabled", ConfigValue::Bool(s.overlay)),
                ("settings_menu", "enabled", ConfigValue::Bool(s.menu)),
                ("settings_menu", "hotkey", key(s.menu_key)),
                ("ui", "console_enabled", ConfigValue::Bool(s.console)),
                ("ui", "console_hotkey", key(Some(s.console_key))),
                ("ui", "explorer_enabled", ConfigValue::Bool(s.explorer)),
                ("ui", "explorer_hotkey", key(Some(s.explorer_key))),
                ("ui", "gamepad_menu_chord", ConfigValue::Text(pad_text(s.pad, |(id, _)| id, "+"))),
                ("ui", "font_size", ConfigValue::Float(s.font_size)),
                ("ui", "ui_scale", ConfigValue::Float(s.scale.unwrap_or(0.0))),
                ("ui", "persist_layout", ConfigValue::Bool(s.keep_layout)),
            ]
        };
        let changed: Vec<_> = values(self)
            .into_iter()
            .zip(values(before))
            .filter(|(new, old)| new != old)
            .map(|(new, _)| new)
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        set_runtime_values(mods_dir, &changed)
    }

    /// Why these settings would not work in the game.
    pub(crate) fn problem(&self) -> Option<&'static str> {
        if !self.overlay {
            return None;
        }
        // FableExt gives a key to the first window that asks and leaves the other without one.
        let menu = self.menu_key.filter(|_| self.menu);
        let console = self.console.then_some(self.console_key);
        let explorer = self.explorer.then_some(self.explorer_key);
        if menu.is_some() && menu == console {
            Some("The menu and the console need different keys.")
        } else if menu.is_some() && menu == explorer {
            Some("The menu and the object explorer need different keys.")
        } else if console.is_some() && console == explorer {
            Some("The console and the object explorer need different keys.")
        } else if self.pad.count_ones() == 1 {
            Some("Choose at least two controller buttons, or none.")
        } else {
            None
        }
    }
}

/// The buttons in `text` as bits of [`PAD_BUTTONS`]. FableExt knows the same names. `None` when it
/// would not understand the text.
fn parse_pad(text: &str) -> Option<u16> {
    let text = text.trim().to_ascii_lowercase();
    if matches!(text.as_str(), "" | "none" | "off") {
        return Some(0);
    }
    text.split('+').try_fold(0, |mask, part| {
        let id = match part.trim() {
            "lb" | "l1" | "left_shoulder" | "leftshoulder" => "LB",
            "rb" | "r1" | "right_shoulder" | "rightshoulder" => "RB",
            "back" | "select" | "view" | "share" => "Back",
            "start" | "menu" | "options" => "Start",
            "ls" | "l3" | "left_thumb" | "leftthumb" => "LS",
            "rs" | "r3" | "right_thumb" | "rightthumb" => "RS",
            "dpad_up" | "dpadup" | "up" => "Up",
            "dpad_down" | "dpaddown" | "down" => "Down",
            "dpad_left" | "dpadleft" | "left" => "Left",
            "dpad_right" | "dpadright" | "right" => "Right",
            "a" | "cross" | "south" => "A",
            "b" | "circle" | "east" => "B",
            "x" | "square" | "west" => "X",
            "y" | "triangle" | "north" => "Y",
            _ => return None,
        };
        let bit = PAD_BUTTONS.iter().position(|(name, _)| *name == id)?;
        Some(mask | 1 << bit)
    })
}

fn pad_text(
    pad: u16,
    name: impl Fn((&'static str, &'static str)) -> &'static str,
    between: &str,
) -> String {
    let pressed = PAD_BUTTONS.iter().enumerate().filter(|(bit, _)| pad & (1 << bit) != 0);
    pressed.map(|(_, button)| name(*button)).collect::<Vec<_>>().join(between)
}

/// The buttons in the player's words, with the names from `name`.
pub(crate) fn pad_label(
    pad: u16,
    name: impl Fn((&'static str, &'static str)) -> &'static str,
) -> String {
    match pad {
        0 => "No buttons".to_owned(),
        _ => pad_text(pad, name, " + "),
    }
}

/// A key in the player's words.
pub(crate) fn key_label(key: KeyChord) -> String {
    let name = key.to_string();
    match name.strip_suffix("Grave") {
        Some(modifiers) => format!("{modifiers}` (left of 1)"),
        None => name,
    }
}

/// The chord for a key pressed in this window. `None` for keys that would get in the way of the
/// game or Windows, and for signs that are on another key on other keyboards.
pub(crate) fn chord_from_press(
    key: egui::Key,
    physical: Option<egui::Key>,
    modifiers: egui::Modifiers,
) -> Option<KeyChord> {
    use egui::Key;
    let digits = Key::Num0..=Key::Num9;
    let name = match physical {
        // The key left of 1 and the digits keep their place whatever is printed on them.
        Some(Key::Backtick) => "Grave",
        Some(place) if digits.contains(&place) => place.name(),
        _ => match key {
            Key::PageUp => "PageUp",
            Key::PageDown => "PageDown",
            Key::Insert | Key::Delete | Key::Home | Key::End => key.name(),
            Key::Backtick => "Grave",
            _ if (Key::A..=Key::Z).contains(&key) || digits.contains(&key) => key.name(),
            _ if (Key::F1..=Key::F24).contains(&key) => key.name(),
            _ => return None,
        },
    };
    if modifiers.alt && name == "F4" {
        return None; // Closes the game.
    }
    let mut text = String::new();
    for (held, prefix) in
        [(modifiers.ctrl, "Ctrl+"), (modifiers.shift, "Shift+"), (modifiers.alt, "Alt+")]
    {
        if held {
            text.push_str(prefix);
        }
    }
    KeyChord::parse(&(text + name)).ok()
}

#[cfg(test)]
mod tests {
    use egui::{Key, Modifiers};
    use tempfile::TempDir;

    use super::*;

    fn read(text: &str) -> GameMenuSettings {
        GameMenuSettings::from_toml(&text.parse().unwrap())
    }

    #[test]
    fn missing_and_invalid_settings_read_as_what_fableext_uses() {
        let normal = GameMenuSettings::default();
        assert_eq!(read(""), normal);
        assert_eq!(read(fablex_scene::DEFAULT_FABLEX_TOML), normal);
        let wrong = "[ui]\nconsole_hotkey = \"Banana\"\ngamepad_menu_chord = \"LB+Banana\"\nfont_size = -3\nui_scale = \"big\"\n[settings_menu]\nhotkey = \"Shift\"\n";
        assert_eq!(read(wrong), normal);
        let odd = read("[ui]\noverlay_enabled = \"yes\"\nfont_size = 99\nui_scale = 9\ngamepad_menu_chord = \"off\"\n[settings_menu]\nhotkey = \"\"\n");
        assert!(!odd.overlay && odd.menu_key.is_none() && odd.pad == 0);
        assert_eq!((odd.font_size, odd.scale), (36.0, Some(4.0)));
        assert_eq!(parse_pad("l1 + R1 + select"), Some(normal.pad));
    }

    #[test]
    fn saving_writes_only_changes_and_keeps_the_rest_of_the_file() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("_config/fablex.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "# mine\n[ui]\nfont_size = 18 # big\nlocale = \"de\"\n\n[lua]\nslow_mod_ms = 0.5\n").unwrap();
        let before = GameMenuSettings::load(tmp.path()).unwrap();
        let mut after = before.clone();
        after.font_size = 22.0;
        after.menu_key = Some(chord("Ctrl+Shift+M"));
        after.pad = parse_pad("Back+Start").unwrap();
        after.scale = Some(1.5);
        after.save(&before, tmp.path()).unwrap();
        assert_eq!(GameMenuSettings::load(tmp.path()).unwrap(), after);
        let text = fs::read_to_string(&file).unwrap();
        for kept in ["# mine", "font_size = 22.0 # big", "locale = \"de\"", "slow_mod_ms = 0.5"] {
            assert!(text.contains(kept), "{kept}: {text}");
        }
        assert!(!text.contains("console"), "{text}");
        // Back to the defaults, and nothing to write the second time.
        let normal = GameMenuSettings::default();
        normal.save(&after, tmp.path()).unwrap();
        assert_eq!(GameMenuSettings::load(tmp.path()).unwrap(), normal);
        let written = fs::read_to_string(&file).unwrap();
        normal.save(&normal, tmp.path()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), written);
    }

    #[test]
    fn a_file_the_editor_does_not_understand_stays_as_it_is() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("_config/fablex.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        for (text, why) in [
            ("[ui]\nfont_size = \n", "line 2"),
            ("ui.font_size = 18\n", "by hand"),
            ("ui = { font_size = 18 }\n", "by hand"),
            ("[ui]\n\"font_size\" = 18\n", "by hand"),
        ] {
            fs::write(&file, text).unwrap();
            let before = GameMenuSettings::default();
            let after = GameMenuSettings { font_size: 20.0, ..before.clone() };
            let err = after.save(&before, tmp.path()).unwrap_err().to_string();
            assert!(err.contains(why), "{text}: {err}");
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
    }

    #[test]
    fn pressed_keys_become_the_keys_fableext_knows() {
        let press = |key, physical, m| chord_from_press(key, physical, m).map(|k| k.to_string());
        let none = Modifiers::NONE;
        for key in [Key::F1, Key::F10, Key::F24, Key::M, Key::Num7, Key::PageUp, Key::PageDown, Key::Insert, Key::Delete, Key::Home, Key::End] {
            assert!(press(key, Some(key), none).is_some(), "{key:?}");
        }
        assert_eq!(press(Key::M, Some(Key::M), Modifiers::CTRL | Modifiers::SHIFT).unwrap(), "Ctrl+Shift+M");
        // Shift+1 arrives as "!", and the key left of 1 is "^" on German keyboards.
        assert_eq!(press(Key::Exclamationmark, Some(Key::Num1), Modifiers::SHIFT).unwrap(), "Shift+1");
        assert_eq!(press(Key::Backtick, Some(Key::Backtick), none).unwrap(), "Grave");
        for key in [Key::Escape, Key::Enter, Key::Tab, Key::Space, Key::ArrowUp, Key::Semicolon] {
            assert_eq!(press(key, Some(key), none), None, "{key:?}");
        }
        assert_eq!(press(Key::F4, None, Modifiers::ALT), None);
        assert_eq!(key_label(chord("Ctrl+Grave")), "Ctrl+` (left of 1)");
    }

    #[test]
    fn keys_that_get_in_each_others_way_are_refused() {
        let normal = GameMenuSettings::default();
        assert_eq!(normal.problem(), None);
        let same = GameMenuSettings { menu_key: Some(chord("F9")), ..normal.clone() };
        assert!(same.problem().unwrap().contains("explorer"));
        assert_eq!(GameMenuSettings { explorer: false, ..same.clone() }.problem(), None);
        assert_eq!(GameMenuSettings { overlay: false, ..same }.problem(), None);
        assert!(GameMenuSettings { pad: 1, ..normal.clone() }.problem().is_some());
        assert_eq!(GameMenuSettings { pad: 0, menu_key: None, ..normal }.problem(), None);
    }
}
