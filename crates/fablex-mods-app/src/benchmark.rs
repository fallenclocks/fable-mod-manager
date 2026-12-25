//! Load times measured on this PC, plus facts counted from each mod's files and the game log.
//!
//! Nothing here predicts how the game will run. The report holds:
//! 1. **Measured times** for reading `manifest.json` files, working out the load order, finding
//!    file conflicts and reading the active mods' files from disk.
//! 2. **Counted facts** per mod: size on disk, scripts, per-frame script hooks, native DLLs.
//! 3. **Logged events** from `FableExtMods/_runtime/logs/fablex.jsonl` (`FX-W410` slow scripts and
//!    `FX-E402` stopped scripts) when present.

use crate::wording::count;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::Instant;

use fablex_install::{utc_rfc3339_now, ModListEntry};
use fablex_scene::{
    discover_mods_dir_with_options, LoadOrderSolver, ManifestParseOptions, ModTrustLevel,
    SolveOptions,
};

use crate::conflicts::{self, ConflictReport, ConflictScanMod, HIDDEN_SUFFIX};
use crate::log_viewer::LogEntry;
use crate::mod_insights::format_bytes;

/// Maximum asset bytes actively read during the local disk-streaming micro-benchmark (`128 MiB`)
/// so huge 4K texture packs still complete in a fraction of a second.
const MAX_STREAM_SAMPLE_BYTES: u64 = 128 * 1024 * 1024;

/// Times measured on this PC.
#[derive(Debug, Clone, PartialEq)]
pub struct StartupBenchmarkTimings {
    /// Time to discover and strictly parse all `manifest.json` files (ms).
    pub manifest_scan_ms: f64,
    /// Time for `fablex-scene` to resolve dependency edges & load order (ms).
    pub scene_solve_ms: f64,
    /// Time to scan all active files for conflicts (ms).
    pub conflict_scan_ms: f64,
    /// Wall-clock time spent sequentially streaming active mod bytes from disk (ms).
    pub disk_stream_ms: f64,
    /// Actual bytes read during the disk-streaming benchmark (capped at `128 MiB`).
    pub bytes_streamed: u64,
    /// Total active mod bytes on disk across all enabled mods.
    pub total_active_disk_bytes: u64,
    /// Measured sequential read speed of the drive hosting `FableExtMods/` (MB/s).
    pub disk_read_mb_s: f64,
}

/// Counted facts about one installed mod.
#[derive(Debug, Clone, PartialEq)]
pub struct ModLoadFacts {
    /// Mod identifier.
    pub mod_id: String,
    /// Display name.
    pub name: String,
    /// Whether this mod is currently enabled.
    pub enabled: bool,
    /// Raw file footprint on disk in bytes.
    pub disk_bytes: u64,
    /// Number of `.lua` script files shipped by this mod.
    pub lua_script_count: usize,
    /// Per-frame / interval Lua hooks found in the scripts (`on_tick`, `fablex.every`, etc.).
    pub hot_tick_hooks: usize,
    /// Number of `.patch.json`, quest, or spatial JSON files.
    pub patch_file_count: usize,
    /// `true` if FableExt loads a DLL of this mod (`ModTrustLevel::Native`).
    pub has_native_dll: bool,
    /// `true` if this mod uses `GameMemoryAccess` (`requires_ids`).
    pub has_game_memory: bool,
    /// Number of contested files involving this mod.
    pub conflict_files: usize,
    /// Slow or stopped script events (`FX-W410` / `FX-E402`) logged for this mod.
    pub observed_slow_events: usize,
    /// The facts above in short plain phrases.
    pub notes: Vec<String>,
}

/// Measured load times and per-mod facts.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkReport {
    /// UTC RFC-3339 timestamp of the measurement.
    pub ran_at: String,
    /// Number of enabled mods.
    pub active_mods: usize,
    /// Total installed mods (including disabled).
    pub total_mods: usize,
    /// Slow or stopped script events logged for enabled mods.
    pub observed_log_warnings: usize,
    /// Times measured on this PC.
    pub timings: StartupBenchmarkTimings,
    /// Per-mod facts: enabled mods first, then logged problems, then size.
    pub per_mod: Vec<ModLoadFacts>,
}

