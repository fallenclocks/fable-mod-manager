//! Offline performance self-benchmark and expected in-game impact estimator for FableExt mods.
//!
//! Combines three complementary signals without needing to launch Fable:
//! 1. **Measured local startup pipeline timings** (`manifest.json` discovery, `fablex-scene`
//!    load-order solving, VFS conflict scanning, and active asset sequential disk-read speed).
//! 2. **Static per-mod engine impact analysis** calibrated to FableExt's Lua 5.4 sandbox quotas
//!    (`DEFAULT_LUA_MAX_INSTRUCTIONS_PER_TICK`, `DEFAULT_LUA_MAX_MEMORY_BYTES`), per-frame Lua
//!    hooks (`on_tick`, `fablex.every`, `fablex.task`), estimated GPU VRAM texture/mesh weight,
//!    and Native DLL / `GameMemoryAccess` hooks.
//! 3. **Observed runtime telemetry correlation** from `FableExtMods/_runtime/logs/fablex.jsonl`
//!    (`FX-W410` tick-overrun warnings and `FX-E402` quarantine events) when present.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::Instant;

use fablex_install::{utc_rfc3339_now, ModListEntry};
use fablex_scene::{
    discover_mods_dir_with_options, LoadOrderSolver, LuaLimits, ManifestParseOptions, ModManifest,
    ModTrustLevel, SolveOptions, DEFAULT_LUA_MAX_INSTRUCTIONS_PER_TICK,
    DEFAULT_LUA_MAX_MEMORY_BYTES,
};

use crate::conflicts::{self, ConflictReport, ConflictScanMod, HIDDEN_SUFFIX};
use crate::log_viewer::LogEntry;
use crate::mod_insights::format_bytes;

/// Maximum asset bytes actively read during the local disk-streaming micro-benchmark (`128 MiB`)
/// so huge 4K texture packs still complete in a fraction of a second.
const MAX_STREAM_SAMPLE_BYTES: u64 = 128 * 1024 * 1024;

/// 60 FPS frame budget in milliseconds (`1000 / 60`).
pub const FRAME_BUDGET_60_FPS_MS: f64 = 16.67;

/// 120 FPS frame budget in milliseconds (`1000 / 120`).
pub const FRAME_BUDGET_120_FPS_MS: f64 = 8.33;

/// Expected runtime performance impact classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImpactTier {
    /// Virtually zero measurable overhead compared to vanilla.
    Negligible,
    /// Small overhead; comfortable at 60–120+ FPS.
    Light,
    /// Noticeable CPU tick or GPU VRAM footprint; monitor frame pacing.
    Moderate,
    /// High script, native-hook, or VRAM pressure; likely to affect FPS or loading times.
    Heavy,
}

impl ImpactTier {
    /// Short badge label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Negligible => "Negligible",
            Self::Light => "Light",
            Self::Moderate => "Moderate",
            Self::Heavy => "Heavy",
        }
    }

    /// Plain-English expected FPS impact band.
    #[must_use]
    pub const fn expected_fps_band(self) -> &'static str {
        match self {
            Self::Negligible => "< 1% expected FPS impact (near-vanilla)",
            Self::Light => "~1–3% expected FPS impact (smooth 60–120+ FPS)",
            Self::Moderate => "~3–8% expected FPS impact (watch CPU frame times / VRAM)",
            Self::Heavy => "~8%+ expected FPS impact (heavy scripts, native hooks, or assets)",
        }
    }
}

/// Real wall-clock measurements of the local FableExt startup & asset streaming pipeline.
#[derive(Debug, Clone, PartialEq)]
pub struct StartupBenchmarkTimings {
    /// Time to discover and strictly parse all `manifest.json` files (ms).
    pub manifest_scan_ms: f64,
    /// Time for `fablex-scene` to resolve dependency edges & load order (ms).
    pub scene_solve_ms: f64,
    /// Time to scan all active files for VFS conflicts (ms).
    pub conflict_scan_ms: f64,
    /// Wall-clock time spent sequentially streaming active mod bytes from disk (ms).
    pub disk_stream_ms: f64,
    /// Actual bytes read during the disk-streaming benchmark (capped at `128 MiB`).
    pub bytes_streamed: u64,
    /// Total active mod bytes on disk across all enabled mods.
    pub total_active_disk_bytes: u64,
    /// Measured sequential read speed of the drive hosting `FableExtMods/` (MB/s).
    pub disk_read_mb_s: f64,
    /// Extrapolated total cold-load asset streaming time for all active mods (ms).
    pub estimated_full_load_ms: f64,
}

