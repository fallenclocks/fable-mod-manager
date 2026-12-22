# Fable Mod Manager — Handoff for Antigravity

**Date:** 2026-12-20  
**Workspace:** `C:\dev\fable-mod-manager`  
**Independent companion repo:** `C:\dev\fable-ext` (do **not** modify `fable-ext` or add GUI crates/binaries to it)

---

## 1. Architecture & Repo Boundaries

- **`fable-ext`** stays 100% independent of `fable-mod-manager`. Normal installs and Nexus archives must never include `fablex-mods-app` or `fable-mod-manager.exe`.
- **`fable-mod-manager`** is now a standalone Cargo workspace:
  - `members = [".", "crates/fablex-install", "crates/fablex-mods-app"]`
  - `crates/fablex-install` and `crates/fablex-mods-app` were extracted from `fable-ext` branch `codex/manager-package` (`f7e4948`) into `C:\dev\fable-mod-manager\crates\`.
  - Reusable core libraries (`fablex-addrlib`, `fablex-bridge-api`, `fablex-scene`, `fablex-sdk`, `fablex-cli`) are referenced from `../fable-ext/crates/...` (swap to pinned git rev/tags when publishing standalone).
  - GUI dependencies (`eframe 0.38.1`, `egui 0.38.1`, `wgpu 30.0`, `egui_kittest 0.38.1`) live strictly inside `fable-mod-manager`.

## 2. What Was Completed

### P0 Backend Modules (`C:\dev\fable-mod-manager\src\`, pure `std`, `#![forbid(unsafe_code)]`)
- `discovery.rs` — Multi-store auto-discovery: Steam (`libraryfolders.vdf`, `appmanifest_2769570.acf`), Windows registry, Xbox/Game Pass (`XboxGames`), Epic (`.item` manifests). Classifies folders as `Modded` or `Vanilla`.
- `bootstrap.rs` — One-click `FableExtMods/` layout inspection, bootstrap, and repair for vanilla *Fable* folders (with reparse-point/symlink protection).
- `launcher.rs` — **Play Modded / Play Vanilla** launcher (`steam://rungameid/2769570` or direct `Fable.exe`) with reversible `version.dll` ↔ `version.dll.fmm-disabled` bypass toggling.
- `log_viewer.rs` — Zero-dependency parser & filter for `_runtime/logs/fablex.jsonl` (with `fablex.log` plain-text fallback).
- `ipc.rs` — Safe single-instance loopback TCP handoff (`127.0.0.1:0`, random session token) for forwarding CLI/shell-opened archive paths to an existing window.
- `updater.rs` — Semver comparison, streaming FIPS 180-4 SHA-256 verification, `.sha256` manifest parsing, and atomic `.bak`-rollback swap.

### Workspace & Compatibility Fixes
- `Cargo.toml` — Converted to standalone workspace; added `fablex-cli`, `eframe`, `egui`, `wgpu` to root Windows deps.
- `src/settings.rs` — `valid_game()` accepts vanilla *Fable* folders via `discovery::is_valid_game_or_vanilla`.
- `src/main.rs` — Launches `ModsApp::new` directly (matching the extracted `fablex-mods-app` API), starts `IpcServer`, forwards CLI archive paths via `ipc::try_send_paths`, and falls back to `discovery::discover_best()`.
- `crates/fablex-install/Cargo.toml` & `crates/fablex-mods-app/Cargo.toml` — Removed unused `repository.workspace = true`.
- `crates/fablex-install/src/lib.rs` — Aligned with `fablex-scene` on `fable-ext` `main` (`6447887`): removed `player_off_mods` and replaced `check_discovered_mods` with `LoadOrderSolver::solve` + `CheckReport::from_parts`.
- `src/ipc.rs` — Removed unused `mut` warning.
- `src/sample.rs` — Disabled `mod desktop;` (targets newer `ModsApp::set_sample_library` + Loadouts UI API).
- `src/discovery.rs` — Fixed the 2 failing tests:
  1. `parse_reg_query_output`: use `else { continue; }` instead of `?` inside the line loop.
  2. `parse_appmanifest_installdir`: scan all quoted tokens across the file instead of only the first quoted pair per line.

### Documentation
- `docs/FEATURE_BLUEPRINT.md` — Full UX audit, competitive benchmark (MO2, Vortex, r2modman, Gale, Modrinth, Prism, Stardrop), and prioritized P0–P2 feature roadmap.

## 3. Immediate Next Steps for Antigravity

1. Run verification in `C:\dev\fable-mod-manager`:
   ```powershell
   cargo test --workspace
   ```
   All 20 `fable-mod-manager` unit tests should now pass (plus `fablex-install` and `fablex-mods-app` suites).
2. Clean up minor compiler warnings:
   - Dead-code warnings on currently unwired P0 entrypoints (`bootstrap`, `launcher`, `log_viewer::read_recent_entries`, `updater`, `sample::open`).
   - Unused `dev-dependency` warning for `egui_kittest` in root `Cargo.toml` (only needed once `src/sample/tests/desktop.rs` is re-enabled).
3. Wire the P0 modules into `crates/fablex-mods-app` UI:
   - **Header Play button:** `Modded` / `Vanilla` split button backed by `launcher.rs`.
   - **Vanilla onboarding:** Accept vanilla *Fable* folders and offer one-click layout bootstrap backed by `bootstrap.rs`.
   - **In-app Log tab:** Replace raw JSONL OS handoff with a filterable view backed by `log_viewer.rs`.
   - **IPC polling:** Poll `ipc::IpcServer::poll_paths()` in the `egui` frame loop and queue incoming archives into `ModsApp`.
   - **Updater UI:** Surface update checks & SHA-256 verification backed by `updater.rs`.
4. Port/re-enable `src/sample/tests/desktop.rs` once the sample-library & Loadouts UI are wired into `crates/fablex-mods-app`.
5. Keep proceeding through P1/P2 items in `docs/FEATURE_BLUEPRINT.md` (master-detail inspector layout, visual `config.defaults.toml` editor, drag-and-drop load order + separators, shareable loadout codes, Crash Bisector).