/// Measures load times for `mods_dir` and counts facts about every mod in `entries`.
#[must_use]
pub fn run_self_benchmark(
    mods_dir: &Path,
    entries: &[ModListEntry],
    conflicts_report: &ConflictReport,
    logs: &[LogEntry],
) -> BenchmarkReport {
    // 1. Measured manifest discovery latency
    let t_discover = Instant::now();
    let discovered =
        discover_mods_dir_with_options(mods_dir, &ManifestParseOptions::strict()).ok();
    let manifest_scan_ms = t_discover.elapsed().as_secs_f64() * 1000.0;

    // 2. Measured fablex-scene DAG & load-order solver latency
    let t_solve = Instant::now();
    if let Some(disc) = discovered {
        let _ = LoadOrderSolver::solve(
            &disc.candidates,
            disc.diagnostics,
            &SolveOptions::default(),
        );
    }
    let scene_solve_ms = t_solve.elapsed().as_secs_f64() * 1000.0;

    // 3. Measured conflict scan latency
    let t_conflict = Instant::now();
    let scan_inputs: Vec<ConflictScanMod> = entries
        .iter()
        .map(|m| ConflictScanMod {
            mod_id: m.mod_id.clone(),
            path: m.path.clone(),
            enabled: !m.player_off,
        })
        .collect();
    let fresh_conflicts = conflicts::analyze_conflicts(&scan_inputs);
    let conflict_scan_ms = t_conflict.elapsed().as_secs_f64() * 1000.0;
    let active_conflicts = if conflicts_report.per_mod.is_empty() && !fresh_conflicts.per_mod.is_empty()
    {
        &fresh_conflicts
    } else {
        conflicts_report
    };

    // 4. Measured sequential disk read benchmark across enabled mod files
    let (disk_stream_ms, bytes_streamed, total_active_disk_bytes) =
        benchmark_active_disk_stream(entries);
    let disk_read_mb_s = if bytes_streamed > 0 && disk_stream_ms > 0.001 {
        (bytes_streamed as f64 / (1024.0 * 1024.0)) / (disk_stream_ms / 1000.0)
    } else {
        0.0
    };

    // 5. Correlate runtime log warnings (`FX-W410`, `FX-E402`, slow/overrun/timeout)
    let log_warnings_by_mod = count_runtime_slow_events(logs);

    // 6. Per-mod facts
    let mut per_mod: Vec<ModLoadFacts> = entries
        .iter()
        .map(|entry| {
            let conflict_files = active_conflicts
                .per_mod
                .get(&entry.mod_id)
                .map_or(0, |s| s.conflicts.len());
            let observed_slow = log_warnings_by_mod.get(&entry.mod_id).copied().unwrap_or(0);
            collect_mod_facts(entry, conflict_files, observed_slow)
        })
        .collect();

    per_mod.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| b.observed_slow_events.cmp(&a.observed_slow_events))
            .then_with(|| b.disk_bytes.cmp(&a.disk_bytes))
            .then_with(|| a.mod_id.cmp(&b.mod_id))
    });

    let active = || per_mod.iter().filter(|m| m.enabled);
    BenchmarkReport {
        ran_at: utc_rfc3339_now(),
        active_mods: active().count(),
        total_mods: entries.len(),
        observed_log_warnings: active().map(|m| m.observed_slow_events).sum(),
        timings: StartupBenchmarkTimings {
            manifest_scan_ms,
            scene_solve_ms,
            conflict_scan_ms,
            disk_stream_ms,
            bytes_streamed,
            total_active_disk_bytes,
            disk_read_mb_s,
        },
        per_mod,
    }
}