/// Detailed performance profile for one installed mod.
#[derive(Debug, Clone, PartialEq)]
pub struct ModImpactScore {
    /// Mod identifier.
    pub mod_id: String,
    /// Display name.
    pub name: String,
    /// Whether this mod is currently enabled.
    pub enabled: bool,
    /// Composite impact score (`0..=100+`).
    pub score: u32,
    /// Categorized impact tier.
    pub tier: ImpactTier,
    /// Raw file footprint on disk in bytes.
    pub disk_bytes: u64,
    /// Estimated GPU VRAM / resident asset footprint in bytes.
    pub estimated_vram_bytes: u64,
    /// Estimated average per-frame CPU script/hook cost in milliseconds.
    pub estimated_frame_ms: f64,
    /// Configured Lua 5.4 VM memory cap (bytes), or `0` for non-Lua mods.
    pub lua_memory_cap_bytes: usize,
    /// Configured per-tick Lua instruction budget (`0` for non-Lua mods).
    pub lua_tick_budget: u64,
    /// Number of `.lua` script files shipped by this mod.
    pub lua_script_count: usize,
    /// Total non-empty Lua source lines.
    pub lua_lines: usize,
    /// Detected per-frame / interval Lua hook registrations (`on_tick`, `fablex.every`, etc.).
    pub hot_tick_hooks: usize,
    /// Number of declarative `.patch.json`, quest, or spatial JSON files.
    pub patch_file_count: usize,
    /// `true` if this mod ships a native DLL plugin (`ModTrustLevel::Native`).
    pub has_native_dll: bool,
    /// `true` if this mod uses `GameMemoryAccess` (`requires_ids`).
    pub has_game_memory: bool,
    /// Number of active contested VFS files involving this mod.
    pub conflict_files: usize,
    /// Count of real runtime slow/overrun events (`FX-W410` / `FX-E402`) seen in `fablex.jsonl`.
    pub observed_slow_events: usize,
    /// Short human-readable explanations of what drives this mod's score.
    pub reasons: Vec<String>,
}

/// Complete self-benchmark and expected in-game performance impact report.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkReport {
    /// UTC RFC-3339 timestamp when the benchmark ran.
    pub ran_at: String,
    /// Letter grade (`"A+"`, `"A"`, `"B"`, `"C"`, `"D"`).
    pub grade: &'static str,
    /// Overall expected runtime impact tier across all enabled mods.
    pub overall_tier: ImpactTier,
    /// Aggregate active impact score.
    pub total_score: u32,
    /// Number of enabled mods analyzed.
    pub active_mods: usize,
    /// Total installed mods analyzed (including disabled).
    pub total_mods: usize,
    /// Sum of estimated GPU VRAM / resident asset overhead across enabled mods (bytes).
    pub estimated_total_vram_bytes: u64,
    /// Sum of estimated per-frame Lua + native hook CPU time across enabled mods (ms).
    pub estimated_frame_ms: f64,
    /// Sum of Lua 5.4 VM memory ceilings across enabled Lua mods (bytes).
    pub estimated_lua_memory_cap_bytes: usize,
    /// Number of enabled mods registering per-frame / timer Lua hooks.
    pub hot_hook_mods: usize,
    /// Number of enabled mods shipping native DLL plugins.
    pub native_mods: usize,
    /// Total observed slow-tick / quarantine warnings across runtime logs for enabled mods.
    pub observed_log_warnings: usize,
    /// Real wall-clock startup & disk-streaming micro-benchmark timings.
    pub timings: StartupBenchmarkTimings,
    /// Per-mod breakdown sorted heaviest-first (enabled mods prioritized).
    pub per_mod: Vec<ModImpactScore>,
    /// Actionable tuning & optimization tips derived from the scan.
    pub recommendations: Vec<String>,
}

