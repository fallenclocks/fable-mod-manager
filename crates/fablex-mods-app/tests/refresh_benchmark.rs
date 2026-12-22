//! UI-thread cost of keeping a 200-mod library up to date.
//!
//! Ignored by default because it writes a few hundred megabytes to a temporary folder. Run it with:
//!
//! ```text
//! cargo test --release -p fablex-mods-app --locked --test refresh_benchmark -- --ignored --nocapture
//! ```
//!
//! Every number comes from five runs, or as many as `REFRESH_BENCHMARK_RUNS` says. Except for the
//! two "background scan" lines, it is time spent inside `ModsApp::new`, `ModsApp::render` or
//! `ModsApp::refresh_all`, so it is exactly how long the window could not respond. The generated
//! files are in the operating system's file cache; "cold" means a new app that has not looked at
//! the library yet, not a cold disk.

#![cfg(windows)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use egui_kittest::Harness;
use fablex_mods_app::{install_windows_fonts, AppPlatform, ModsApp};
use tempfile::TempDir;

const MOD_COUNT: usize = 200;
/// Every fifth mod ships a DLL.
const NATIVE_EVERY: usize = 5;
const DLL_BYTES: usize = 3 * 1024 * 1024;
const EXE_BYTES: usize = 128 * 1024 * 1024;
const LOG_LINES: usize = 5_000;
const RUNS: usize = 5;

#[derive(Debug)]
struct NoShell;

impl AppPlatform for NoShell {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        None
    }
    fn open_local_path(&mut self, _path: &Path) -> Result<(), String> {
        Ok(())
    }
}

