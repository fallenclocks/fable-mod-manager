#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

#[cfg(windows)]
mod auto_update;
#[cfg(windows)]
mod fableext_backend;
#[cfg(any(windows, test))]
mod sample;
#[cfg(any(windows, test))]
mod settings;
#[cfg(windows)]
mod web_backend;

#[cfg(windows)]
fn main() -> eframe::Result {
    use std::path::PathBuf;

    use fablex_cli::commands::doctor::resolve_game_dir;
    use fablex_mods_app::{
        discovery, focus_existing_window, install_windows_fonts, ipc, online, ModsApp, OnlineSetup,
        SingleInstanceGuard, WinShellPlatform,
    };

    let mut explicit_game_dir: Option<PathBuf> = None;
    let mut initial_paths: Vec<PathBuf> = Vec::new();
    let mut allow_multiple_instances = false;
    let mut after_update = false;

    let texts: Vec<String> =
        std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // A browser starts the app like this. With such a link nothing else on the line counts, so a
    // link can never change how the app starts.
    let outside_link = online::link_handler::link_argument(&texts);
    let others = if outside_link.is_some() { 0 } else { usize::MAX };
    let mut args = std::env::args_os().skip(1).take(others);
    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        if s == "--game-dir" {
            if let Some(val) = args.next() {
                explicit_game_dir = Some(PathBuf::from(val));
            }
        } else if let Some(rest) = s.strip_prefix("--game-dir=") {
            explicit_game_dir = Some(PathBuf::from(rest));
        } else if s == "--allow-multiple-instances" {
            allow_multiple_instances = true;
        } else if s == "--after-update" {
            after_update = true;
        } else if !s.starts_with('-') {
            let p = PathBuf::from(arg);
            let abs = if p.is_absolute() {
                p
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(&p))
                    .unwrap_or(p)
            };
            initial_paths.push(abs);
        }
    }

    let state_dir =
        std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("FableModManager"));
    if !allow_multiple_instances && explicit_game_dir.is_none() {
        if let Some(dir) = &state_dir {
            if !initial_paths.is_empty()
                && ipc::try_send_paths(dir, &initial_paths).unwrap_or(false)
            {
                focus_existing_window();
                return Ok(());
            }
        }
    }

    if let (Some(link), Some(dir)) = (&outside_link, &state_dir) {
        let hand_over = || link.as_ref().is_ok_and(|l| ipc::try_send_link(dir, l).unwrap_or(false));
        for _ in 0..50 {
            if hand_over() {
                focus_existing_window();
                return Ok(());
            }
            // Nobody took it. Either the app is not running, or it is just starting.
            match SingleInstanceGuard::try_acquire() {
                Some(guard) => {
                    drop(guard);
                    break;
                }
                None if link.is_err() => {
                    focus_existing_window();
                    return Ok(());
                }
                None => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
    }

    let _single_instance = if allow_multiple_instances {
        None
    } else if after_update {
        // Wait briefly for the previous process being replaced to exit and release its mutex.
        let mut acquired = None;
        for _ in 0..50 {
            if let Some(guard) = SingleInstanceGuard::try_acquire() {
                acquired = Some(guard);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        match acquired {
            Some(guard) => Some(guard),
            None => return Ok(()),
        }
    } else {
        match SingleInstanceGuard::try_acquire() {
            Some(guard) => Some(guard),
            None => return Ok(()),
        }
    };
    if let Ok(exe_path) = std::env::current_exe() {
        fablex_mods_app::updater::cleanup_old_exe_backup(&exe_path);
    }
    let link_handler = std::env::current_exe().ok().zip(state_dir.as_ref()).map(|(exe, dir)| {
        let registry = Box::new(online::link_handler::WindowsLinkRegistry::default());
        online::link_handler::LinkHandler::new(registry, exe, dir)
    });
    let ipc_server = if allow_multiple_instances {
        None
    } else {
        state_dir.and_then(|dir| ipc::IpcServer::start(dir).ok())
    };

    let prefs = settings::Preferences::local();
    let saved = prefs.clone();
    // Runs on a worker thread, as the drive may be slow. Without a folder the stores are searched.
    let known_folder = move || match explicit_game_dir.as_deref() {
        Some(explicit) => resolve_game_dir(Some(explicit)).or_else(|| {
            let abs = std::path::absolute(explicit).unwrap_or_else(|_| explicit.to_path_buf());
            discovery::is_valid_game_or_vanilla(&abs).then_some(abs)
        }),
        None => resolve_game_dir(None).or_else(|| {
            saved
                .as_ref()
                .and_then(settings::Preferences::load)
                .filter(|game| !sample::is_sample(game))
        }),
    };

    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(ref mut create_new) = wgpu_options.wgpu_setup {
        create_new.instance_descriptor.backends = wgpu::Backends::DX12;
        create_new.power_preference = wgpu::PowerPreference::LowPower;
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fable Mod Manager")
            .with_icon(std::sync::Arc::new(fablex_mods_app::app_window_icon()))
            .with_inner_size([1024.0, 680.0])
            .with_min_inner_size([640.0, 400.0])
            .with_drag_and_drop(true),
        wgpu_options,
        ..Default::default()
    };

    eframe::run_native(
        "Fable Mod Manager",
        native_options,
        Box::new(move |cc| {
            install_windows_fonts(&cc.egui_ctx);
            let mut app = ModsApp::start(known_folder, initial_paths, Box::new(WinShellPlatform));
            app.set_sample_library(sample::open);
            app.set_update_backend(std::sync::Arc::new(
                auto_update::GitHubUpdateBackend::from_env_or_default(),
            ));
            app.set_fableext_backend(std::sync::Arc::new(fableext_backend::GitHubFableExtBackend));
            app.set_online(OnlineSetup {
                web: std::sync::Arc::new(web_backend::CurlWeb::default()),
                nexus: nexus_config(),
                secrets: std::sync::Arc::new(online::secrets::WindowsCredential::nexus()),
                links: link_handler,
            });
            if let Some(link) = outside_link {
                app.open_outside_link(link);
            }
            if let Some(server) = ipc_server {
                app.set_ipc_server(server);
            }
            if let Some(prefs) = prefs {
                app.set_theme_mode(prefs.load_theme());
                app.set_view_density(prefs.load_density());
                app.set_accent_color(prefs.load_accent());
                app.set_ui_scale(prefs.load_scale());
                // Without a saved answer the app asks first and contacts nobody.
                if let Some(enabled) = prefs.load_auto_update_check() {
                    app.set_auto_check_updates(enabled);
                }
                let prefs_for_notes = prefs.clone();
                app.set_whats_new(prefs.load_seen_notes(), move |seen| {
                    let _ = prefs_for_notes.save_seen_notes(seen);
                });
                let prefs_for_theme = prefs.clone();
                app.set_on_theme_changed(move |mode| {
                    let _ = prefs_for_theme.save_theme(mode);
                });
                let prefs_for_density = prefs.clone();
                app.set_on_density_changed(move |density| {
                    let _ = prefs_for_density.save_density(density);
                });
                let prefs_for_accent = prefs.clone();
                app.set_on_accent_changed(move |accent| {
                    let _ = prefs_for_accent.save_accent(accent);
                });
                let prefs_for_scale = prefs.clone();
                app.set_on_scale_changed(move |scale| {
                    let _ = prefs_for_scale.save_scale(scale);
                });
                let prefs_for_updates = prefs.clone();
                app.set_on_auto_update_changed(move |enabled| {
                    let _ = prefs_for_updates.save_auto_update_check(enabled);
                });
                app.set_on_game_dir_changed(move |dir| {
                    if !sample::is_sample(dir) {
                        let _ = prefs.save(dir);
                    }
                });
            }
            Ok(Box::new(app))
        }),
    )
}

/// Test builds take a personal key, and Fable's name on Nexus Mods from the environment.
#[cfg(windows)]
fn nexus_config() -> fablex_mods_app::online::NexusConfig {
    use fablex_mods_app::online::NexusConfig;

    if cfg!(feature = "nexus-testing") {
        NexusConfig::for_testers(std::env::var("FMM_NEXUS_GAME").ok())
    } else {
        NexusConfig::released()
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("Fable Mod Manager requires Windows x64.");
    std::process::ExitCode::FAILURE
}
