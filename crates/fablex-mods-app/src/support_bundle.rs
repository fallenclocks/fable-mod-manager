//! Privacy-scrubbed Support Bundle generator for Discord/GitHub troubleshooting reports.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fablex_cli::commands::doctor::{format_report_text, run_doctor, DoctorOptions};
use fablex_cli::ModManager;
use fablex_install::{list_mods, read_load_order_ids};

use crate::bootstrap;
use crate::config_editor::atomic_write_text;
use crate::f10_bridge;
use crate::log_viewer::{self, LogLevel};
use crate::update_shield::GameUpdateStatus;
use crate::updater::Version;

/// Generates a diagnostic text report with personal user paths scrubbed.
#[must_use]
pub fn generate_support_bundle(
    game_dir: Option<&Path>,
    mods_dir: Option<&Path>,
    id_table_status: &str,
    game_update_status: &GameUpdateStatus,
    conflict_count: usize,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== Fable Mod Manager Support Bundle ===");
    let _ = writeln!(out, "Manager version: {}", Version::running().label());
    let _ = writeln!(out, "FableExt CLI:    {}", fablex_cli::CLI_VERSION);
    let _ = writeln!(out, "ID table status: {id_table_status}");
    let _ = writeln!(
        out,
        "Game folder:     {}",
        game_dir.map_or_else(|| "(none)".to_owned(), |p| p.display().to_string())
    );
    if let Some(dir) = game_dir {
        let _ = writeln!(out, "Install status:  {:?}", bootstrap::inspect(dir));
    }
    let _ = writeln!(out, "Update shield:   {game_update_status:?}");
    let _ = writeln!(out, "File conflicts:  {conflict_count}");
    let _ = writeln!(out);

    if let Some(mods) = mods_dir {
        if let Ok(rep) = list_mods(mods) {
            let _ = writeln!(
                out,
                "--- Installed Mods ({}, game_running={}, load_order={}) ---",
                rep.mods.len(),
                rep.game_running,
                rep.load_order_present
            );
            for m in &rep.mods {
                let managed = if m.managed_by_installer {
                    "managed"
                } else {
                    "external"
                };
                let _ = writeln!(
                    out,
                    "- {} v{} [{}] [{}] ({managed})",
                    m.mod_id,
                    m.version,
                    m.trust_level.display_label(),
                    m.state.short_label()
                );
            }
            let _ = writeln!(out);
        }

        if let Some(order) = read_load_order_ids(mods) {
            let _ = writeln!(out, "--- Explicit Load Order ({}) ---", order.len());
            for (idx, id) in order.iter().enumerate() {
                let _ = writeln!(out, "{:3}. {id}", idx + 1);
            }
            let _ = writeln!(out);
        }

        let bridge = f10_bridge::inspect_runtime_bridge(mods);
        let _ = writeln!(out, "--- Runtime Bridge & F10 Exclusions ---");
        let _ = writeln!(
            out,
            "fablex.toml present={}, overlay_enabled={:?}, recon={:?}",
            bridge.fablex_toml_present, bridge.overlay_enabled, bridge.recon_enabled
        );
        if !bridge.f10_disabled.is_empty() {
            let ids: Vec<&str> = bridge.f10_disabled.iter().map(String::as_str).collect();
            let _ = writeln!(out, "F10 disabled_mods.toml: {}", ids.join(", "));
        }
        let _ = writeln!(out);

        let recent_issues: Vec<_> = log_viewer::read_recent_entries(mods, 300)
            .into_iter()
            .filter(|e| e.level >= LogLevel::Warn)
            .rev()
            .take(40)
            .collect();
        let _ = writeln!(out, "--- Recent Runtime Warnings/Errors ({}) ---", recent_issues.len());
        for entry in recent_issues.into_iter().rev() {
            let mod_tag = entry.mod_id.as_deref().unwrap_or("-");
            let code_tag = entry.code.as_deref().unwrap_or("-");
            let _ = writeln!(
                out,
                "[{}] [{mod_tag}] [{code_tag}] {}",
                entry.level.label(),
                entry.message
            );
        }
        let _ = writeln!(out);
    }

    let doc = run_doctor(&DoctorOptions {
        game_dir: game_dir.map(Path::to_path_buf),
        mods_dir: mods_dir.map(Path::to_path_buf),
        exe: None,
        mod_manager: Some(ModManager::Auto),
        no_hash: true,
        reset_asset_strikes: false,
    });
    let _ = writeln!(out, "--- FableExt Doctor ---");
    out.push_str(&format_report_text(&doc));

    scrub_personal_paths(&out)
}

/// Writes the scrubbed support bundle atomically to `FableExtMods/_runtime/fmm-support-bundle.txt`.
pub fn export_support_bundle(mods_dir: &Path, bundle_text: &str) -> std::io::Result<PathBuf> {
    let target = mods_dir.join("_runtime").join("fmm-support-bundle.txt");
    atomic_write_text(&target, bundle_text)?;
    Ok(target)
}

/// Scrubs Windows user profile paths and usernames from diagnostic text.
#[must_use]
pub fn scrub_personal_paths(text: &str) -> String {
    let mut scrubbed = text.to_owned();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            scrubbed = replace_case_insensitive(&scrubbed, &local, "%LOCALAPPDATA%");
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.is_empty() {
            scrubbed = replace_case_insensitive(&scrubbed, &profile, r"C:\Users\<USER>");
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        if user.len() >= 3 {
            let pattern_bs = format!(r"\Users\{user}");
            scrubbed = replace_case_insensitive(&scrubbed, &pattern_bs, r"\Users\<USER>");
            let pattern_fs = format!("/Users/{user}");
            scrubbed = replace_case_insensitive(&scrubbed, &pattern_fs, "/Users/<USER>");
        }
    }
    scrubbed
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_owned();
    }
    let lower_hay = haystack.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    let mut result = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    while let Some(pos) = lower_hay[cursor..].find(&lower_needle) {
        let abs = cursor + pos;
        result.push_str(&haystack[cursor..abs]);
        result.push_str(replacement);
        cursor = abs + needle.len();
    }
    result.push_str(&haystack[cursor..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_the_running_version_and_says_if_it_is_a_test_build() {
        let text =
            generate_support_bundle(None, None, "none", &GameUpdateStatus::NoExecutable, 0);
        assert!(text.contains(&format!("Manager version: {}\n", Version::running().label())), "{text}");
    }

    #[test]
    fn scrubs_user_paths_case_insensitively() {
        let input = r"Path: c:\users\AliceExample\AppData\Local\FableModManager";
        let scrubbed = replace_case_insensitive(
            input,
            r"C:\Users\AliceExample",
            r"C:\Users\<USER>",
        );
        assert_eq!(
            scrubbed,
            r"Path: C:\Users\<USER>\AppData\Local\FableModManager"
        );
    }
}
