<p align="center">
  <img src="docs/assets/fable-mod-manager-banner.jpg" alt="Fable Mod Manager — Powered by FableExt" width="760">
</p>

# Fable Mod Manager

A Windows x64 desktop app for local, single-player FableExt installations. It uses the same mod library, installer, loadout previews and diagnostics as the launcher bundled with FableExt. Real-game compatibility remains unverified before launch.

## Try it without the game

Choose **Try sample library** on the welcome screen. The first click creates a practice library in `%LOCALAPPDATA%\FableModManager\Samples` with four MIT-licensed Lua examples from FableExt. Switch a mod off, save a loadout, and preview restoring it. You can also install local mods here. The manager does not launch the game or run the scripts.

Reopening the sample library keeps your edits, installed mods and switches. It never replaces your remembered game folder. If the sample folder is damaged or unrecognized, close the manager and move that folder aside before trying again.

## Use your game installation

1. Close the game and open **fable-mod-manager.exe**.
2. If prompted, choose the game folder containing **Fable.exe**. If FableExt is not installed there yet, choose **Install FableExt…** (see below).
3. Drop a local mod zip or folder into the window. Review the install preview before confirming. Native plugins can execute code on your PC. Only install them from trusted sources.
4. Use the library switches or preview a saved loadout. Changes apply on the next launch. If MO2 or Vortex manages your installation, keep managing its files there.

To open a specific installation and preview an archive from PowerShell, run

```powershell
.\fable-mod-manager.exe --game-dir "D:\Games\Fable" "D:\Downloads\My Mod.zip"
```

## Install or update FableExt

**Install FableExt…** is offered while setup is incomplete. Later, use the button at the bottom of the **Updates** page or the command palette. The window can

- look for a release on GitHub, download it and check it against the checksum published there. A release without a checksum is not installed. GitHub is only contacted when you click a button that says so.
- install a runtime zip you already have. The app says plainly when that zip was not compared with GitHub.
- go back to the previous FableExt version.

You see the version, source, size, destination and the files to be replaced before anything is written to the game folder. Mods, settings, saves and loadouts are not replaced. If a step fails, the previous files are put back. If the PC loses power in the middle, open the window again and choose **Put the previous files back**. The rollback copy is in `FableExtMods\_fableext`.

If `version.dll` belongs to another mod, the app asks what to do and keeps a copy. FableExt's fallback `winhttp.dll` is never placed automatically, and a folder that already uses it is not changed.

Close the game first. The app recognises a running game by files Windows has locked (`fablex_core.dll`, `version.dll`, `Fable.exe`). A game started without FableExt can be missed if its program has another name or the folder is write-protected. Files that are in use then make the install fail and roll back.

This has been tested with stand-in files only, not with the real game.

## Build

Use a current stable Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Keep both source repositories side by side.

```text
parent/
  fable-ext/crates/fablex-mods-app/
  fable-ext/examples/
  fable-mod-manager/Cargo.toml
```

From this checkout, run

```powershell
cargo test --locked
cargo run --locked
cargo build --release --locked
```

The tests use temporary folders to check sample creation, edits, damaged libraries and preference isolation. The standalone executable is `target\release\fable-mod-manager.exe`. The build creates the Explorer icon and version details from source. The GUI uses DirectX 12.

The Windows tests drive the sample library through the real UI without opening a window. To render developer previews at both supported test sizes, run the following with a graphics adapter available. The PNGs go to `target/preview/`.

```powershell
cargo test --locked --features preview capture_sample_gallery -- --ignored
```

## Package a portable build

Install Python 3 and `cargo-about` and make them available on `PATH`. With the Cargo dependencies already cached, run this offline packaging command from the manager checkout.

```powershell
.\scripts\package.ps1
```

The script builds the release executable, verifies x64, static Visual C++ runtime linkage and matching debug symbols, then generates license notices. It writes `target\dist\fable-mod-manager-v<version>-win64.zip` and a matching `.zip.sha256` file. Use `-SkipBuild` only to package a release binary you just built from this checkout. Keep the matching `target\release\fable_mod_manager.pdb` for debugging.

Extract the zip into a folder of your choice and launch `fable-mod-manager.exe`. The source repositories are only needed to build the app.

## Updates and troubleshooting

- **Updating the app** — Close the manager and replace its executable. Updating the game runtime and address library is separate. For source builds, update both checkouts and rebuild. Cargo reads the adjacent framework source directly. If its dependencies change, review any resulting changes to this repository's lockfile.
- **Wrong installation** — An explicit `--game-dir` takes precedence, followed by automatic discovery and then the last valid folder you picked. The app stores that choice in `%LOCALAPPDATA%\FableModManager\game-folder.txt`. Remove that file to forget the choice. Missing, invalid or inaccessible settings do not prevent startup.
- **No new window** — Check for an existing manager window. For testing, `--allow-multiple-instances` opens a separate instance.
- **Missing build tools** — If resource compilation fails, set `RC` to the absolute path of the Windows SDK's x64 `rc.exe`.
- **A mod will not load** — Run the built-in doctor and review dependencies, game build support and any F10 exclusions before changing files.

## License

[MPL-2.0](LICENSE). Fable Mod Manager is an unofficial fan project.
