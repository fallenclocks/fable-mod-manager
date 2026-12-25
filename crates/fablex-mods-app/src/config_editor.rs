//! Zero-dependency comment-preserving TOML config parser and writer for mod
//! `config.defaults.toml` + `FableExtMods/_config/<mod_id>.toml` overrides (and `fablex.toml`).

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fablex_sdk::{ConfigUiDocument, SettingKind};
use serde::{Deserialize, Serialize};

/// Typed scalar value editable via native UI controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigValue {
    /// Boolean toggle (`true` / `false`).
    Bool(bool),
    /// Signed 64-bit integer.
    Int(i64),
    /// 64-bit floating-point number.
    Float(f64),
    /// UTF-8 string value.
    Text(String),
}

impl ConfigValue {
    /// Serializes this value as valid TOML literal syntax.
    #[must_use]
    pub fn to_toml_literal(&self) -> String {
        match self {
            Self::Bool(b) => {
                if *b {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                }
            }
            Self::Int(n) => n.to_string(),
            Self::Float(f) => {
                let s = format!("{f}");
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s
                } else {
                    format!("{s}.0")
                }
            }
            Self::Text(t) => format_toml_string(t),
        }
    }

    /// Coerces an override value to match the expected default type when safe.
    #[must_use]
    pub fn coerce_to_type(&self, template: &Self) -> Option<Self> {
        match (self, template) {
            (Self::Bool(b), Self::Bool(_)) => Some(Self::Bool(*b)),
            (Self::Int(i), Self::Int(_)) => Some(Self::Int(*i)),
            (Self::Float(f), Self::Float(_)) => Some(Self::Float(*f)),
            (Self::Int(i), Self::Float(_)) => Some(Self::Float(*i as f64)),
            (Self::Text(t), Self::Text(_)) => Some(Self::Text(t.clone())),
            _ => None,
        }
    }
}

/// One configurable setting discovered from `config.defaults.toml` (or `fablex.toml`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigField {
    /// Optional TOML table header (`None` for root keys, `Some("ui")` for `[ui]`).
    pub section: Option<String>,
    /// Setting key name.
    pub key: String,
    /// What the mod itself calls the setting, from its `config.ui.toml`.
    pub label: Option<String>,
    /// The range or choices from the mod's `config.ui.toml`.
    pub kind: Option<SettingKind>,
    /// Optional human-readable description extracted from preceding `#` comment lines.
    pub description: Option<String>,
    /// Default value from `config.defaults.toml`.
    pub default_value: ConfigValue,
    /// Current effective value (override if present, else `default_value`).
    pub current_value: ConfigValue,
    /// Effective value on disk when it was last read or saved.
    pub saved_value: ConfigValue,
}

impl ConfigField {
    /// Returns `true` when `current_value` differs from `default_value`.
    #[must_use]
    pub fn is_overridden(&self) -> bool {
        self.current_value != self.default_value
    }

    /// What to call the setting: the mod's own words, or else its key made readable.
    #[must_use]
    pub fn display_label(&self) -> String {
        match self.label.as_deref().map(str::trim) {
            Some(label) if !label.is_empty() => label.to_owned(),
            _ => readable_key(&self.key),
        }
    }

    /// Full qualified display key (`section.key` or `key`).
    #[must_use]
    pub fn qualified_key(&self) -> String {
        match &self.section {
            Some(sec) => format!("{sec}.{key}", key = self.key),
            None => self.key.clone(),
        }
    }
}