/// Formats a [`BenchmarkReport`] as Markdown for Discord, GitHub, or Nexus Mods bug reports.
#[must_use]
pub fn format_benchmark_markdown(report: &BenchmarkReport) -> String {
    let t = &report.timings;
    let mut out = String::from("# Fable Mod Manager: load times measured on this PC\n\n");
    out.push_str(&format!("- **Measured:** {}\n", report.ran_at));
    out.push_str(&format!(
        "- **Mods on:** {} of {}\n",
        report.active_mods, report.total_mods
    ));
    out.push_str(&format!("- **Find mods:** {:.2} ms\n", t.manifest_scan_ms));
    out.push_str(&format!(
        "- **Work out load order:** {:.2} ms\n",
        t.scene_solve_ms
    ));
    out.push_str(&format!(
        "- **Check file conflicts:** {:.2} ms\n",
        t.conflict_scan_ms
    ));
    out.push_str(&format!(
        "- **Read mod files:** {:.2} ms ({} of {})\n",
        t.disk_stream_ms,
        format_bytes(t.bytes_streamed),
        format_bytes(t.total_active_disk_bytes)
    ));
    out.push_str(&format!(
        "- **Slow or stopped scripts in the game log:** {}\n\n",
        report.observed_log_warnings
    ));

    out.push_str("## Mods that are on\n\n| Mod | Size | Notes |\n| --- | ---: | --- |\n");
    for m in report.per_mod.iter().filter(|m| m.enabled).take(10) {
        out.push_str(&format!(
            "| {} (`{}`) | {} | {} |\n",
            m.name,
            m.mod_id,
            format_bytes(m.disk_bytes),
            m.notes.join("; ")
        ));
    }
    out
}

fn benchmark_active_disk_stream(entries: &[ModListEntry]) -> (f64, u64, u64) {
    let mut files = Vec::new();
    let mut total_active_disk_bytes = 0u64;
    for entry in entries.iter().filter(|e| !e.player_off) {
        collect_streamable_files(&entry.path, &mut files, &mut total_active_disk_bytes);
    }

    let start = Instant::now();
    let mut buf = [0u8; 64 * 1024];
    let mut bytes_streamed = 0u64;
    let mut checksum_sink = 0u64;
    for path in files {
        if bytes_streamed >= MAX_STREAM_SAMPLE_BYTES {
            break;
        }
        let Ok(mut file) = File::open(&path) else {
            continue;
        };
        loop {
            let remaining = MAX_STREAM_SAMPLE_BYTES.saturating_sub(bytes_streamed) as usize;
            if remaining == 0 {
                break;
            }
            let to_read = buf.len().min(remaining);
            match file.read(&mut buf[..to_read]) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    bytes_streamed += n as u64;
                    // Touch one byte per chunk so reads cannot be optimized away.
                    checksum_sink = checksum_sink.wrapping_add(u64::from(buf[0]));
                }
            }
        }
    }
    std::hint::black_box(checksum_sink);
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    (elapsed_ms, bytes_streamed, total_active_disk_bytes)
}

fn collect_streamable_files(dir: &Path, out: &mut Vec<std::path::PathBuf>, total_bytes: &mut u64) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.ends_with(HIDDEN_SUFFIX) {
            continue;
        }
        if path.is_dir() {
            collect_streamable_files(&path, out, total_bytes);
        } else if path.is_file() {
            let len = entry.metadata().map_or(0, |m| m.len());
            *total_bytes = total_bytes.saturating_add(len);
            out.push(path);
        }
    }
}

fn count_runtime_slow_events(logs: &[LogEntry]) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in logs {
        let code_hit = entry.code.as_deref().is_some_and(|c| {
            c.eq_ignore_ascii_case("FX-W410") || c.eq_ignore_ascii_case("FX-E402")
        });
        let msg_lower = entry.message.to_ascii_lowercase();
        let msg_hit = msg_lower.contains("overrun")
            || msg_lower.contains("tick budget")
            || msg_lower.contains("instruction budget")
            || msg_lower.contains("quarantin")
            || msg_lower.contains("slow tick");
        if code_hit || msg_hit {
            if let Some(ref mid) = entry.mod_id {
                *counts.entry(mid.clone()).or_insert(0) += 1;
            }
        }
    }
    counts
}

#[derive(Default)]
struct ModFileScan {
    disk_bytes: u64,
    lua_script_count: usize,
    hot_tick_hooks: usize,
    patch_file_count: usize,
}

