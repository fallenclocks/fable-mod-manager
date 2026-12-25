# Fable Mod Manager — UX Audit & Feature Blueprint

**Status:** Draft Specification  
**Date:** 2026-12-20  
**Scope:** `fable-mod-manager` (Windows x64 desktop shell) and shared crates (`fablex-mods-app`, `fablex-install`, `fablex-cli`)

## 1. Executive Summary

`fable-mod-manager` is a lightweight, native Rust/`egui` (DirectX 12) Windows shell around `fablex-mods-app` and `fablex-install`. It already nails safety, visual identity, speed, and zero-risk onboarding (via the opt-in **Try sample library** flow).

However, a new player **cannot** yet download the portable archive, point it at a vanilla *Fable* installation, and immediately start playing. Closing that gap—and pairing it with engine-aware features generic managers cannot easily match—positions **Fable Mod Manager** as the flagship default alongside continued compatibility with **Vortex** (`vortex-extension/`) and **Mod Organizer 2** (`mo2-plugin/`).

> **Repo state note (2026-12-20):** During inspection, `C:\dev\fable-ext\crates` switched branches and no longer contained `fablex-mods-app` or `fablex-install`, which `fable-mod-manager\Cargo.toml` references as sibling path dependencies. Ensure the branch containing those crates is checked out (or extracted to a shared repo/crate version) before implementing code changes.

---

## 2. Why a Dedicated Mod Manager?

- **Engine-specific intelligence:** Tools like **Fluffy Mod Manager** (RE Engine), **Frosty** (Frostbite), **BG3 Mod Manager**, and **Stardrop** (Stardew Valley) succeed because general-purpose managers lack deep knowledge of game-specific load orders, address libraries, patching rules, and save dependencies.
- **No account or Electron overhead:** **Gale** and **r2modman** won communities over with tiny, instant-start native apps that work 100% offline with zero ads or sluggish web wrappers.
- **Zero-friction trust & onboarding:** Players want a single download that detects *Fable*, sets up `FableExt`, explains errors in plain English, and launches the game.
- **Universal ecosystem posture:** Keeping `fable-ext` as the universal baseline (with no `.exe` bundled in the core archive) keeps MO2 and Vortex power users happy while making `fable-mod-manager` the best-in-class default.

---

## 3. Competitive Benchmark Summary

| Area | Best-in-class pattern | Reference managers | Fable Mod Manager today |
| --- | --- | --- | --- |
| First-run setup | Auto-detect game + one-click loader install | Vortex, Modrinth, Gale | Manual picker; requires `FableExtMods/` to already exist |
| Launching | Built-in **Play (Modded / Vanilla)** button | MO2, Gale, Prism | Missing |
| Profiles / Loadouts | Shareable export codes + per-profile configs & order | r2modman, Gale, Modrinth | Local switch snapshots with diff & undo |
| Mod configuration | Visual GUI editor (toggles, sliders, inputs) | Gale | Missing (open folder & edit manually) |
| Conflicts & order | Drag-and-drop load order + file-level conflict view | MO2, Vortex | Solver diagnostics only; no drag-and-drop UI |
| Updates & deps | One-click app, runtime, mod & dependency updates | Modrinth, Stardrop, Gale | Manual `.exe` and runtime replacement |
| Ecosystem import | One-click migration from competing managers | Gale (r2modman/Thunderstore) | Read-only respect for MO2/Vortex folders |
| Footprint & speed | Native, fast startup, tiny resource usage | Gale (~15 MB), Prism (Qt) | Strong (native Rust + `egui` / DX12) |

---

## 4. Current-State UX & Code Audit

### Strengths to Keep
- **Visual identity:** Cohesive dark teal/slate palette (`INK`, `SURFACE`, `ACCENT`, `REVIEW_GOLD`), procedural *Fable*-themed landscape in `onboarding.rs`, and procedurally rasterized multi-size `.ico` in `build.rs`.
- **Safety-first architecture:** Staged install preview modals, explicit native-code trust confirmations (`native.rs`), TOCTOU destination snapshots (`Destination::capture`), symlink/junction rejection (`sample.rs`), Unicode-safe atomic `game-folder.txt` persistence (`settings.rs`), and read-only respect for MO2/Vortex-managed mods.
- **Zero-risk onboarding:** Opt-in **Try sample library** (`%LOCALAPPDATA%\FableModManager\Samples`) with 4 MIT-licensed Lua examples so players can test switching, loadouts, and installs before launch.
- **Accessibility & responsiveness:** AccessKit labels on row/icon controls, compact-window layout down to `640×400`, and non-blocking `Doctor` background worker threads.

