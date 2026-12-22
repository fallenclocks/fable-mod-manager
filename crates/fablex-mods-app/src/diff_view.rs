//! Built-in Conflict Line Diff engine and safe Read-Only Text / Script File Preview.
//!
//! Pure Rust with zero external dependencies; detects binary files cleanly and caps reads to
//! `256 KiB` so large textures/meshes never stall the UI.

use std::fs;
use std::path::Path;

/// Maximum text file size loaded for preview or line diffing (`256 KiB`).
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// Maximum lines fed into exact LCS diffing (falls back to clean summary diff beyond this).
const MAX_LCS_LINES: usize = 600;

/// Kind of line in a unified conflict diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    /// Unchanged context line present in both files.
    Context,
    /// Line present only in the overridden (left) mod.
    Removed,
    /// Line present only in the winning (right) mod.
    Added,
}

/// One rendered line inside a [`FileDiffResult`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// Context / Removed / Added classification.
    pub kind: DiffLineKind,
    /// Line number in the overridden (left) file, if applicable.
    pub left_no: Option<usize>,
    /// Line number in the winning (right) file, if applicable.
    pub right_no: Option<usize>,
    /// Text content (without trailing newline).
    pub text: String,
}

/// Complete comparison result between two conflicting mod files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiffResult {
    /// Relative path inside the mod folder (e.g. `scripts/init.lua`).
    pub rel_path: String,
    /// Overridden (earlier priority) mod label.
    pub left_label: String,
    /// Winning (later priority) mod label.
    pub right_label: String,
    /// Byte size of the overridden file.
    pub left_bytes: u64,
    /// Byte size of the winning file.
    pub right_bytes: u64,
    /// `true` if either file is binary or exceeds the text preview cap.
    pub is_binary: bool,
    /// `true` if both files have identical byte contents.
    pub identical: bool,
    /// Line-by-line diff entries (populated when `!is_binary`).
    pub lines: Vec<DiffLine>,
    /// Count of added lines.
    pub added_count: usize,
    /// Count of removed lines.
    pub removed_count: usize,
}

/// Read-only preview of a single mod text/script/config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPreview {
    /// Owning mod ID.
    pub mod_id: String,
    /// Relative path inside the mod folder.
    pub rel_path: String,
    /// Total file size on disk.
    pub size_bytes: u64,
    /// `true` if the file was truncated at [`MAX_TEXT_BYTES`].
    pub truncated: bool,
    /// `true` if the file appears to be binary rather than UTF-8 text.
    pub is_binary: bool,
    /// UTF-8 text content (empty when `is_binary` is `true`).
    pub content: String,
}