/// Writes `len` bytes that differ per `seed`, dated an hour ago like a mod installed earlier.
fn write_binary(path: &Path, len: usize, seed: u8) {
    let block: Vec<u8> = (0..64 * 1024)
        .map(|i: usize| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect();
    let mut file = File::create(path).unwrap();
    let mut left = len;
    while left > 0 {
        let n = left.min(block.len());
        file.write_all(&block[..n]).unwrap();
        left -= n;
    }
    file.set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
}

fn build_library(game_dir: &Path) {
    let mods_dir = game_dir.join("FableExtMods");
    let logs = mods_dir.join("_runtime/logs");
    fs::create_dir_all(&logs).unwrap();
    write_binary(&game_dir.join("Fable.exe"), EXE_BYTES, 7);

    let mut log = String::new();
    for i in 0..LOG_LINES {
        log.push_str(&format!(
            "{{\"ts\":\"10:00:00\",\"level\":\"info\",\"mod_id\":\"bench_{:03}\",\"message\":\"Tick {i}\"}}\n",
            i % MOD_COUNT
        ));
    }
    fs::write(logs.join("fablex.jsonl"), log).unwrap();

    for i in 0..MOD_COUNT {
        let id = format!("bench_{i:03}");
        let dir = mods_dir.join(&id);
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::create_dir_all(dir.join("assets/textures")).unwrap();
        // Every fourth mod needs the one before it.
        let deps = if i % 4 == 3 {
            format!(",\n  \"dependencies\": {{ \"bench_{:03}\": \"*\" }}", i - 1)
        } else {
            String::new()
        };
        fs::write(
            dir.join("manifest.json"),
            format!(
                "{{\n  \"schema_version\": 1,\n  \"mod_id\": \"{id}\",\n  \"name\": \"Bench Mod {i:03}\",\n  \"version\": \"1.0.0\"{deps}\n}}"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("scripts/main.lua"),
            format!("local n = {i}\nreturn n\n"),
        )
        .unwrap();
        fs::write(
            dir.join("config.defaults.toml"),
            "# Damage multiplier\ndamage = 1.5\n# Toggle\nenabled = true\n",
        )
        .unwrap();
        for a in 0..6 {
            // One shared file name per group of ten mods, so there are conflicts to report.
            let name = if a == 0 {
                format!("shared_{}.dds", i / 10)
            } else {
                format!("{id}_{a}.dds")
            };
            fs::write(dir.join("assets/textures").join(name), vec![a as u8; 4096]).unwrap();
        }
        if i % NATIVE_EVERY == 0 {
            fs::create_dir_all(dir.join("plugins")).unwrap();
            write_binary(&dir.join("plugins/native.dll"), DLL_BYTES, i as u8);
        }
    }
}

/// Median, fastest and slowest of `samples` in milliseconds.
fn summary(samples: &[Duration]) -> String {
    let mut ms: Vec<f64> = samples.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    ms.sort_by(f64::total_cmp);
    format!(
        "median {:8.1} ms   min {:8.1}   max {:8.1}   (n={})",
        ms[ms.len() / 2],
        ms[0],
        ms[ms.len() - 1],
        ms.len()
    )
}

type FrameLog = Arc<Mutex<Vec<Duration>>>;

fn harness_for(app: ModsApp, frames: &FrameLog) -> Harness<'static, ModsApp> {
    let frames = Arc::clone(frames);
    Harness::builder()
        .with_size(egui::Vec2::new(1100.0, 700.0))
        .with_context_setup(install_windows_fonts)
        .build_ui_state(
            move |ui, app: &mut ModsApp| {
                let start = Instant::now();
                app.render(ui);
                frames.lock().unwrap().push(start.elapsed());
            },
            app,
        )
}

/// Whether the selected mod (the first in the list) is switched off in the window's own state.
fn first_mod_off(harness: &Harness<'static, ModsApp>) -> Option<bool> {
    harness.state().report().map(|r| r.mods[0].player_off)
}

/// Draws frames until no background scan is running and returns how long that took.
fn wait_for_scan(harness: &mut Harness<'static, ModsApp>) -> Duration {
    let start = Instant::now();
    while harness.state().is_scanning() {
        harness.step();
        std::thread::sleep(Duration::from_millis(8));
    }
    start.elapsed()
}

/// Draws frames for `span` and returns how long each took on the UI thread.
fn run_frames(
    harness: &mut Harness<'static, ModsApp>,
    frames: &FrameLog,
    span: Duration,
) -> Vec<Duration> {
    frames.lock().unwrap().clear();
    let start = Instant::now();
    while start.elapsed() < span {
        harness.step();
        std::thread::sleep(Duration::from_millis(8));
    }
    std::mem::take(&mut *frames.lock().unwrap())
}

#[test]
#[ignore = "benchmark: writes about 250 MB to a temporary folder and takes under two minutes"]
fn ui_thread_time_for_a_200_mod_library() {
    let tmp = TempDir::new().unwrap();
    let game_dir = tmp.path().join("Fable");
    build_library(&game_dir);

    let mut startup = Vec::new();
    let mut cold_worst = Vec::new();
    let mut idle = Vec::new();
    let mut cold_scan = Vec::new();
    let mut warm_scan = Vec::new();
    let mut warm_worst = Vec::new();
    let mut edits = Vec::new();

    let mut full = Vec::new();

    let runs = std::env::var("REFRESH_BENCHMARK_RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(RUNS);
    let frames: FrameLog = Arc::default();
    for run in 0..runs {
        let start = Instant::now();
        let app = ModsApp::new(Some(game_dir.clone()), Vec::new(), Box::new(NoShell));
        startup.push(start.elapsed());
        assert_eq!(app.report().map(|r| r.mods.len()), Some(MOD_COUNT));

        let mut harness = harness_for(app, &frames);
        let scan_start = Instant::now();
        // The first frames lay out fonts and all rows; they are not refresh work.
        harness.step();
        harness.step();
        frames.lock().unwrap().clear();
        wait_for_scan(&mut harness);
        cold_scan.push(scan_start.elapsed());
        let mut first = std::mem::take(&mut *frames.lock().unwrap());
        first.extend(run_frames(&mut harness, &frames, Duration::from_millis(2300)));
        cold_worst.extend(first.iter().max());

        if run + 1 == runs {
            // Each window is longer than the two-second refresh timer, so it holds a refresh.
            for _ in 0..runs {
                let mut window =
                    run_frames(&mut harness, &frames, Duration::from_millis(2300));
                window.sort();
                idle.push(window[window.len() / 2]);
                warm_worst.extend(window.last());
            }
            for _ in 0..runs {
                let start = Instant::now();
                harness.state_mut().refresh_all();
                full.push(start.elapsed());
                wait_for_scan(&mut harness);
            }
            for _ in 0..runs {
                let off_before = first_mod_off(&harness);
                frames.lock().unwrap().clear();
                harness.key_press(egui::Key::Space);
                harness.step();
                assert_ne!(first_mod_off(&harness), off_before, "the switch must show at once");
                edits.extend(frames.lock().unwrap().iter().max());
                warm_scan.push(wait_for_scan(&mut harness));
            }
        }
    }

    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!(
        "\n{build} build, {MOD_COUNT} mods ({} with a {} MB DLL), {} MB Fable.exe",
        MOD_COUNT.div_ceil(NATIVE_EVERY),
        DLL_BYTES >> 20,
        EXE_BYTES >> 20
    );
    println!("open library (ModsApp::new), cold     {}", summary(&startup));
    println!("worst frame, first refresh interval   {}", summary(&cold_worst));
    println!("worst frame, later refresh intervals  {}", summary(&warm_worst));
    println!("frame that switches a mod on or off   {}", summary(&edits));
    println!("full read after add/remove (sync)     {}", summary(&full));
    println!("background scan, nothing hashed yet    {}", summary(&cold_scan));
    println!("background scan after an edit          {}", summary(&warm_scan));
    println!("typical frame (median per interval)   {}", summary(&idle));
}