fn collect_mod_facts(
    entry: &ModListEntry,
    conflict_files: usize,
    observed_slow_events: usize,
) -> ModLoadFacts {
    let mut scan = ModFileScan::default();
    walk_mod_for_perf(&entry.path, &mut scan);

    let has_native_dll = entry.trust_level == ModTrustLevel::Native || entry.has_native_files;
    let has_game_memory = entry.trust_level == ModTrustLevel::GameMemoryAccess;

    let mut notes: Vec<String> = Vec::new();
    if observed_slow_events > 0 {
        notes.push(format!(
            "{} in the game log",
            count(observed_slow_events, "slow or stopped script", "slow or stopped scripts")
        ));
    }
    if scan.lua_script_count > 0 {
        notes.push(count(scan.lua_script_count, "script file", "script files"));
    }
    if scan.hot_tick_hooks > 0 {
        notes.push(count(
            scan.hot_tick_hooks,
            "script that runs on a timer or every frame",
            "scripts that run on a timer or every frame",
        ));
    }
    if scan.patch_file_count > 0 {
        notes.push(count(scan.patch_file_count, "data file", "data files"));
    }
    if has_native_dll {
        notes.push("Runs a DLL".to_owned());
    }
    if has_game_memory {
        notes.push("Reads or changes game memory".to_owned());
    }
    if conflict_files > 0 {
        notes.push(count(conflict_files, "file conflict", "file conflicts"));
    }

    ModLoadFacts {
        mod_id: entry.mod_id.clone(),
        name: entry.name.clone(),
        enabled: !entry.player_off,
        disk_bytes: scan.disk_bytes,
        lua_script_count: scan.lua_script_count,
        hot_tick_hooks: scan.hot_tick_hooks,
        patch_file_count: scan.patch_file_count,
        has_native_dll,
        has_game_memory,
        conflict_files,
        observed_slow_events,
        notes,
    }
}

fn walk_mod_for_perf(dir: &Path, scan: &mut ModFileScan) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.ends_with(HIDDEN_SUFFIX) {
            continue;
        }
        if path.is_dir() {
            walk_mod_for_perf(&path, scan);
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let len = entry.metadata().map_or(0, |m| m.len());
        scan.disk_bytes = scan.disk_bytes.saturating_add(len);

        let lower = name_str.to_ascii_lowercase();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        match ext.as_str() {
            "lua" => {
                scan.lua_script_count += 1;
                if len <= 2 * 1024 * 1024 {
                    if let Ok(src) = fs::read_to_string(&path) {
                        inspect_lua_source(&src, scan);
                    }
                }
            }
            "json" if lower.ends_with(".patch.json") || lower != "manifest.json" && lower != ".fablex-install.json" => {
                scan.patch_file_count += 1;
            }
            _ => {}
        }
    }
}

