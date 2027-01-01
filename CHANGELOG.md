# Changelog

The newest version is first. The text under a version becomes the notes of its release on GitHub.

## 0.1.0-alpha.2

**This is a pre-alpha test build, the second one. Expect problems.**

- Fable is not out yet, so the app has never run with the real game, only with stand-in files.
- The app is not signed, so Windows may warn you when you start it.
- Back up anything you care about first, such as your saves and your mods.
- Report problems at https://github.com/fallenclocks/fable-mod-manager/issues. The support report under **Fix a problem** helps. Read it before you post it.

To update from 0.1.0-alpha.1, open **Settings > Updates**.

What is new:

- Made for FableExt 0.1.0-rc.2. If you have an older one, update it in the app with **Update FableExt…**.
- After a Fable update, **Get game support…** looks on GitHub for support for the new game version, checks it and installs it after you confirm. The notice about the update goes away by itself once your version is supported.
- **Check mods after a game update**, under **Fix a problem**, lists the mods with changes that no longer fit the game's files.
- See what happened the last time you played. A mod that FableExt kept off says so in the list, and its details say why. **Fix a problem > Last time you played** shows all mods at once.
- The whole window looks calmer and clearer: real bold titles, one set of icons, settings that line up, and room for more mods at once.
- A new logo that belongs with FableExt's, and stays sharp in the title bar and on the taskbar. The app's green is a little closer to the logo's teal.
- Mods are numbered in the order FableExt loads them, also when you never changed it. A mod is marked "Wrong order" only when it really loads before a mod it needs.
- When two mods can't be used together, only the one that loads later is shown as not loaded, as in the game. Before, both were shown as on.
- **File conflicts** and the details of a mod also show mods that set the same value or use the same key.
- Two mods that each have a patch or settings file with the same name are no longer shown as a file conflict. FableExt uses both files.
- Mods that let you pick options during the install work now. The app shows the author's options with their pictures, fills in the suggested ones, and remembers your choices for the next update.
- **Settings > In-game menu** changes FableExt's menu, console and object explorer keys, the controller buttons that open the menu, and its text and menu size. The rest of `fablex.toml` stays as it is. It also shows which controller is connected and lights up the buttons you press. It tells you when another app, such as HidHide, keeps the controller hidden.
- When FableExt leaves a mod out because it crashed the game, the app says so. Switch the mod off and on to try it again.
- The program can be downloaded on its own, without a zip. When it updates itself, it leaves the other files in its folder alone.

Downloads from Nexus Mods are still switched off in this version.

## 0.1.0-alpha.1

**This is a pre-alpha test build, the first one. Expect problems.**

- Fable is not out yet, so the app has never run with the real game, only with stand-in files.
- The app is not signed, so Windows may warn you when you start it.
- Back up anything you care about first, such as your saves and your mods.
- Report problems at https://github.com/fallenclocks/fable-mod-manager/issues. The support report under **Fix a problem** helps. Read it before you post it.

What it can do:

- Install, update and remove mods from zip, 7z and rar files. You see what will change before anything is written.
- Switch mods on and off, change their order, and save sets of them as loadouts. A loadout always keeps the load order, also when you never changed it.
- Download mods from a GitHub release link, and look for newer versions when you ask.
- Install FableExt, update it, or go back to the version before.
- Find the mod that crashes the game, check your setup, and make a support report.
- Back up your saves and your whole setup.

Downloads from Nexus Mods are switched off in this version.

If you use a test build, the app offers you newer test builds as well as finished versions. Finished versions never offer test builds.
