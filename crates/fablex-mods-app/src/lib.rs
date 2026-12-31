//! `FableExt Mods` — small Windows desktop app to install, switch, and remove FableExt mods
//! without a mod manager (`#287`).
//!
//! All GUI and Win32 dependencies are strictly gated behind `cfg(windows)` so Linux CI builds
//! and tests remain completely unaffected.

#![deny(missing_docs)]

pub mod bootstrap;
pub mod config_editor;
pub mod conflicts;
pub(crate) mod shared_changes;
pub mod discovery;
#[cfg(windows)]
pub mod ipc;
pub mod launcher;
pub mod log_viewer;
pub mod updater;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod benchmark;
#[cfg(windows)]
pub mod bisector;
#[cfg(windows)]
pub mod cosave_guard;
#[cfg(windows)]
mod data_explorer;

mod dates;
#[cfg(windows)]
mod wording;
#[cfg(windows)]
mod whats_new;
#[cfg(windows)]
pub mod diff_view;
#[cfg(windows)]
pub mod f10_bridge;
#[cfg(windows)]
pub mod fableext_setup;
#[cfg(windows)]
mod game_menu;
#[cfg(windows)]
mod game_menu_ui;
#[cfg(windows)]
mod gamepad_picture;
#[cfg(windows)]
mod controllers;
#[cfg(windows)]
mod game_fit;
#[cfg(windows)]
pub mod game_support;
#[cfg(windows)]
pub mod global_config;
#[cfg(windows)]
pub mod hash_cache;
#[cfg(windows)]
pub mod history;
#[cfg(windows)]
mod home_dashboard;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod parts;
#[cfg(windows)]
pub mod importer;
#[cfg(windows)]
mod inspector;
#[cfg(windows)]
pub mod install_diff;
#[cfg(windows)]
mod kept_copies_ui;
#[cfg(windows)]
mod last_session;
#[cfg(windows)]
mod logo;
#[cfg(windows)]
pub mod mod_formats;
#[cfg(windows)]
pub mod mod_insights;
#[cfg(windows)]
mod old_copies_ui;
#[cfg(windows)]
mod option_pictures;
#[cfg(windows)]
pub mod online;

pub mod power_tools;
#[cfg(windows)]
mod save_backups_ui;
#[cfg(windows)]
mod scan;

mod setting_drafts;
#[cfg(windows)]
mod setup_report;
#[cfg(windows)]
mod source_links_ui;
#[cfg(windows)]
pub mod support_bundle;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod tools_extra;
#[cfg(windows)]
mod ui_panels;
#[cfg(windows)]
pub mod update_shield;
#[cfg(windows)]
pub mod vanilla_restore;
#[cfg(windows)]
pub mod win_shell;

/// Canonical workspace crate name for `fablex-mods-app`.
pub const CRATE_NAME: &str = "fablex-mods-app";

#[cfg(windows)]
pub use app::{AppPlatform, GameFinder, KnownFolder, ModsApp, OnlineSetup, WinShellPlatform};
#[cfg(all(windows, feature = "test-support"))]
pub use controllers::{pretend as pretend_controller, Connected, Held, Kind as ControllerKind};
#[cfg(windows)]
pub use theme::{app_window_icon, AccentColor, ThemeMode, UiScale, ViewDensity};
#[cfg(windows)]
pub use win_shell::{
    focus_existing_window, install_windows_fonts, load_windows_fonts, SingleInstanceGuard,
};
