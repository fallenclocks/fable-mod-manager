# Contributing

[README.md](README.md) covers building, testing and packaging. This page is what else you need to know before you change the code.

## Where things are

| Path | What it holds |
| --- | --- |
| `src/` | The desktop program: start-up, saved preferences, and everything that contacts the internet, through the `curl.exe` of Windows |
| `crates/fablex-mods-app/` | The window and what is behind it. It has no HTTP or TLS crates, and a test keeps it so |
| `crates/fablex-install/` | Reading archives, installing, removing, loadouts and share codes |
| `../fable-ext/` | The framework, a repository of its own. This one only reads it, at the commit in `fable-ext.rev` |

## Rules the code keeps

- Nothing is installed, downloaded or looked up without the player asking for it.
- Work that can take time runs on another thread. The window never waits for a drive or a server.
- Messages go in the bar along the bottom. Nothing on a page may move when one comes or goes. `app/notice_tests.rs` checks this, so add new messages to its list.
- Everything fits in a 640x400 window with text at 150%, and works with the keyboard and a screen reader.
- Pages are put together from the pieces in `parts.rs` and the icons in `icons.rs` (both in `crates/fablex-mods-app/src`). Stress text with `.semibold()`, because `.strong()` does nothing here.
- Text for players is short and plain. Say what happened and what they can do.
- Unsafe code is denied. The few Windows calls that need it say why next to the call.
- Tests use temporary folders. They never touch a real game, the `nxm` links or the saved sign-in of the PC they run on, and never contact a site. `online/mock.rs` stands in for Nexus Mods and GitHub.
- Never put keys, tokens, email addresses or paths of a real PC into code, tests, pictures or commits.

## The logo

`docs/assets/logo.svg` is the logo. The app uses `crates/fablex-mods-app/src/assets/logo_256.rgba`, which is the same picture at 256x256 as plain RGBA bytes, and makes every smaller size from it. After changing the SVG, draw that file again. In the app, gold marks warnings and things to do next, so do not use it as decoration.

## Before you send a change

```powershell
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets --features preview
```

Make one commit for each change, with its tests. For changes to the window, look at the pictures described in the README too. If players will notice the change, add it to `crates/fablex-mods-app/src/whats_new.rs` and `CHANGELOG.md`.

## Make a release

A release is built on GitHub and stays a draft until somebody publishes it. Pushing a tag does nothing.

Versions are `0.2.0` for everybody, or `0.2.0-alpha.1`, `0.2.0-beta.1` and `0.2.0-rc.1` for testers. The app offers test builds only to people who already use one. The part after the `-` sorts by number, so write `alpha.10`, not `alpha10`.

`release-stage.txt` holds the word shown after the number of a test build, in the app and in the title of the release. It is `pre-alpha` now. A finished version shows no word. When the stage changes, also change the word in `README.md` and in the test in `updater.rs`.

1. Set `version` under `[workspace.package]` in `Cargo.toml`, and run `cargo check --offline` so that `Cargo.lock` follows.
2. Write what changed under `## <version>` in `CHANGELOG.md`. It becomes the text of the release. Say in a test build that it is one, what was not tested, and that Windows may warn because the app is not signed.
3. Run the tests, `cargo clippy` and `.\scripts\package.ps1`. Unzip the package into a new folder, start it, and look at the version in **Settings**.
4. Get the commit onto `main`.
5. On GitHub, open **Actions > Build a release > Run workflow**, tick the draft box and run it on `main`. Without the tick it only builds, and the program is kept with the run, to download without a zip.
6. Open the draft under **Releases**. Download the program and the zip from there, start both and try what changed.
7. Read the text once more and choose **Publish release**. This makes the tag and shows the release to everybody. **Set as a pre-release** must be ticked for a test build and only for a test build. Then update from the version before in **Settings > Updates**.

Running the workflow again for the same version replaces the files of the draft and keeps its text. To get the text from `CHANGELOG.md` again, delete the draft first. A version that is out is never replaced. Fix it with the next version.

The format of share codes is in [docs/LOADOUT_SHARE_FORMAT.md](docs/LOADOUT_SHARE_FORMAT.md).