fn inspect_lua_source(src: &str, scan: &mut ModFileScan) {
    for raw_line in src.lines() {
        // Strip Lua single-line comments before matching hot-path hooks.
        let code = raw_line.split("--").next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let lower = code.to_ascii_lowercase();

        if lower.contains("on_tick")
            || lower.contains("on_frame")
            || lower.contains("on_update")
            || lower.contains("fablex.every")
            || lower.contains("fablex.task")
            || lower.contains("\"tick\"")
            || lower.contains("'tick'")
        {
            scan.hot_tick_hooks += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fablex_install::ModLoadState;
    use crate::log_viewer::LogLevel;

    fn make_entry(dir: &Path, mod_id: &str, name: &str, trust: ModTrustLevel, off: bool) -> ModListEntry {
        ModListEntry {
            mod_id: mod_id.to_owned(),
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            author: None,
            description: None,
            path: dir.to_path_buf(),
            trust_level: trust,
            has_native_files: trust == ModTrustLevel::Native,
            program_files: Default::default(),
            managed_by_installer: true,
            install_marker: None,
            player_off: off,
            state: if off {
                ModLoadState::OffByPlayer
            } else {
                ModLoadState::On
            },
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn benchmark_measures_times_and_reports_only_counted_facts() {
        let tmp = tempfile::tempdir().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        fs::create_dir_all(&mods_dir).unwrap();

        // 1. Heavy Lua mod with on_tick + fablex.every + big texture
        let heavy_dir = mods_dir.join("combat_ai");
        fs::create_dir_all(heavy_dir.join("scripts")).unwrap();
        fs::create_dir_all(heavy_dir.join("assets")).unwrap();
        fs::write(
            heavy_dir.join("manifest.json"),
            r#"{
              "schema_version": 1,
              "mod_id": "combat_ai",
              "name": "Combat AI Overhaul",
              "version": "1.0.0",
              "tiers": { "scripts": ["scripts/main.lua"], "assets": true },
              "lua_limits": { "max_instructions_per_tick": 250000 }
            }"#,
        )
        .unwrap();
        fs::write(
            heavy_dir.join("scripts/main.lua"),
            "-- on_tick inside comment must not count\n\
             fablex.on_tick(function(dt)\n\
               local nearby = fablex.actors.nearby(20)\n\
             end)\n\
             fablex.every(0.1, function() fablex.world.scan() end)\n",
        )
        .unwrap();
        // 5 MiB fake .dds texture
        fs::write(heavy_dir.join("assets/armor_4k.dds"), vec![0xAA; 5 * 1024 * 1024]).unwrap();

        // 2. Tiny event-driven patch mod
        let light_dir = mods_dir.join("gold_tweak");
        fs::create_dir_all(&light_dir).unwrap();
        fs::write(
            light_dir.join("manifest.json"),
            r#"{
              "schema_version": 1,
              "mod_id": "gold_tweak",
              "name": "Gold Tweak",
              "version": "1.0.0",
              "tiers": { "patches": ["economy.patch.json"] }
            }"#,
        )
        .unwrap();
        fs::write(light_dir.join("economy.patch.json"), r#"{"ops":[]}"#).unwrap();

        let entries = vec![
            make_entry(&heavy_dir, "combat_ai", "Combat AI Overhaul", ModTrustLevel::Sandboxed, false),
            make_entry(&light_dir, "gold_tweak", "Gold Tweak", ModTrustLevel::Sandboxed, false),
        ];

        let logs = vec![LogEntry {
            timestamp: Some("2026-12-20T00:00:00Z".to_owned()),
            level: LogLevel::Warn,
            mod_id: Some("combat_ai".to_owned()),
            code: Some("FX-W410".to_owned()),
            message: "Lua tick budget overrun on frame 1440".to_owned(),
        }];

        let report = run_self_benchmark(&mods_dir, &entries, &ConflictReport::default(), &logs);
        assert_eq!(report.active_mods, 2);
        assert!(report.timings.bytes_streamed >= 5 * 1024 * 1024);
        assert!(report.timings.disk_read_mb_s > 0.0);
        assert_eq!(report.observed_log_warnings, 1);

        let top = &report.per_mod[0];
        assert_eq!(top.mod_id, "combat_ai");
        assert_eq!(top.hot_tick_hooks, 2); // comment ignored!
        assert_eq!(top.observed_slow_events, 1);
        assert_eq!(top.lua_script_count, 1);
        assert!(top.disk_bytes > 5 * 1024 * 1024);

        let light = &report.per_mod[1];
        assert_eq!(light.mod_id, "gold_tweak");
        assert_eq!(light.patch_file_count, 1);
        assert_eq!(light.hot_tick_hooks, 0);

        let md = format_benchmark_markdown(&report);
        assert!(md.contains("Combat AI Overhaul"));
        assert!(md.contains("measured on this PC"));
        assert!(md.contains("1 slow or stopped script in the game log"));
        for claim in ["FPS", "VRAM", "Grade", "Score", "Estimated", "frame time"] {
            assert!(!md.contains(claim), "report must not claim {claim}");
        }
    }

    #[test]
    fn disabled_mods_do_not_inflate_active_totals() {
        let tmp = tempfile::tempdir().unwrap();
        let mods_dir = tmp.path().join("FableExtMods");
        let native_dir = mods_dir.join("native_fx");
        fs::create_dir_all(&native_dir).unwrap();
        fs::write(
            native_dir.join("manifest.json"),
            r#"{
              "schema_version": 1,
              "mod_id": "native_fx",
              "name": "Native FX",
              "version": "1.0.0"
            }"#,
        )
        .unwrap();

        let entries = vec![make_entry(
            &native_dir,
            "native_fx",
            "Native FX",
            ModTrustLevel::Native,
            true,
        )];
        let report = run_self_benchmark(&mods_dir, &entries, &ConflictReport::default(), &[]);
        assert_eq!(report.active_mods, 0);
        assert_eq!(report.timings.bytes_streamed, 0);
        assert_eq!(report.observed_log_warnings, 0);
        assert_eq!(report.per_mod.len(), 1);
        assert!(!report.per_mod[0].enabled);
        assert!(report.per_mod[0].has_native_dll);
    }
}