### Friction Points to Fix
1. **No automatic game discovery (`fablex-cli/src/commands/doctor.rs`):** `resolve_game_dir()` only checks `--game-dir`, relative paths to the `.exe`, and up to 3 parents of `cwd`. It ignores Steam `libraryfolders.vdf` (AppID `2769570`), Windows registry, Xbox/Game Pass, and Epic.
2. **Requires `FableExtMods/` to already exist (`settings.rs`, `desktop.rs`):** Both `valid_game()` and `startup_game()` reject vanilla *Fable* folders that do not yet have `FableExtMods/`.
3. **No game launcher:** Players must leave the manager and launch *Fable* separately in Steam.
4. **Modal fatigue (`app.rs`, `loadouts.rs`, `native.rs`):** Installing, removing, enabling native code, loadouts, and Doctor all open popups. Moving to a **split master-detail workspace** lets users browse mods on the left while inspecting details, configs, conflicts, and diagnostics on the right.
5. **Header action hierarchy (`library.rs`):** Toolbar buttons (`Install mod…`, `Install folder…`, `Loadouts`, `Tools`) carry equal visual weight. Needs a primary **Play Fable** split button (`Modded` / `Vanilla`), a merged **Add Mod** split button, and a top-level **Loadouts** dropdown switcher.
6. **Raw JSONL log handoff (`app.rs`):** `Tools > Open log` opens `_runtime/logs/fablex.jsonl` directly in the OS default viewer. Replace with an in-app human-readable log viewer plus a secondary "Open raw log" action.
7. **Single-instance archive handoff (`desktop.rs`):** Double-clicking or passing a `.zip` while running spawns a second window instead of forwarding the archive path to the existing instance over IPC.
8. **Single vertical detail block (`details.rs`):** Combine description, trust, markers, paths, and solver diagnostics into clean right-hand inspector tabs: **Overview**, **Settings**, **Conflicts**, and **Files / Logs**.

---

## 5. Prioritized Feature Blueprint

### P0 — "Download, Point, and Play" (Launch Blockers)

1. **Multi-Store Auto-Discovery**
   - Scan Steam `libraryfolders.vdf` / app manifest (`2769570`), Windows uninstall registry keys, Xbox/Game Pass folders, and Epic manifests on startup.
   - Keep the manual folder picker as a fallback and allow saving multiple discovered installations.
2. **One-Click FableExt Bootstrap & Repair**
   - Accept vanilla *Fable* directories (detected via `Fable.exe`, no `FableExtMods/`).
   - Provide a one-click flow to deploy `FableExt`, create `FableExtMods/`, and install/verify the matching address-library ID table.
3. **Play Modded / Play Vanilla Launcher**
   - Primary header split button launching via Steam protocol or direct executable, with optional custom launch arguments.
   - Clean "Play Vanilla" bypass without deleting or disabling user mod files.
   - Accurate running-game detection and lock banner.
4. **Unified Verified Updater**
   - Built-in self-updater for `fable-mod-manager`, `FableExt` runtime, and address-library ID table via GitHub Releases.
   - Mandatory SHA-256 verification and signature checks before swapping binaries; keep clear rollback backups.
5. **Single-Instance File Handoff (IPC)**
   - Forward CLI or shell-opened `.zip`/folder paths to an already-running manager window over a local named pipe and bring it to the foreground.
6. **Readable In-App Log Panel**
   - Parse `_runtime/logs/fablex.jsonl` (and plain-text mirror) into a filterable, color-coded feed with severity pills, search, and click-to-jump links to the offending mod.

### P1 — Modern Ergonomics & Differentiators (Beat MO2 & Vortex)

7. **Master-Detail UI Redesign**
   - Left pane: searchable, filterable mod list with clean status badges, compact switches, and multi-select bulk actions.
   - Right pane: tabbed inspector (**Overview**, **Settings**, **Conflicts**, **Files / Logs**) to eliminate popup fatigue.
8. **Visual Mod Config Editor (Gale-style)**
   - Parse each mod's `config.defaults.toml` and current player overrides into native checkboxes, sliders, dropdowns, number inputs, and reset-to-default buttons.
   - Validate types and ranges before writing atomically; never lose user comments/settings on unrelated updates.