/// Runs a complete local startup micro-benchmark and expected game-impact analysis over
/// `mods_dir`, combining measured disk/solver timings, static asset/Lua analysis, and any
/// observed `fablex.jsonl` runtime log warnings.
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
    let mut manifests_by_id: BTreeMap<String, ModManifest> = BTreeMap::new();
    if let Some(disc) = discovered {
        for cand in &disc.candidates {
            manifests_by_id.insert(cand.manifest.mod_id.clone(), cand.manifest.clone());
        }
        let _ = LoadOrderSolver::solve(
            &disc.candidates,
            disc.diagnostics,
            &SolveOptions::default(),
        );
    }
    let scene_solve_ms = t_solve.elapsed().as_secs_f64() * 1000.0;

    // 3. Measured VFS conflict scan latency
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
    let estimated_full_load_ms = if bytes_streamed > 0 && total_active_disk_bytes > bytes_streamed {
        disk_stream_ms * (total_active_disk_bytes as f64 / bytes_streamed as f64)
    } else {
        disk_stream_ms
    };

    // 5. Correlate runtime log warnings (`FX-W410`, `FX-E402`, slow/overrun/timeout)
    let log_warnings_by_mod = count_runtime_slow_events(logs);

    // 6. Per-mod static + runtime telemetry scoring
    let mut per_mod: Vec<ModImpactScore> = entries
        .iter()
        .map(|entry| {
            let manifest = manifests_by_id
                .get(&entry.mod_id)
                .cloned()
                .or_else(|| read_manifest_lenient(&entry.path));
            let conflict_files = active_conflicts
                .per_mod
                .get(&entry.mod_id)
                .map_or(0, |s| s.conflicts.len());
            let observed_slow = log_warnings_by_mod.get(&entry.mod_id).copied().unwrap_or(0);
            analyze_single_mod(entry, manifest.as_ref(), conflict_files, observed_slow)
        })
        .collect();

    // Sort enabled heaviest-first, then disabled heaviest-first
    per_mod.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| b.estimated_vram_bytes.cmp(&a.estimated_vram_bytes))
            .then_with(|| a.mod_id.cmp(&b.mod_id))
    });

    // 7. Aggregate active totals
    let mut active_mods = 0usize;
    let mut estimated_total_vram_bytes = 0u64;
    let mut estimated_frame_ms = 0.0f64;
    let mut estimated_lua_memory_cap_bytes = 0usize;
    let mut hot_hook_mods = 0usize;
    let mut native_mods = 0usize;
    let mut observed_log_warnings = 0usize;
    let mut total_score = 0u32;

    for m in per_mod.iter().filter(|m| m.enabled) {
        active_mods += 1;
        estimated_total_vram_bytes =
            estimated_total_vram_bytes.saturating_add(m.estimated_vram_bytes);
        estimated_frame_ms += m.estimated_frame_ms;
        estimated_lua_memory_cap_bytes =
            estimated_lua_memory_cap_bytes.saturating_add(m.lua_memory_cap_bytes);
        if m.hot_tick_hooks > 0 {
            hot_hook_mods += 1;
        }
        if m.has_native_dll {
            native_mods += 1;
        }
        observed_log_warnings += m.observed_slow_events;
        total_score = total_score.saturating_add(m.score);
    }

    // Add gentle global scale pressure when many mods or large VRAM pools stack together
    let vram_gib = estimated_total_vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if vram_gib >= 2.0 {
        total_score = total_score.saturating_add(25);
    } else if vram_gib >= 0.75 {
        total_score = total_score.saturating_add(12);
    }
    if estimated_frame_ms >= 3.0 {
        total_score = total_score.saturating_add(25);
    } else if estimated_frame_ms >= 1.5 {
        total_score = total_score.saturating_add(10);
    }

    let (grade, overall_tier) = classify_overall(
        active_mods,
        total_score,
        estimated_frame_ms,
        estimated_total_vram_bytes,
        observed_log_warnings,
    );

    let recommendations = build_recommendations(
        &per_mod,
        estimated_total_vram_bytes,
        estimated_frame_ms,
        hot_hook_mods,
        native_mods,
        observed_log_warnings,
        estimated_full_load_ms,
    );

    BenchmarkReport {
        ran_at: utc_rfc3339_now(),
        grade,
        overall_tier,
        total_score,
        active_mods,
        total_mods: entries.len(),
        estimated_total_vram_bytes,
        estimated_frame_ms,
        estimated_lua_memory_cap_bytes,
        hot_hook_mods,
        native_mods,
        observed_log_warnings,
        timings: StartupBenchmarkTimings {
            manifest_scan_ms,
            scene_solve_ms,
            conflict_scan_ms,
            disk_stream_ms,
            bytes_streamed,
            total_active_disk_bytes,
            disk_read_mb_s,
            estimated_full_load_ms,
        },
        per_mod,
        recommendations,
    }
}