/// `damage_multiplier` as `Damage multiplier`.
#[must_use]
pub fn readable_key(key: &str) -> String {
    const SHORT: [&str; 12] =
        ["ai", "dlc", "fov", "fps", "hp", "hud", "id", "npc", "ui", "vr", "xp", "f10"];
    let words = key.split(['_', '-', '.', ' ']).filter(|w| !w.is_empty());
    let mut out = String::new();
    for word in words {
        let lower = word.to_ascii_lowercase();
        if out.is_empty() {
            let mut letters = word.chars();
            out = match letters.next() {
                _ if SHORT.contains(&lower.as_str()) => word.to_ascii_uppercase(),
                Some(first) => first.to_uppercase().chain(letters).collect(),
                None => String::new(),
            };
        } else {
            out.push(' ');
            let short = SHORT.contains(&lower.as_str());
            out.push_str(&if short { word.to_ascii_uppercase() } else { word.to_owned() });
        }
    }
    if out.is_empty() { key.to_owned() } else { out }
}

/// Takes names, explanations and limits from the mod's own settings menu, if it has one.
/// A broken one is ignored, like FableExt does.
fn apply_settings_menu(fields: &mut [ConfigField], mod_dir: &Path) {
    let Ok(Some(menu)) = ConfigUiDocument::load(mod_dir) else {
        return;
    };
    if !menu.validate_structure().is_empty() {
        return;
    }
    for field in fields {
        let Some(setting) = menu.setting(&field.qualified_key()) else {
            continue;
        };
        field.label = Some(setting.label.clone());
        if let Some(tooltip) = &setting.tooltip {
            field.description = Some(tooltip.clone());
        }
        field.kind = Some(setting.kind.clone());
    }
}

/// Loaded editable configuration for a single mod.
#[derive(Debug, Clone, PartialEq)]
pub struct ModConfigDocument {
    /// Target mod identifier.
    pub mod_id: String,
    /// Path to `<mod_dir>/config.defaults.toml`.
    pub defaults_path: PathBuf,
    /// Path to `FableExtMods/_config/<mod_id>.toml`.
    pub override_path: PathBuf,
    /// Ordered editable fields.
    pub fields: Vec<ConfigField>,
}

impl ModConfigDocument {
    /// Resets every field in memory back to its default value.
    pub fn reset_all_to_defaults(&mut self) {
        for field in &mut self.fields {
            field.current_value = field.default_value.clone();
        }
    }

    /// Marks every current value as the one on disk.
    pub fn mark_saved(&mut self) {
        for field in &mut self.fields {
            field.saved_value = field.current_value.clone();
        }
    }

    /// Returns `true` if any field currently differs from its default value.
    #[must_use]
    pub fn has_overrides(&self) -> bool {
        self.fields.iter().any(ConfigField::is_overridden)
    }
}

/// Loads `<mod_dir>/config.defaults.toml` merged with any existing player overrides in
/// `<mods_dir>/_config/<mod_id>.toml`.
///
/// Returns `Ok(None)` when the mod does not ship a `config.defaults.toml`.
pub fn load_mod_config(
    mods_dir: &Path,
    mod_id: &str,
    mod_dir: &Path,
) -> io::Result<Option<ModConfigDocument>> {
    let defaults_path = mod_dir.join("config.defaults.toml");
    if !defaults_path.is_file() {
        return Ok(None);
    }
    let defaults_raw = fs::read_to_string(&defaults_path)?;
    let mut fields = parse_defaults_toml(&defaults_raw);
    apply_settings_menu(&mut fields, mod_dir);

    let override_path = mods_dir.join("_config").join(format!("{mod_id}.toml"));
    if let Ok(override_raw) = fs::read_to_string(&override_path) {
        let overrides = parse_key_values(&override_raw);
        for field in &mut fields {
            let key = (field.section.clone(), field.key.clone());
            if let Some(ov) = overrides.get(&key) {
                if let Some(coerced) = ov.coerce_to_type(&field.default_value) {
                    field.saved_value = coerced.clone();
                    field.current_value = coerced;
                }
            }
        }
    }

    Ok(Some(ModConfigDocument {
        mod_id: mod_id.to_owned(),
        defaults_path,
        override_path,
        fields,
    }))
}

