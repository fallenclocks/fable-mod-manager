//! Zero-dependency reader and filter for `fablex.jsonl` / `fablex.log`.
//!
//! Turns structured runtime logs into clean, searchable entries that can be
//! displayed in an in-app panel instead of launching an external JSONL viewer.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// Severity level normalized across JSONL and plain-text logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Verbose debug or trace event.
    Debug,
    /// Normal informational message.
    Info,
    /// Non-fatal warning event.
    Warn,
    /// Error, fatal, or critical failure.
    Error,
}

impl LogLevel {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "error" | "err" | "fatal" | "critical" => Self::Error,
            "warn" | "warning" => Self::Warn,
            "debug" | "trace" => Self::Debug,
            _ => Self::Info,
        }
    }

    /// Short display tag for log badges.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "Error",
            Self::Warn => "Warning",
            Self::Info => "Info",
            Self::Debug => "Debug",
        }
    }
}

/// A single human-readable log entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// Optional timestamp string from JSONL (`timestamp` / `ts`).
    pub timestamp: Option<String>,
    /// Normalized log severity.
    pub level: LogLevel,
    /// Optional offending or emitting mod identifier (`mod_id` / `mod`).
    pub mod_id: Option<String>,
    /// Optional diagnostic FX error/warning code (`code`).
    pub code: Option<String>,
    /// Human-readable log message.
    pub message: String,
}

/// Active filters for the in-app log panel.
#[derive(Debug, Clone, Default)]
pub struct LogFilter {
    /// Minimum severity to include (`None` includes all levels).
    pub min_level: Option<LogLevel>,
    /// Case-insensitive substring matched against message, `mod_id`, and `code`.
    pub query: String,
    /// Optional exact `mod_id` filter.
    pub mod_id: Option<String>,
}

impl LogFilter {
    /// Returns true if `entry` matches all active filter constraints.
    #[must_use]
    pub fn matches(&self, entry: &LogEntry) -> bool {
        if let Some(min) = self.min_level {
            if entry.level < min {
                return false;
            }
        }
        if let Some(ref target) = self.mod_id {
            if entry.mod_id.as_deref() != Some(target.as_str()) {
                return false;
            }
        }
        let q = self.query.trim();
        if !q.is_empty() {
            let needle = q.to_ascii_lowercase();
            let in_msg = entry.message.to_ascii_lowercase().contains(&needle);
            let in_mod = entry
                .mod_id
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains(&needle));
            let in_code = entry
                .code
                .as_deref()
                .is_some_and(|c| c.to_ascii_lowercase().contains(&needle));
            return in_msg || in_mod || in_code;
        }
        true
    }
}

/// Resolve the active log file under `mods_dir/_runtime/logs/` (`fablex.jsonl` or `fablex.log`).
#[must_use]
pub fn resolve_log_file(mods_dir: &Path) -> Option<PathBuf> {
    let logs = mods_dir.join("_runtime").join("logs");
    let jsonl = logs.join("fablex.jsonl");
    if jsonl.is_file() {
        return Some(jsonl);
    }
    let plain = logs.join("fablex.log");
    if plain.is_file() {
        return Some(plain);
    }
    None
}

/// Parse one line from `fablex.jsonl` (falling back to plain text if not JSON).
#[must_use]
pub fn parse_line(line: &str) -> Option<LogEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        let level = field(trimmed, "level")
            .or_else(|| field(trimmed, "severity"))
            .map(|s| LogLevel::parse(&s))
            .unwrap_or(LogLevel::Info);
        let message = field(trimmed, "message")
            .or_else(|| field(trimmed, "msg"))
            .or_else(|| field(trimmed, "summary"))
            .unwrap_or_else(|| trimmed.to_owned());
        return Some(LogEntry {
            timestamp: field(trimmed, "timestamp").or_else(|| field(trimmed, "ts")),
            level,
            mod_id: field(trimmed, "mod_id").or_else(|| field(trimmed, "mod")),
            code: field(trimmed, "code"),
            message,
        });
    }

    let upper = trimmed.to_ascii_uppercase();
    let level = if upper.contains("[ERROR]") || upper.contains(" ERROR ") {
        LogLevel::Error
    } else if upper.contains("[WARN]") || upper.contains(" WARN ") {
        LogLevel::Warn
    } else if upper.contains("[DEBUG]") || upper.contains(" DEBUG ") {
        LogLevel::Debug
    } else {
        LogLevel::Info
    };
    Some(LogEntry {
        timestamp: None,
        level,
        mod_id: None,
        code: None,
        message: trimmed.to_owned(),
    })
}

/// Read the most recent `max_entries` from `fablex.jsonl` (falling back to `fablex.log`).
#[must_use]
pub fn read_recent_entries(mods_dir: &Path, max_entries: usize) -> Vec<LogEntry> {
    let Some(source) = resolve_log_file(mods_dir) else {
        return Vec::new();
    };
    let Ok(file) = File::open(source) else {
        return Vec::new();
    };
    let mut ring = std::collections::VecDeque::with_capacity(max_entries.min(2048));
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if let Some(entry) = parse_line(&line) {
            if max_entries > 0 && ring.len() == max_entries {
                ring.pop_front();
            }
            ring.push_back(entry);
        }
    }
    ring.into_iter().collect()
}

fn field(json: &str, name: &str) -> Option<String> {
    let needle = format!("\"{name}\"");
    let idx = json.find(&needle)?;
    let after_key = json[idx + needle.len()..].trim_start();
    let after_colon = after_key.strip_prefix(':')?.trim_start();
    let mut chars = after_colon.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => break,
            }
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jsonl_and_filters_by_level_mod_and_query() {
        let e = parse_line(
            r#"{"ts":"12:00:01","level":"error","mod_id":"cool_mod","code":"FX-E012","message":"Missing \"init.lua\""}"#,
        )
        .unwrap();
        assert_eq!(e.level, LogLevel::Error);
        assert_eq!(e.mod_id.as_deref(), Some("cool_mod"));
        assert_eq!(e.code.as_deref(), Some("FX-E012"));
        assert_eq!(e.message, "Missing \"init.lua\"");

        let info = parse_line(r#"{"level":"info","message":"Loaded"}"#).unwrap();
        let filter = LogFilter {
            min_level: Some(LogLevel::Warn),
            query: "fx-e012".to_owned(),
            mod_id: Some("cool_mod".to_owned()),
        };
        assert!(filter.matches(&e));
        assert!(!filter.matches(&info));
    }

    #[test]
    fn parses_plain_text_fallback() {
        let e = parse_line("2026-12-20 [WARN] Slow hook detected").unwrap();
        assert_eq!(e.level, LogLevel::Warn);
        assert!(e.message.contains("Slow hook"));
    }
}