/// Formats a [`BenchmarkReport`] as a crisp Markdown summary suitable for pasting into
/// Discord, GitHub, or Nexus Mods bug reports.
#[must_use]
pub fn format_benchmark_markdown(report: &BenchmarkReport) -> String {
    let mut out = String::new();
    out.push_str("# Fable Mod Manager — Performance Self-Benchmark\n\n");
    out.push_str(&format!(
        "- **Grade:** `{}` ({} — {})\n",
        report.grade,
        report.overall_tier.label(),
        report.overall_tier.expected_fps_band()
    ));
    out.push_str(&format!(
        "- **Active Mods:** {} of {}\n",
        report.active_mods, report.total_mods
    ));
    out.push_str(&format!(
        "- **Estimated Frame Overhead:** `{:.2} ms` ({:.1}% of 60 FPS / {:.1}% of 120 FPS budget)\n",
        report.estimated_frame_ms,
        (report.estimated_frame_ms / FRAME_BUDGET_60_FPS_MS) * 100.0,
        (report.estimated_frame_ms / FRAME_BUDGET_120_FPS_MS) * 100.0,
    ));
    out.push_str(&format!(
        "- **Estimated Resident VRAM / Asset Pool:** `{}`\n",
        format_bytes(report.estimated_total_vram_bytes)
    ));
    out.push_str(&format!(
        "- **Measured Startup Pipeline:** discover `{:.2} ms`, solve `{:.2} ms`, conflicts `{:.2} ms`, disk stream `{:.2} ms` (`{:.0} MB/s`)\n\n",
        report.timings.manifest_scan_ms,
        report.timings.scene_solve_ms,
        report.timings.conflict_scan_ms,
        report.timings.disk_stream_ms,
        report.timings.disk_read_mb_s,
    ));

    out.push_str("## Top Active Mods by Expected Impact\n\n");
    out.push_str("| Mod | Tier | Score | Est. Frame | Est. VRAM | Notes |\n");
    out.push_str("| --- | --- | ---: | ---: | ---: | --- |\n");
    for m in report.per_mod.iter().filter(|m| m.enabled).take(10) {
        let notes = if m.reasons.is_empty() {
            "Lightweight".to_owned()
        } else {
            m.reasons.join("; ")
        };
        out.push_str(&format!(
            "| {} (`{}`) | {} | {} | {:.2} ms | {} | {} |\n",
            m.name,
            m.mod_id,
            m.tier.label(),
            m.score,
            m.estimated_frame_ms,
            format_bytes(m.estimated_vram_bytes),
            notes
        ));
    }

    if !report.recommendations.is_empty() {
        out.push_str("\n## Recommendations\n\n");
        for tip in &report.recommendations {
            out.push_str(&format!("- {tip}\n"));
        }
    }
    out
}

fn read_manifest_lenient(mod_dir: &Path) -> Option<ModManifest> {
    ModManifest::from_file_with_options(
        &mod_dir.join("manifest.json"),
        None,
        &ManifestParseOptions::strict(),
    )
    .ok()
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
    estimated_vram_bytes: u64,
    large_texture_count: usize,
    lua_script_count: usize,
    lua_lines: usize,
    hot_tick_hooks: usize,
    heavy_world_queries: usize,
    patch_file_count: usize,
}