9. **Drag-and-Drop Load Order & Category Separators (MO2-style)**
   - Reorder mods visually via drag-and-drop (plus keyboard move shortcuts for accessibility).
   - Support collapsible category dividers (*Core Frameworks*, *Gameplay*, *NPCs & World*, *UI*, *Visuals*) for large mod lists.
10. **Per-File Conflict & Override Viewer (MO2 + Vortex hybrid)**
    - Display concise badges (*"Overrides 2 mods"* / *"Overridden by X"*).
    - Click to inspect colliding files, pick the winning mod, or hide an individual conflicting file without deleting or reinstalling the archive.
11. **Full-State Loadouts & Shareable Export Codes (r2modman / Gale-style)**
    - Upgrade loadouts from on/off switches only to **switches + load order + per-loadout configs + pinned versions**.
    - Export/import as a compact copy-paste share code so friends can replicate an exact playthrough setup. Older `.fmmpack.zip` files still open. A private `.fmmbackup.zip` moves a whole setup, mods included, to another PC of the same player.
    - Keep preview diff + one-click undo on every loadout switch.
12. **One-Click Dependency Resolution**
    - When installing or enabling a mod with missing or disabled dependencies, offer a single **"Enable / Install required dependencies"** action instead of only showing FX error codes.
13. **Guided Crash Bisector ("Find the Crashing Mod")**
    - 1-click binary search wizard: disable half of active mods → launch → user marks *Worked* or *Crashed* → narrow automatically until the culprit (or conflicting pair) is isolated (~7 launches for 100 mods).
    - Save and restore the original loadout automatically when finished or cancelled.

### P2 — Long-Term Moat & Killer Features

14. **Save-Game & Co-Save Dependency Guard**
    - Read each *Fable* save's mod snapshot (tying into FableExt's `_cosave_vault` design).
    - Warn *before* launching if a save references missing, disabled, or downgraded mods, with a one-click **"Restore this save's loadout"** button.
15. **Game-Update Shield & Rollback Guidance**
    - Detect when *Fable* patches and the executable hash changes before launch.
    - Display a calm status card (*"Fable updated — ID table needs refresh"*) with one-click ID-table update or safe vanilla launch.
16. **Dry-Run Update Diffs**
    - Before updating any mod or loadout, show added/removed files, changed native binaries, new config keys, and any newly broken dependencies.
17. **Live Hot-Reload & `F10` Status Bridge**
    - While *Fable* is running with `FableExt`, display a live status indicator allowing authors and players to trigger Lua reloads, inspect runtime errors, or manage `F10` exclusions without alt-tabbing between raw files.
18. **One-Click MO2 / Vortex Import**
    - Detect existing MO2 or Vortex *Fable* profiles and offer a clean migration into Fable Mod Manager while preserving read-only coexistence for users who stay on other managers.
19. **Support Bundle Generator**
    - One-click copyable/exportable diagnostic bundle (app version, FableExt/ID-table status, active loadout, recent errors, scrubbed of personal paths) for fast Discord/GitHub bug reports.
20. **Optional Online Mod Browser & `nxm://` Integration (Strict Offline-First)**
    - Opt-in mod browsing, update checks, and one-click dependency downloads.
    - Zero mandatory login: every local management, profile, config, and diagnostic feature remains 100% functional offline.

---

## 6. Recommended Build Sequence

1. **Pre-Launch Core (P0):** Multi-store auto-discovery → vanilla folder acceptance + FableExt bootstrap → **Play Modded / Vanilla** button → single-instance IPC handoff → in-app readable log panel → verified updater.
2. **Launch Window Differentiators (P1):** Master-detail inspector layout → visual TOML config editor → drag-and-drop load order + separators → full-state loadouts + export codes → dependency auto-resolution → Crash Bisector.
3. **Post-Launch Moat (P2):** Save/co-save dependency guard → game-update shield → dry-run update diffs → live hot-reload/`F10` bridge → MO2/Vortex migration → support bundle → optional online browser / `nxm://`.

---

## 7. Non-Negotiable Quality Bars

- **Zero VirusTotal / bundling regressions:** Keep standalone `.exe` binaries out of the core `fable-ext` release archive.
- **Native speed & small footprint:** Stay pure Rust + `egui` / DX12 with zero Electron/browser runtime bloat.
- **Offline-first & privacy-respecting:** No telemetry, no forced accounts, all local workflows work without internet access.
- **Safe file operations:** Maintain atomic writes, TOCTOU checks before commits, explicit native-code trust gates, and symlink/junction validation.
- **Accessible by default:** Preserve keyboard navigation and AccessKit labels for every new interactive control.
