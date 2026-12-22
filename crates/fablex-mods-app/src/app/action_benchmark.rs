//! How long each player action keeps the window from answering, with 200 mods and a 512 MB game.
//!
//! Ignored by default because it writes about 800 MB to a temporary folder. Run it with:
//!
//! ```text
//! cargo test --release -p fablex-mods-app --locked --lib action_benchmark -- --ignored --nocapture
//! ```
//!
//! "Blocked" is the longest single stretch of work on the window's thread: the call an action
//! makes or the slowest frame until its result shows. "Done" is how long the player waits for the
//! result. Files are in the system's cache, so a real disk is slower.

use std::fs::{self, File};
use std::io::Write;

use egui_kittest::Harness;
use tempfile::TempDir;

use super::scan_tests::{make_library, BROKEN};
use super::*;

const MODS: usize = 200;
const EXE_MB: usize = 512;
const RUNS: usize = 3;

#[derive(Debug)]
struct Picker(PathBuf);

impl AppPlatform for Picker {
    fn pick_mod_archive(&mut self) -> Option<PathBuf> {
        None
    }
    fn pick_mod_folder(&mut self) -> Option<PathBuf> {
        None
    }
    fn open_local_path(&mut self, _path: &Path) -> Result<(), String> {
        Ok(())
    }
    fn pick_game_folder(&mut self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}

fn write_file(path: &Path, megabytes: usize, seed: u8) {
    let block: Vec<u8> = (0..1 << 20)
        .map(|i: usize| ((i * 31) ^ (i >> 7)) as u8 ^ seed)
        .collect();
    let mut file = File::create(path).unwrap();
    for _ in 0..megabytes {
        file.write_all(&block).unwrap();
    }
}

fn build_library(game: &Path) {
    let mods_dir = game.join("FableExtMods");
    fs::create_dir_all(mods_dir.join("_runtime/logs")).unwrap();
    write_file(&game.join("Fable.exe"), EXE_MB, 7);
    fs::write(game.join("version.dll"), b"").unwrap();
    for i in 0..MODS {
        let id = format!("bench_{i:03}");
        let dir = mods_dir.join(&id);
        fs::create_dir_all(dir.join("assets/textures")).unwrap();
        fs::write(
            dir.join("manifest.json"),
            format!(r#"{{"schema_version": 1, "mod_id": "{id}", "name": "Bench {i:03}", "version": "1.0.0"}}"#),
        )
        .unwrap();
        fs::write(dir.join("config.defaults.toml"), "damage = 1.5\n").unwrap();
        for a in 0..7 {
            let name = if a == 0 { format!("shared_{}.dds", i / 10) } else { format!("{id}_{a}.dds") };
            fs::write(dir.join("assets/textures").join(name), vec![a as u8; 4096]).unwrap();
        }
        if i % 5 == 0 {
            fs::create_dir_all(dir.join("plugins")).unwrap();
            write_file(&dir.join("plugins/native.dll"), 3, i as u8);
        }
    }
}

fn mod_zip(path: &Path, id: &str, megabytes: usize) {
    let noise: Vec<u8> = (0..megabytes << 20)
        .scan(0x9E37_79B9_u32, |x, _| {
            *x ^= *x << 13;
            *x ^= *x >> 17;
            *x ^= *x << 5;
            Some(*x as u8)
        })
        .collect();
    let manifest = format!(r#"{{"schema_version": 1, "mod_id": "{id}", "name": "{id}", "version": "1.0.0"}}"#);
    fablex_install::write_zip_entries(
        path,
        &[
            (format!("{id}/manifest.json"), manifest.into_bytes()),
            (format!("{id}/assets/big.dds"), noise),
        ],
    )
    .unwrap();
}

struct Bench {
    harness: Harness<'static, ModsApp>,
    slowest_frame: Arc<std::sync::Mutex<Duration>>,
    results: BTreeMap<String, Vec<(Duration, Duration)>>,
}

impl Bench {
    fn open(&mut self, app: ModsApp) {
        *self = Self {
            results: std::mem::take(&mut self.results),
            ..Self::new(app)
        };
    }

    fn new(app: ModsApp) -> Self {
        let slowest_frame = Arc::new(std::sync::Mutex::new(Duration::ZERO));
        let slowest = Arc::clone(&slowest_frame);
        let harness = Harness::builder()
            .with_size(egui::Vec2::new(1100.0, 700.0))
            .with_context_setup(crate::install_windows_fonts)
            .build_ui_state(
                move |ui, app: &mut ModsApp| {
                    let start = Instant::now();
                    app.render(ui);
                    let mut slowest = slowest.lock().unwrap();
                    *slowest = slowest.max(start.elapsed());
                },
                app,
            );
        let mut bench = Self {
            harness,
            slowest_frame,
            results: BTreeMap::new(),
        };
        bench.settle();
        bench
    }

    fn settle(&mut self) {
        let start = Instant::now();
        self.harness.run_steps(3);
        while self.harness.state().is_scanning() {
            assert!(start.elapsed() < BROKEN);
            self.harness.step();
            std::thread::sleep(Duration::from_millis(2));
        }
        self.harness.run_steps(3);
    }

    fn time(&mut self, name: &str, act: impl FnOnce(&mut ModsApp), done: impl Fn(&ModsApp) -> bool) {
        *self.slowest_frame.lock().unwrap() = Duration::ZERO;
        let start = Instant::now();
        act(self.harness.state_mut());
        let call = start.elapsed();
        loop {
            self.harness.step();
            if done(self.harness.state()) {
                break;
            }
            assert!(start.elapsed() < BROKEN, "{name}");
            std::thread::sleep(Duration::from_millis(2));
        }
        let waited = start.elapsed();
        let blocked = call.max(*self.slowest_frame.lock().unwrap());
        self.results.entry(name.to_owned()).or_default().push((blocked, waited));
        self.settle();
    }
}

#[test]
#[ignore = "benchmark: writes about 800 MB to a temporary folder"]
fn how_long_each_action_blocks_the_window() {
    let tmp = TempDir::new().unwrap();
    let (small, game) = (tmp.path().join("Small"), tmp.path().join("Fable"));
    make_library(&small, &["mod_a"]);
    build_library(&game);
    let mods = game.join("FableExtMods");
    let zip = tmp.path().join("big.zip");
    mod_zip(&zip, "big_mod", 64);
    let now = |_: &ModsApp| true;

    let new_app = || ModsApp::new(Some(small.clone()), Vec::new(), Box::new(Picker(game.clone())));
    let mut b = Bench::new(new_app());
    for run in 0..RUNS {
        if run > 0 {
            b.open(new_app());
        }
        b.time("choose game folder", ModsApp::pick_and_open_game_folder, |app| {
            app.report().is_some_and(|r| r.mods.len() >= MODS)
        });
        b.time(
            "check my setup",
            |app| app.navigate_to_page(ActivePage::Doctor),
            |app| app.doctor_report_text.is_some(),
        );
        for page in [
            ActivePage::Mods,
            ActivePage::Home,
            ActivePage::Loadouts,
            ActivePage::FixProblem,
            ActivePage::DataConflicts,
            ActivePage::Logs,
            ActivePage::Bisector,
            ActivePage::Updates,
            ActivePage::Preferences,
        ] {
            b.time(&format!("page {page:?}"), |app| app.navigate_to_page(page), now);
        }
        for tab in [
            ToolsTab::SaveGuard,
            ToolsTab::Benchmark,
            ToolsTab::Downloads,
            ToolsTab::History,
            ToolsTab::Security,
            ToolsTab::CleanVanilla,
            ToolsTab::ImportProfile,
            ToolsTab::RuntimeF10,
            ToolsTab::SupportBundle,
        ] {
            let open = |app: &mut ModsApp| {
                app.tools.benchmark_report = None;
                app.tools.tab = tab;
                app.navigate_to_page(ActivePage::Tools);
            };
            b.time(&format!("tool {tab:?}"), open, |app| {
                app.tools.tab != ToolsTab::Benchmark || app.tools.benchmark_report.is_some()
            });
        }
        b.harness.state_mut().navigate_to_page(ActivePage::Mods);
        b.settle();
        b.time("switch one mod", |app| app.commit_single_mod_toggle("bench_001".to_owned(), run % 2 == 1), now);
        let ids: Vec<String> = (0..MODS).map(|i| format!("bench_{i:03}")).collect();
        b.time("switch all mods off", |app| app.apply_bulk_mod_switch(&ids, false, "bench"), now);
        b.time("switch all mods on", |app| app.apply_bulk_mod_switch(&ids, true, "bench"), now);
        b.time("move a mod", |app| app.move_mod_by("bench_001", 1), now);
        b.time("auto-sort", ModsApp::auto_sort_load_order, now);
        b.time("refresh button", ModsApp::refresh_and_rehash, |app| !app.is_rehashing());
        b.time("open FableExt setup", ModsApp::open_fableext_setup, now);
        b.harness.state_mut().close_top_dialog();
        b.settle();
        b.time(
            "hide game update notice",
            |app| app.run_attention_action(AttentionAction::AcceptGameUpdate),
            now,
        );
        b.time("save loadout", |_| drop(fablex_install::save_loadout(&mods, "Bench").unwrap()), now);
        let loadout = list_loadouts(&mods).remove(0);
        b.time("preview loadout", |_| drop(preview_loadout(&mods, &loadout, &ids)), now);
        b.time(
            "apply loadout",
            |app| {
                fablex_install::apply_full_loadout(&mods, &loadout, &ids).unwrap();
                app.refresh_all_settings();
            },
            now,
        );
        b.time("back up settings", |_| drop(fablex_install::export_config_backup_zip(&mods).unwrap()), now);
        let pack = LibraryRead::Modpack { name: "Bench".to_owned(), with_mods: true, with_links: false };
        b.time(
            "save modpack with mods",
            |app| app.request_read(pack.clone()),
            |app| !app.is_reading(&pack),
        );
        b.time(
            "support report",
            |app| {
                app.tools.support_bundle_text.clear();
                app.request_read(LibraryRead::SupportReport);
            },
            |app| !app.tools.support_bundle_text.is_empty(),
        );
        b.time("save file fingerprints", |app| {
            app.request_read(LibraryRead::RememberFiles);
        }, |app| !app.is_reading(&LibraryRead::RememberFiles));
        b.time("compare file fingerprints", |app| {
            app.request_read(LibraryRead::CompareFiles);
        }, |app| !app.is_reading(&LibraryRead::CompareFiles));
        b.time("read a 64 MB mod zip", |app| app.queue_install_path(zip.clone()), |app| {
            app.active_install_plan.is_some()
        });
        b.time("install it", |app| {
            app.install_confirmed_plan();
        }, |app| !app.is_changing_library());
        assert!(mods.join("big_mod/assets/big.dds").is_file());
        // Not `remove_mod`, which would leave 64 MB in the Recycle Bin of whoever runs this.
        let gone = mods.join("big_mod");
        b.time("delete it", |app| {
            let read = app.library_reader();
            app.write_library(String::new(), move || {
                fs::remove_dir_all(gone).unwrap();
                let read = read();
                Box::new(move |app| app.show_changed_library(read))
            });
        }, |app| !app.is_changing_library());
        b.time("check a 64 MB download", |_| drop(updater::sha256_file_hex(&zip).unwrap()), now);
        b.time("turn all mods off", ModsApp::execute_clean_vanilla_restore, |app| !app.is_changing_library());
        b.time("turn mods back on", ModsApp::execute_remount_modded, |app| !app.is_changing_library());
    }

    let mut rows: Vec<_> = b
        .results
        .iter()
        .map(|(name, runs)| {
            let mut blocked: Vec<f64> = runs.iter().map(|r| r.0.as_secs_f64() * 1e3).collect();
            let mut done: Vec<f64> = runs.iter().map(|r| r.1.as_secs_f64() * 1e3).collect();
            blocked.sort_by(f64::total_cmp);
            done.sort_by(f64::total_cmp);
            (blocked[RUNS / 2], blocked[RUNS - 1], done[RUNS / 2], name)
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("\nblocked median / worst, done median (ms), {RUNS} runs");
    for (median, worst, done, name) in rows {
        println!("{median:8.0} {worst:8.0} {done:8.0}  {name}");
    }
}