fn analyze_single_mod(
    entry: &ModListEntry,
    manifest: Option<&ModManifest>,
    conflict_files: usize,
    observed_slow_events: usize,
) -> ModImpactScore {
    let mut scan = ModFileScan::default();
    walk_mod_for_perf(&entry.path, &mut scan);

    let has_native_dll = entry.trust_level == ModTrustLevel::Native || entry.has_native_files;
    let has_game_memory = entry.trust_level == ModTrustLevel::GameMemoryAccess;

    let limits: LuaLimits = manifest
        .and_then(|m| m.lua_limits)
        .unwrap_or_default();
    let has_lua = scan.lua_script_count > 0
        || manifest.is_some_and(|m| m.tiers.as_ref().is_some_and(|t| !t.scripts.is_empty()));
    let lua_memory_cap_bytes = if has_lua {
        limits.max_memory_bytes
    } else {
        0
    };
    let lua_tick_budget = if has_lua {
        limits.max_instructions_per_tick
    } else {
        0
    };

    let mut score: u32 = 0;
    let mut est_frame_ms: f64 = 0.0;
    let mut reasons: Vec<String> = Vec::new();

    // 1. Lua scripts & per-frame tick hooks (calibrated to FableExt's 100k instr/tick ≈ 0.3–1.0 ms)
    if has_lua {
        let budget_ratio =
            (lua_tick_budget as f64 / DEFAULT_LUA_MAX_INSTRUCTIONS_PER_TICK as f64).clamp(0.25, 4.0);
        if scan.hot_tick_hooks > 0 {
            let hook_ms = (scan.hot_tick_hooks as f64 * 0.22
                + scan.heavy_world_queries as f64 * 0.08
                + (scan.lua_lines as f64 / 1500.0).min(0.45))
                * budget_ratio.sqrt();
            est_frame_ms += hook_ms.min(2.5);
            let pts = (14 + scan.hot_tick_hooks as u32 * 8 + scan.heavy_world_queries as u32 * 3)
                .min(42);
            score = score.saturating_add(pts);
            reasons.push(format!(
                "{} per-frame/timer Lua hook(s) ({} lines)",
                scan.hot_tick_hooks, scan.lua_lines
            ));
        } else {
            // Event-driven Lua scripts barely touch frame times.
            est_frame_ms += 0.02 + (scan.lua_lines as f64 / 10_000.0).min(0.06);
            score = score.saturating_add(2);
        }

        if lua_tick_budget > DEFAULT_LUA_MAX_INSTRUCTIONS_PER_TICK {
            score = score.saturating_add(6);
            reasons.push(format!(
                "Raised Lua tick cap ({} instr/tick)",
                lua_tick_budget
            ));
        }
        if lua_memory_cap_bytes > DEFAULT_LUA_MAX_MEMORY_BYTES {
            score = score.saturating_add(5);
            reasons.push(format!(
                "Raised Lua VM RAM cap ({})",
                format_bytes(lua_memory_cap_bytes as u64)
            ));
        }
    }

    // 2. Native DLL plugins & GameMemoryAccess hooks
    if has_native_dll {
        est_frame_ms += 0.25;
        score = score.saturating_add(22);
        reasons.push("Native DLL plugin (runs outside Lua sandbox)".to_owned());
    } else if has_game_memory {
        est_frame_ms += 0.08;
        score = score.saturating_add(10);
        reasons.push("Game memory hooks (requires_ids)".to_owned());
    }

    // 3. GPU VRAM & resident asset weight
    let vram_mib = scan.estimated_vram_bytes as f64 / (1024.0 * 1024.0);
    if vram_mib >= 256.0 {
        score = score.saturating_add(28);
        reasons.push(format!(
            "Heavy asset/VRAM pool (~{})",
            format_bytes(scan.estimated_vram_bytes)
        ));
    } else if vram_mib >= 64.0 {
        score = score.saturating_add(16);
        reasons.push(format!(
            "Moderate asset/VRAM pool (~{})",
            format_bytes(scan.estimated_vram_bytes)
        ));
    } else if vram_mib >= 8.0 {
        score = score.saturating_add(6);
        reasons.push(format!(
            "Light asset footprint (~{})",
            format_bytes(scan.estimated_vram_bytes)
        ));
    }
    if scan.large_texture_count > 0 {
        score = score.saturating_add((scan.large_texture_count as u32 * 3).min(12));
        reasons.push(format!(
            "{} large texture file(s) (>= 4 MiB)",
            scan.large_texture_count
        ));
    }

    // 4. Patch & conflict complexity (mostly startup / load-time overhead)
    if scan.patch_file_count >= 10 {
        score = score.saturating_add(5);
        reasons.push(format!("{} declarative patch/world files", scan.patch_file_count));
    }
    if conflict_files >= 5 {
        score = score.saturating_add(6);
        reasons.push(format!("{conflict_files} contested VFS overrides"));
    } else if conflict_files > 0 {
        score = score.saturating_add(2);
    }

    // 5. Real observed in-game runtime log slow-tick / quarantine events
    if observed_slow_events > 0 {
        score = score.saturating_add(30);
        est_frame_ms += 0.65;
        reasons.push(format!(
            "Observed {observed_slow_events} runtime tick-overrun/quarantine event(s) in fablex.jsonl!"
        ));
    }

    let tier = if observed_slow_events > 0 || score >= 45 {
        ImpactTier::Heavy
    } else if score >= 22 {
        ImpactTier::Moderate
    } else if score >= 8 {
        ImpactTier::Light
    } else {
        ImpactTier::Negligible
    };

    ModImpactScore {
        mod_id: entry.mod_id.clone(),
        name: entry.name.clone(),
        enabled: !entry.player_off,
        score,
        tier,
        disk_bytes: scan.disk_bytes,
        estimated_vram_bytes: scan.estimated_vram_bytes,
        estimated_frame_ms: est_frame_ms,
        lua_memory_cap_bytes,
        lua_tick_budget,
        lua_script_count: scan.lua_script_count,
        lua_lines: scan.lua_lines,
        hot_tick_hooks: scan.hot_tick_hooks,
        patch_file_count: scan.patch_file_count,
        has_native_dll,
        has_game_memory,
        conflict_files,
        observed_slow_events,
        reasons,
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
            "dds" | "ktx" | "ktx2" => {
                // Compressed GPU texture + mip chain alignment (~1.15x)
                scan.estimated_vram_bytes = scan
                    .estimated_vram_bytes
                    .saturating_add((len as f64 * 1.15) as u64);
                if len >= 4 * 1024 * 1024 {
                    scan.large_texture_count += 1;
                }
            }
            "png" | "jpg" | "jpeg" | "webp" => {
                // Uncompressed RGBA upload estimate (~4x compressed size)
                scan.estimated_vram_bytes = scan
                    .estimated_vram_bytes
                    .saturating_add(len.saturating_mul(4));
                if len >= 2 * 1024 * 1024 {
                    scan.large_texture_count += 1;
                }
            }
            "tga" | "bmp" => {
                scan.estimated_vram_bytes = scan
                    .estimated_vram_bytes
                    .saturating_add((len as f64 * 1.25) as u64);
                if len >= 4 * 1024 * 1024 {
                    scan.large_texture_count += 1;
                }
            }
            "mesh" | "glb" | "gltf" | "fbx" | "obj" => {
                scan.estimated_vram_bytes = scan
                    .estimated_vram_bytes
                    .saturating_add((len as f64 * 1.5) as u64);
            }
            "pak" | "bin" | "bnk" | "wem" | "wav" | "ogg" => {
                scan.estimated_vram_bytes = scan.estimated_vram_bytes.saturating_add(len);
            }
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
        scan.lua_lines += 1;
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
        if lower.contains("fablex.actors")
            || lower.contains("fablex.world")
            || lower.contains("fablex.addr")
            || lower.starts_with("while ")
        {
            scan.heavy_world_queries += 1;
        }
    }
}

