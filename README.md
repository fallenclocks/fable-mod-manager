<p align="center">
  <img src="docs/assets/banner.svg" alt="Fable Mod Manager. Install, switch and order your mods for Fable (2027) on PC. Powered by FableExt." width="100%">
</p>

<p align="center">
  <a href="https://github.com/fallenclocks/fable-mod-manager/releases"><img src="https://img.shields.io/github/v/release/fallenclocks/fable-mod-manager?include_prereleases&label=download&color=1f8f83" alt="Newest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MPL--2.0-b07d2b" alt="License: MPL-2.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x64-24405c" alt="Platform: Windows x64">
</p>

<p align="center">
  <a href="https://github.com/fallenclocks/fable-mod-manager/releases">Download</a> ·
  <a href="https://fablex.dev/mod-manager/">Guide</a> ·
  <a href="CHANGELOG.md">What changed</a> ·
  <a href="https://github.com/fallenclocks/fable-mod-manager/issues/new/choose">Report a problem</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

# Fable Mod Manager

Fable Mod Manager is a Windows app for modding *Fable* (2027) in single player. It installs [FableExt](https://github.com/fallenclocks/fable-ext), the framework that Fable mods run on, then adds your mods and lets you switch them on and off. If something breaks, it helps you find the mod that did it.

> [!WARNING]
> **This is a pre-alpha.** Fable is not out yet, so the app has never run with the real game. Back up anything you care about, and [report problems here](https://github.com/fallenclocks/fable-mod-manager/issues/new/choose).

<p align="center">
  <img src="docs/assets/mods-page.png" alt="The Mods page with four mods switched on, and the settings of the selected mod beside them" width="760">
</p>

## What it does

| Page | What you can do there |
| :--- | :--- |
| **Home** | Follow the setup checklist and see your mods. |
| **Mods** | Switch mods on and off, search, and change the load order. The **…** button on each row has more actions. |
| **Loadouts** | Save and share sets of mods. |
| **Fix a problem** | Check your setup, see which mods loaded last time, find the mod that crashes the game, read game logs, see file conflicts, check mods after a game update, look after saves, and make a support report. |
| **Settings** | Change the theme, text size, game folder and launch options, change the keys, controller buttons and size of FableExt's in-game menu, get updates, and make a private backup of your whole setup. |

**Ctrl+K** searches all of it. The bar along the bottom says what the app is doing and what needs your attention.

## Install the app

1. Download **fable-mod-manager.exe** from [Releases](https://github.com/fallenclocks/fable-mod-manager/releases) and move it to a folder of your choice. It needs no other files. The zip there holds the same program with its licenses, and is what the app updates itself from. If the newest release has only the zip, download that and extract it first.
2. Open the program. The app isn't signed, so Windows may warn you the first time.

## Try it without the game

Choose **Open practice library** on the welcome screen. The first click creates it in `%LOCALAPPDATA%\FableModManager\Samples` with four MIT-licensed Lua examples from FableExt. Switch a mod off, save a loadout, and preview restoring it. You can also install local mods here. The manager does not launch the game or run the scripts.

Reopening the practice library keeps your edits, installed mods and switches. It never replaces your remembered game folder. If its folder is damaged or unrecognized, close the manager and move that folder aside before trying again.

## Set up your game

Close the game and open **fable-mod-manager.exe**. A checklist on **Home** shows what is done and what comes next. It disappears when setup is complete.

1. **Find your game.** Pick a copy the app found, or choose the folder containing **Fable.exe**.
2. **Install FableExt.** See below.
3. **Add a mod.** Use **Add mod**, or drop a `.zip`, `.7z` or `.rar` file or a folder into the window. A file with a password, one split into parts, or an old solid `.rar` has to be unpacked first; the app says so. If the mod offers options, pick them first; the app remembers them for the next update. Review the preview before you press **Install**. The preview names every `.dll`, `.exe` and `.asi` in the mod and says whether FableExt loads it. Mods with DLLs can run code on your PC. Only install them from sources you trust.
4. **Play.** Use **Play with mods**. **Play without mods** starts the original game.

Switches, load order and loadouts apply the next time you start the game. If MO2 or Vortex manages your installation, keep managing its files there.

To open a specific installation and preview an archive from PowerShell, run

```powershell
.\fable-mod-manager.exe --game-dir "D:\Games\Fable" "D:\Downloads\My Mod.zip"
```

## Install or update FableExt

**Install FableExt…** is offered while setup is incomplete. Later, use the button under **Settings > Updates** or search with **Ctrl+K**. The window can

- look for a release on GitHub, download it and check it against the checksum published there. A release without a checksum is not installed. GitHub is only contacted when you click a button that says so.
- install a runtime zip you already have. The app says plainly when that zip was not compared with GitHub.
- go back to the previous FableExt version.

You see the version, source, size, destination and the files to be replaced before anything is written to the game folder. Mods, settings, saves and loadouts are not replaced. If a step fails, the previous files are put back. If the PC loses power in the middle, open the window again and choose **Put the previous files back**. The rollback copy is in `FableExtMods\_fableext`.

If `version.dll` belongs to another mod, the app asks what to do and keeps a copy. FableExt's fallback `winhttp.dll` is never placed automatically, and a folder that already uses it is not changed.

Close the game first. The app recognises a running game by files Windows has locked (`fablex_core.dll`, `version.dll`, `Fable.exe`). A game started without FableExt can be missed if its program has another name or the folder is write-protected. Files that are in use then make the install fail and roll back.

This has been tested with stand-in files only, not with the real game.

## After a Fable update

A game update can move things that mods need. FableExt publishes a small file with support for the new version, often before its next full release. When the app says that the game was updated, choose **Get game support…** and then **Look on GitHub**. If there is a newer file, the app downloads it, checks it against the published checksum and says whether it supports your version of the game. It is installed when you confirm. The same window is under **Settings > Updates** and in **Ctrl+K**, and it also takes a file you already have.

Mods can also change something that an update renamed or removed. FableExt skips such a change. **Fix a problem > Check mods after a game update** lists the mods it concerns, without starting the game. It compares changes to the game's data files. It can't check scripts, DLLs or changes to `.slt` databases.

## Download mods from a link

**Add mod > Downloads** takes the link of a GitHub release and downloads the mod. No account is needed. The app checks the size of the file, and its fingerprint when GitHub has one. A finished download is only announced. It is installed after the same preview and question as any other file. The app remembers the release, and **Settings > Updates** can look for a newer one when you click **Check mods for updates**.

Downloads go over https and only to GitHub's own servers. Nothing is downloaded or looked up unless you ask for it.

### Nexus Mods

The code for Nexus Mods is there, but switched off in released builds. The app first has to be registered with Nexus Mods, and Fable's address there has to be known. Both are set in one place, `crates/fablex-mods-app/src/online/mod.rs`. Nexus Mods allows personal API keys for testing only, so a test build has to be made on purpose:

```powershell
$env:FMM_NEXUS_GAME = "the game's name in nexusmods.com addresses"
cargo run --locked --features nexus-testing
```

The key or sign-in is kept in Windows Credential Manager and nowhere else. **Sign out** removes it. **Open Mod Manager Download links here** is off until you turn it on. The app names the program that opens these links now, passes on links for other games, and gives all of them back when you turn it off.

## Updates and troubleshooting

- **Updating the app.** On the first start the app asks whether it may look for app updates. It does not contact GitHub until you say yes, and you can change the answer in **Settings**. **Settings > Updates** installs a new version. Test builds say so in **Settings**, for example `0.1.0-alpha.1 (pre-alpha)`. Only people who use a test build are offered newer ones. To check a file you downloaded yourself against its checksum, open **Advanced** there. Updating the game runtime and address library is separate. For source builds, update both checkouts and rebuild. Cargo reads the adjacent framework source directly. If its dependencies change, review any resulting changes to this repository's lockfile.
- **Wrong installation.** The app opens the first of these it finds: the folder given with `--game-dir`, the game folder the app itself is in, the last folder you picked, and only then a copy found by searching your game stores and drives. The app stores the folder you picked in `%LOCALAPPDATA%\FableModManager\game-folder.txt`. Remove that file to forget the choice. Missing, invalid or inaccessible settings do not prevent startup.
- **No new window.** Check for an existing manager window. For testing, `--allow-multiple-instances` opens a separate instance.
- **Missing build tools.** If resource compilation fails, set `RC` to the absolute path of the Windows SDK's x64 `rc.exe`.
- **A mod will not load.** Open **Fix a problem** and choose **Check my setup**. Review needed mods, game version support and any mods switched off in the in-game menu (F10) before changing files.

## Build

Use a current stable Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Keep both source repositories side by side.

```text
parent/
  fable-ext/           the framework
  fable-mod-manager/   this repository
```

### The fable-ext version

`fable-ext.rev` holds the fable-ext commit this version is built and tested with. The release workflow checks out that commit, and `scripts\package.ps1` stops when `..\fable-ext` is at another one. To get it, run

```powershell
git -C ..\fable-ext fetch origin
git -C ..\fable-ext switch --detach (Get-Content fable-ext.rev)
```

To move to a newer fable-ext, check out the new commit there, run `cargo fetch` here to update `Cargo.lock`, and run the tests below with `--workspace`. Then put the new commit in `fable-ext.rev` and commit both files together.

After every FableExt release, check that the app can still install the published download into a temporary folder. This contacts GitHub.

```powershell
cargo test --locked installs_the_published_release -- --ignored
```

### Commands

From this checkout, run

```powershell
cargo test --locked --workspace
cargo run --locked
cargo build --release --locked
```

The tests use temporary folders to check the practice library, edits, damaged libraries and preference isolation. The standalone executable is `target\release\fable-mod-manager.exe`. The build creates the Explorer icon and version details from source. The GUI uses DirectX 12.

The Windows tests drive the practice library through the real UI without opening a window. To render every page as a developer preview, in four window sizes, both themes and two text sizes, run the following with a graphics adapter available. The PNGs go to `target/preview/`. Add a size to the filter, such as `normal::capture`, to render one set. Debug builds never put anything from the temporary folder into the Recycle Bin, so the tests leave yours alone.

```powershell
cargo test --locked --features preview capture_ -- --ignored
```

## Package a portable build

Install Python 3 and `cargo-about` (`cargo install cargo-about --locked --features cli`) and make them available on `PATH`. With the Cargo dependencies already cached, run this offline packaging command from the manager checkout.

```powershell
.\scripts\package.ps1
```

The script builds the release executable, verifies x64, static Visual C++ runtime linkage and matching debug symbols, then generates license notices. It writes `target\dist\fable-mod-manager-v<version>-win64.zip` and the same program on its own as `target\dist\fable-mod-manager.exe`, each with a matching `.sha256` file, and `THIRD-PARTY-NOTICES.html`. It builds in `target\package`, with the folder names of your PC replaced, and stops if one is left in a file of the package. An ordinary build contains them, and with them your Windows user name, so only share the files in `target\dist`. Use `-SkipBuild` to package the last build of this script again. Keep the matching `target\package\release\fable_mod_manager.pdb` for debugging.

How a release is made is in [CONTRIBUTING.md](CONTRIBUTING.md#make-a-release), and what changed in each version is in [CHANGELOG.md](CHANGELOG.md).

## License

[MPL-2.0](LICENSE).

## Unofficial project

Fable Mod Manager is a fan-made project. It is not affiliated with, endorsed by or sponsored by Microsoft, Xbox Game Studios or Playground Games. *Fable* is a trademark of the Microsoft group of companies.