/// Returns `true` if `rel_path` has a common text/script/config extension previewable in-app.
#[must_use]
pub fn is_previewable_text_ext(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    [
        ".lua", ".toml", ".json", ".txt", ".md", ".ini", ".cfg", ".xml", ".yaml", ".yml",
        ".patch", ".csv",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Reads a mod file safely for read-only in-app preview.
pub fn read_text_preview(mod_id: &str, rel_path: &str, path: &Path) -> Result<TextPreview, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Could not read file: {e}"))?;
    let size_bytes = meta.len();
    let bytes = fs::read(path).map_err(|e| format!("Could not read file: {e}"))?;
    let truncated = bytes.len() > MAX_TEXT_BYTES;
    let slice = &bytes[..bytes.len().min(MAX_TEXT_BYTES)];
    let is_binary = slice.contains(&0) || std::str::from_utf8(slice).is_err();

    Ok(TextPreview {
        mod_id: mod_id.to_owned(),
        rel_path: rel_path.to_owned(),
        size_bytes,
        truncated,
        is_binary,
        content: if is_binary {
            String::new()
        } else {
            String::from_utf8_lossy(slice).into_owned()
        },
    })
}

/// Computes a unified color-coded line diff between `left_path` (overridden) and `right_path`
/// (winning mod).
pub fn compare_mod_files(
    rel_path: &str,
    left_label: &str,
    left_path: &Path,
    right_label: &str,
    right_path: &Path,
) -> Result<FileDiffResult, String> {
    let left_raw = fs::read(left_path).map_err(|e| format!("Could not read {left_label}: {e}"))?;
    let right_raw =
        fs::read(right_path).map_err(|e| format!("Could not read {right_label}: {e}"))?;
    let left_bytes = left_raw.len() as u64;
    let right_bytes = right_raw.len() as u64;
    let identical = left_raw == right_raw;

    let too_large = left_raw.len() > MAX_TEXT_BYTES || right_raw.len() > MAX_TEXT_BYTES;
    let is_binary = too_large
        || left_raw.contains(&0)
        || right_raw.contains(&0)
        || std::str::from_utf8(&left_raw).is_err()
        || std::str::from_utf8(&right_raw).is_err();

    if is_binary {
        return Ok(FileDiffResult {
            rel_path: rel_path.to_owned(),
            left_label: left_label.to_owned(),
            right_label: right_label.to_owned(),
            left_bytes,
            right_bytes,
            is_binary: true,
            identical,
            lines: Vec::new(),
            added_count: 0,
            removed_count: 0,
        });
    }

    let left_text = String::from_utf8_lossy(&left_raw);
    let right_text = String::from_utf8_lossy(&right_raw);
    let lines = compute_line_diff(&left_text, &right_text);
    let added_count = lines
        .iter()
        .filter(|l| l.kind == DiffLineKind::Added)
        .count();
    let removed_count = lines
        .iter()
        .filter(|l| l.kind == DiffLineKind::Removed)
        .count();

    Ok(FileDiffResult {
        rel_path: rel_path.to_owned(),
        left_label: left_label.to_owned(),
        right_label: right_label.to_owned(),
        left_bytes,
        right_bytes,
        is_binary: false,
        identical,
        lines,
        added_count,
        removed_count,
    })
}

/// Computes an exact LCS line diff between `left` and `right` (with a fast linear fallback when
/// either file exceeds [`MAX_LCS_LINES`]).
#[must_use]
pub fn compute_line_diff(left: &str, right: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = left.lines().collect();
    let b: Vec<&str> = right.lines().collect();

    if a.len() > MAX_LCS_LINES || b.len() > MAX_LCS_LINES {
        return fallback_line_diff(&a, &b);
    }

    let n = a.len();
    let m = b.len();
    let cols = m + 1;
    let mut dp = vec![0u32; (n + 1) * cols];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * cols + j] = if a[i] == b[j] {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut out = Vec::with_capacity(n + m);
    let mut i = 0usize;
    let mut j = 0usize;
    while i < n && j < m {
        if a[i] == b[j] {
            out.push(DiffLine {
                kind: DiffLineKind::Context,
                left_no: Some(i + 1),
                right_no: Some(j + 1),
                text: a[i].to_owned(),
            });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
            out.push(DiffLine {
                kind: DiffLineKind::Removed,
                left_no: Some(i + 1),
                right_no: None,
                text: a[i].to_owned(),
            });
            i += 1;
        } else {
            out.push(DiffLine {
                kind: DiffLineKind::Added,
                left_no: None,
                right_no: Some(j + 1),
                text: b[j].to_owned(),
            });
            j += 1;
        }
    }
    while i < n {
        out.push(DiffLine {
            kind: DiffLineKind::Removed,
            left_no: Some(i + 1),
            right_no: None,
            text: a[i].to_owned(),
        });
        i += 1;
    }
    while j < m {
        out.push(DiffLine {
            kind: DiffLineKind::Added,
            left_no: None,
            right_no: Some(j + 1),
            text: b[j].to_owned(),
        });
        j += 1;
    }
    out
}

fn fallback_line_diff(a: &[&str], b: &[&str]) -> Vec<DiffLine> {
    let mut out = Vec::new();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        match (a.get(i), b.get(i)) {
            (Some(la), Some(lb)) if la == lb => out.push(DiffLine {
                kind: DiffLineKind::Context,
                left_no: Some(i + 1),
                right_no: Some(i + 1),
                text: (*la).to_owned(),
            }),
            (Some(la), Some(lb)) => {
                out.push(DiffLine {
                    kind: DiffLineKind::Removed,
                    left_no: Some(i + 1),
                    right_no: None,
                    text: (*la).to_owned(),
                });
                out.push(DiffLine {
                    kind: DiffLineKind::Added,
                    left_no: None,
                    right_no: Some(i + 1),
                    text: (*lb).to_owned(),
                });
            }
            (Some(la), None) => out.push(DiffLine {
                kind: DiffLineKind::Removed,
                left_no: Some(i + 1),
                right_no: None,
                text: (*la).to_owned(),
            }),
            (None, Some(lb)) => out.push(DiffLine {
                kind: DiffLineKind::Added,
                left_no: None,
                right_no: Some(i + 1),
                text: (*lb).to_owned(),
            }),
            (None, None) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn computes_exact_line_diff_and_detects_binary_files() {
        let lines = compute_line_diff("a\nb\nc\n", "a\nB\nc\nd\n");
        assert!(lines.iter().any(|l| l.kind == DiffLineKind::Removed && l.text == "b"));
        assert!(lines.iter().any(|l| l.kind == DiffLineKind::Added && l.text == "B"));
        assert!(lines.iter().any(|l| l.kind == DiffLineKind::Added && l.text == "d"));

        let tmp = TempDir::new().unwrap();
        let left = tmp.path().join("a.dds");
        let right = tmp.path().join("b.dds");
        fs::write(&left, b"DDS \0\x01\x02").unwrap();
        fs::write(&right, b"DDS \0\x01\x03").unwrap();
        let diff = compare_mod_files("assets/hero.dds", "mod_a", &left, "mod_b", &right).unwrap();
        assert!(diff.is_binary);
        assert!(!diff.identical);
    }

    #[test]
    fn previews_utf8_script_file() {
        let tmp = TempDir::new().unwrap();
        let f = tmp.path().join("init.lua");
        fs::write(&f, "print('hello albion')\n").unwrap();
        let prev = read_text_preview("mod_a", "scripts/init.lua", &f).unwrap();
        assert!(!prev.is_binary);
        assert!(prev.content.contains("hello albion"));
    }
}