/// Parses a `config.defaults.toml` string into ordered [`ConfigField`] entries.
#[must_use]
pub fn parse_defaults_toml(content: &str) -> Vec<ConfigField> {
    let mut fields = Vec::new();
    let mut section: Option<String> = None;
    let mut pending_comments: Vec<String> = Vec::new();

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            pending_comments.clear();
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            let clean = comment.trim();
            if !clean.is_empty() {
                pending_comments.push(clean.to_owned());
            }
            continue;
        }
        if let Some(sec) = parse_section_header(trimmed) {
            section = Some(sec);
            pending_comments.clear();
            continue;
        }
        if let Some((key, value, inline_comment)) = parse_assignment(trimmed) {
            let mut desc_parts = std::mem::take(&mut pending_comments);
            if let Some(inline) = inline_comment {
                desc_parts.push(inline);
            }
            let description = (!desc_parts.is_empty()).then(|| desc_parts.join(" "));
            fields.push(ConfigField {
                section: section.clone(),
                key,
                label: None,
                kind: None,
                description,
                default_value: value.clone(),
                saved_value: value.clone(),
                current_value: value,
            });
        } else {
            pending_comments.clear();
        }
    }

    fields
}

/// Extracts `(section, key) -> ConfigValue` pairs from a TOML file.
#[must_use]
pub fn parse_key_values(content: &str) -> BTreeMap<(Option<String>, String), ConfigValue> {
    let mut map = BTreeMap::new();
    let mut section: Option<String> = None;
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(sec) = parse_section_header(trimmed) {
            section = Some(sec);
            continue;
        }
        if let Some((key, value, _)) = parse_assignment(trimmed) {
            map.insert((section.clone(), key), value);
        }
    }
    map
}

/// Saves `doc`'s values atomically into `doc.override_path`, preserving existing comments and
/// unrelated user keys.
pub fn save_mod_config(doc: &ModConfigDocument) -> io::Result<()> {
    let existing = fs::read_to_string(&doc.override_path).unwrap_or_default();
    let merged = merge_toml_preserving_comments(&existing, &doc.fields, &doc.mod_id);
    atomic_write_text(&doc.override_path, &merged)
}

