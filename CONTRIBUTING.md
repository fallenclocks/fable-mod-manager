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
- Text for players is short and plain. Say what happened and what they can do.
- Unsafe code is denied. The few Windows calls that need it say why next to the call.
- Tests use temporary folders. They never touch a real game, the `nxm` links or the saved sign-in of the PC they run on, and never contact a site. `online/mock.rs` stands in for Nexus Mods and GitHub.
- Never put keys, tokens, email addresses or paths of a real PC into code, tests, pictures or commits.

## Before you send a change

```powershell
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets --features preview
```

Make one commit for each change, with its tests. For changes to the window, look at the pictures described in the README too. If players will notice the change, add it to `crates/fablex-mods-app/src/whats_new.rs`.

The format of share codes is in [docs/LOADOUT_SHARE_FORMAT.md](docs/LOADOUT_SHARE_FORMAT.md).