fn classify_overall(
    active_mods: usize,
    total_score: u32,
    est_frame_ms: f64,
    est_vram_bytes: u64,
    observed_log_warnings: usize,
) -> (&'static str, ImpactTier) {
    if active_mods == 0 {
        return ("A+", ImpactTier::Negligible);
    }
    let vram_gib = est_vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if observed_log_warnings > 0 || total_score >= 120 || est_frame_ms >= 3.5 || vram_gib >= 3.0 {
        ("D", ImpactTier::Heavy)
    } else if total_score >= 65 || est_frame_ms >= 1.8 || vram_gib >= 1.25 {
        ("C", ImpactTier::Moderate)
    } else if total_score >= 30 || est_frame_ms >= 0.75 || vram_gib >= 0.35 {
        ("B", ImpactTier::Light)
    } else if total_score >= 12 || est_frame_ms >= 0.25 {
        ("A", ImpactTier::Light)
    } else {
        ("A+", ImpactTier::Negligible)
    }
}

fn build_recommendations(
    per_mod: &[ModImpactScore],
    vram_bytes: u64,
    est_frame_ms: f64,
    hot_hook_mods: usize,
    native_mods: usize,
    observed_log_warnings: usize,
    est_full_load_ms: f64,
) -> Vec<String> {
    let mut tips = Vec::new();
    if observed_log_warnings > 0 {
        let offenders: Vec<&str> = per_mod
            .iter()
            .filter(|m| m.enabled && m.observed_slow_events > 0)
            .map(|m| m.name.as_str())
            .collect();
        tips.push(format!(
            "Real tick-budget overruns were recorded in fablex.jsonl for: {}. Check Logs or test disabling them first.",
            offenders.join(", ")
        ));
    }
    if hot_hook_mods >= 3 || est_frame_ms >= 1.5 {
        tips.push(format!(
            "{hot_hook_mods} active mod(s) register per-frame Lua ticks (~{est_frame_ms:.2} ms estimated CPU overhead). Keeping total script time under 1.5 ms preserves smooth 120 FPS frame pacing."
        ));
    }
    if vram_bytes >= 512 * 1024 * 1024 {
        tips.push(format!(
            "Active asset packs estimate ~{} resident VRAM/streaming footprint. On 8 GB GPUs, pair large texture packs with medium shadow/texture pools.",
            format_bytes(vram_bytes)
        ));
    }
    if native_mods > 0 {
        tips.push(format!(
            "{native_mods} active Native DLL plugin(s) run outside the Lua instruction sandbox. If you see micro-stutter or CTDs, isolate them with Crash Bisector."
        ));
    }
    if est_full_load_ms >= 2000.0 {
        tips.push(format!(
            "Estimated cold asset streaming time is ~{:.1} s. Moving FableExtMods to an NVMe SSD speeds up modded launches.",
            est_full_load_ms / 1000.0
        ));
    }
    if tips.is_empty() {
        tips.push(
            "Your active load order is super lean — expected in-game overhead is minimal with plenty of headroom for 60–120+ FPS.".to_owned(),
        );
    }
    tips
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
    fn benchmark_detects_hot_lua_ticks_vram_native_and_log_overruns() {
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
        assert_eq!(report.grade, "D");
        assert_eq!(report.overall_tier, ImpactTier::Heavy);

        let top = &report.per_mod[0];
        assert_eq!(top.mod_id, "combat_ai");
        assert_eq!(top.hot_tick_hooks, 2); // comment ignored!
        assert_eq!(top.observed_slow_events, 1);
        assert!(top.estimated_vram_bytes > 5 * 1024 * 1024);
        assert_eq!(top.tier, ImpactTier::Heavy);

        let light = &report.per_mod[1];
        assert_eq!(light.mod_id, "gold_tweak");
        assert_eq!(light.tier, ImpactTier::Negligible);

        let md = format_benchmark_markdown(&report);
        assert!(md.contains("Combat AI Overhaul"));
        assert!(md.contains("FX-W410") || md.contains("tick-budget overruns"));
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
        assert_eq!(report.grade, "A+");
        assert_eq!(report.overall_tier, ImpactTier::Negligible);
        assert_eq!(report.per_mod.len(), 1);
        assert!(!report.per_mod[0].enabled);
    }
}