/// Updates existing TOML text with `fields` while preserving user comments and unknown keys.
#[must_use]
pub fn merge_toml_preserving_comments(
    existing: &str,
    fields: &[ConfigField],
    mod_id: &str,
) -> String {
    let mut desired: BTreeMap<(Option<String>, String), &ConfigField> = BTreeMap::new();
    for field in fields {
        desired.insert((field.section.clone(), field.key.clone()), field);
    }

    let mut written: BTreeMap<(Option<String>, String), bool> = BTreeMap::new();
    let mut out_lines: Vec<String> = Vec::new();
    let mut current_section: Option<String> = None;

    for raw_line in existing.lines() {
        let trimmed = raw_line.trim();
        if let Some(sec) = parse_section_header(trimmed) {
            current_section = Some(sec);
            out_lines.push(raw_line.to_owned());
            continue;
        }
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((key, _, inline_comment)) = parse_assignment(trimmed) {
                let map_key = (current_section.clone(), key.clone());
                if let Some(field) = desired.get(&map_key) {
                    written.insert(map_key, true);
                    let mut line = format!("{key} = {}", field.current_value.to_toml_literal());
                    if let Some(comment) = inline_comment {
                        line.push_str(" # ");
                        line.push_str(&comment);
                    }
                    out_lines.push(line);
                    continue;
                }
            }
        }
        out_lines.push(raw_line.to_owned());
    }

    // Collect fields not yet present in `existing`.
    let mut remaining_root: Vec<&ConfigField> = Vec::new();
    let mut remaining_sections: BTreeMap<String, Vec<&ConfigField>> = BTreeMap::new();
    for field in fields {
        let map_key = (field.section.clone(), field.key.clone());
        if written.contains_key(&map_key) {
            continue;
        }
        // Only append keys that were actually changed (or all keys if file is brand new & any changed).
        if !field.is_overridden() && !existing.is_empty() {
            continue;
        }
        if existing.is_empty() && !field.is_overridden() {
            continue;
        }
        match &field.section {
            None => remaining_root.push(field),
            Some(sec) => remaining_sections.entry(sec.clone()).or_default().push(field),
        }
    }

    if out_lines.is_empty() && (!remaining_root.is_empty() || !remaining_sections.is_empty()) {
        out_lines.push(format!(
            "# Player overrides for {mod_id} (managed by Fable Mod Manager)."
        ));
    }

    if !remaining_root.is_empty() {
        // Insert root keys before the first `[section]` header if any exists.
        let insert_at = out_lines
            .iter()
            .position(|l| parse_section_header(l.trim()).is_some())
            .unwrap_or(out_lines.len());
        let additions: Vec<String> = remaining_root
            .into_iter()
            .map(|f| format!("{} = {}", f.key, f.current_value.to_toml_literal()))
            .collect();
        out_lines.splice(insert_at..insert_at, additions);
    }

    for (sec, sec_fields) in remaining_sections {
        // Append under existing section if present, else create a new section block at end.
        if let Some(sec_pos) = out_lines
            .iter()
            .position(|l| parse_section_header(l.trim()).as_deref() == Some(sec.as_str()))
        {
            let mut insert_at = sec_pos + 1;
            while insert_at < out_lines.len()
                && parse_section_header(out_lines[insert_at].trim()).is_none()
            {
                insert_at += 1;
            }
            let additions: Vec<String> = sec_fields
                .into_iter()
                .map(|f| format!("{} = {}", f.key, f.current_value.to_toml_literal()))
                .collect();
            out_lines.splice(insert_at..insert_at, additions);
        } else {
            if !out_lines.is_empty() && !out_lines.last().is_some_and(String::is_empty) {
                out_lines.push(String::new());
            }
            out_lines.push(format!("[{sec}]"));
            for f in sec_fields {
                out_lines.push(format!("{} = {}", f.key, f.current_value.to_toml_literal()));
            }
        }
    }

    if out_lines.is_empty() {
        return format!(
            "# Player overrides for {mod_id} (all settings currently at defaults).\n"
        );
    }
    let mut result = out_lines.join("\n");
    result.push('\n');
    result
}

/// Atomically writes UTF-8 text to `target` using a sibling temp file + sync + rename.
pub(crate) fn atomic_write_text(target: &Path, text: &str) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let tmp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let res = (|| {
        file.write_all(text.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn parse_section_header(trimmed: &str) -> Option<String> {
    let without_comment = strip_inline_comment(trimmed).0.trim();
    if without_comment.starts_with('[')
        && without_comment.ends_with(']')
        && !without_comment.starts_with("[[")
    {
        let inner = without_comment[1..without_comment.len() - 1].trim();
        if !inner.is_empty() && !inner.contains(['\n', '\r']) {
            return Some(inner.to_owned());
        }
    }
    None
}

fn parse_assignment(trimmed: &str) -> Option<(String, ConfigValue, Option<String>)> {
    let (code_part, inline_comment) = strip_inline_comment(trimmed);
    let (raw_key, raw_val) = code_part.split_once('=')?;
    let key = raw_key.trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let val_str = raw_val.trim();
    let value = parse_value(val_str)?;
    Some((key.to_owned(), value, inline_comment))
}

fn strip_inline_comment(line: &str) -> (&str, Option<String>) {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double && ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '#' && !in_double && !in_single {
            let comment = line[idx + 1..].trim();
            let note = (!comment.is_empty()).then(|| comment.to_owned());
            return (&line[..idx], note);
        }
    }
    (line, None)
}

fn parse_value(raw: &str) -> Option<ConfigValue> {
    if raw == "true" {
        return Some(ConfigValue::Bool(true));
    }
    if raw == "false" {
        return Some(ConfigValue::Bool(false));
    }
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        return parse_double_quoted(&raw[1..raw.len() - 1]).map(ConfigValue::Text);
    }
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        return Some(ConfigValue::Text(raw[1..raw.len() - 1].to_owned()));
    }
    let clean_num = raw.replace('_', "");
    if let Ok(i) = clean_num.parse::<i64>() {
        return Some(ConfigValue::Int(i));
    }
    if let Ok(f) = clean_num.parse::<f64>() {
        if f.is_finite() {
            return Some(ConfigValue::Float(f));
        }
    }
    None
}

fn parse_double_quoted(inner: &str) -> Option<String> {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn format_toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_merges_overrides_and_preserves_comments_and_unknown_keys() {
        let defaults = r#"
# Hero Boost settings.
god_mode = true
damage_multiplier = 2.0
potions = 3

[ui]
# Show HUD indicator
label = "Bowerstone"
"#;
        let mut fields = parse_defaults_toml(defaults);
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].key, "god_mode");
        assert_eq!(fields[0].default_value, ConfigValue::Bool(true));
        assert_eq!(fields[1].default_value, ConfigValue::Float(2.0));
        assert_eq!(fields[2].default_value, ConfigValue::Int(3));
        assert_eq!(fields[3].section.as_deref(), Some("ui"));
        assert_eq!(
            fields[3].default_value,
            ConfigValue::Text("Bowerstone".to_owned())
        );

        let existing = r#"# My custom notes
god_mode = true # keep this comment
custom_user_key = "preserve me"
"#;
        fields[0].current_value = ConfigValue::Bool(false);
        fields[3].current_value = ConfigValue::Text("Oakvale".to_owned());

        let merged = merge_toml_preserving_comments(existing, &fields, "first-lua-mod");
        assert!(merged.contains("# My custom notes"));
        assert!(merged.contains("god_mode = false # keep this comment"));
        assert!(merged.contains("custom_user_key = \"preserve me\""));
        assert!(merged.contains("[ui]\nlabel = \"Oakvale\""));
    }

    #[test]
    fn settings_use_the_mods_own_names_or_a_readable_key() {
        for (key, label) in [
            ("damage_multiplier", "Damage multiplier"),
            ("god_mode", "God mode"),
            ("hud_scale", "HUD scale"),
            ("maxNPC", "MaxNPC"),
            ("show_npc-names", "Show NPC names"),
            ("___", "___"),
        ] {
            assert_eq!(readable_key(key), label);
        }
        let dir = std::env::temp_dir().join(format!("fmm-menu-{}", std::process::id()));
        fs::create_dir_all(dir.join("mod")).unwrap();
        fs::write(dir.join("mod/config.defaults.toml"), "[hud]\nscale = 1.5\nshow_all = true\n").unwrap();
        let menu = |text: &str| fs::write(dir.join("mod/config.ui.toml"), text).unwrap();
        menu("schema_version = 1\n[[pages]]\nid = \"a\"\nlabel = \"A\"\n[[pages.sections]]\nid = \"b\"\nlabel = \"B\"\n[[pages.sections.settings]]\nkey = \"hud.scale\"\ntype = \"float\"\nlabel = \"Size of the HUD\"\ntooltip = \"How large it is.\"\nmin = 0.5\nmax = 3.0\n");
        let doc = load_mod_config(&dir, "mod", &dir.join("mod")).unwrap().unwrap();
        assert_eq!(doc.fields[0].display_label(), "Size of the HUD");
        assert_eq!(doc.fields[0].description.as_deref(), Some("How large it is."));
        assert!(matches!(doc.fields[0].kind, Some(SettingKind::Float { min, .. }) if min == 0.5));
        assert_eq!(doc.fields[1].display_label(), "Show all");
        // A menu that can't be read leaves the settings usable.
        menu("not a menu");
        let doc = load_mod_config(&dir, "mod", &dir.join("mod")).unwrap().unwrap();
        assert_eq!(doc.fields[0].display_label(), "Scale");
        let _ = fs::remove_dir_all(&dir);
    }
}
