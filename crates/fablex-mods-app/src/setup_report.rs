//! **Check my setup** in plain words. The FableExt doctor writes for people at a command line: its
//! advice is to unpack zips by hand or to use another mod manager. Here every check becomes one
//! line that says what is right or wrong, with the button of this app that fixes it.

use fablex_cli::codes;
use fablex_cli::commands::doctor::{DoctorCheck, DoctorReport, ExeEvidence, Status};


use crate::app::{ActivePage, AttentionAction};
use crate::ui_panels::ToolsTab;
use crate::wording::{count, problem, ModNames};

/// The group a line is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SetupState {
    /// Something to do.
    Attention,
    /// Checked and fine.
    Good,
    /// Nothing to do, now or at all.
    Later,
}

/// One checked thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupLine {
    pub(crate) state: SetupState,
    pub(crate) title: String,
    /// What it means or what was found, one sentence each.
    pub(crate) details: Vec<String>,
    pub(crate) actions: Vec<(&'static str, AttentionAction)>,
}

/// What the app knows that the doctor does not.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SetupFacts<'a> {
    pub(crate) practice: bool,
    /// Why FableExt cannot load, when its files are missing or damaged.
    pub(crate) fableext_problem: Option<&'a str>,
    pub(crate) fableext_button: &'static str,
    /// Mods were turned off on purpose.
    pub(crate) mods_off: bool,
}

/// Details shown per line. The copied report has all of them.
const MOST_DETAILS: usize = 6;

fn line(state: SetupState, title: impl Into<String>) -> SetupLine {
    SetupLine { state, title: title.into(), details: Vec::new(), actions: Vec::new() }
}

impl SetupLine {
    fn say(mut self, text: impl Into<String>) -> Self {
        self.details.push(text.into());
        self
    }

    fn list(mut self, all: Vec<String>) -> Self {
        let more = all.len().saturating_sub(MOST_DETAILS);
        self.details.extend(all.into_iter().take(MOST_DETAILS));
        if more > 0 {
            self.details.push(format!("And {more} more."));
        }
        self
    }

    fn button(mut self, label: &'static str, action: AttentionAction) -> Self {
        self.actions.push((label, action));
        self
    }
}

/// The number a title starts with.
fn number(title: &str) -> usize {
    title.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(1)
}

/// `FX-E101 (x2) [mod_a, mod_b]: text` as `Mod A, Mod B: text`.
fn without_code(text: &str, mods: &ModNames) -> String {
    let Some((head, rest)) = text.split_once(": ").filter(|(head, _)| head.starts_with("FX-"))
    else {
        return text.to_owned();
    };
    let rest = rest.trim().trim_end_matches(". ");
    match head.split_once('[').and_then(|(_, about)| about.strip_suffix(']')) {
        Some(about) => {
            let who: Vec<&str> = about.split(", ").map(|id| mods.of(id)).collect();
            format!("{}: {rest}", who.join(", "))
        }
        None => rest.to_owned(),
    }
}

/// A line about a mod, `FX-E102 [mod_a]: title. what happened`, as the rest of the app says it.
/// `None` for a folder that is no mod: the line about misplaced mods has it.
fn mod_problem(text: &str, mods: &ModNames) -> Option<String> {
    let code = text.split([' ', ':']).next().unwrap_or_default();
    let what = codes::lookup(code)
        .and_then(|h| text.split_once(&format!(": {}. ", h.title)))
        .map_or(text, |(_, what)| what);
    let quoted = |i: usize| what.split('\'').nth(2 * i + 1);
    if code == "FX-E101" && what.contains("missing manifest") {
        return None;
    }
    let gone = quoted(1).is_some_and(|id| !mods.0.contains_key(id));
    let why = if gone { "is not installed" } else { "" };
    let said = problem(code, what, why, &|id| mods.of(id).to_owned());
    Some(format!("{} {}", said.text, said.fix).trim_end().to_owned())
}

/// `mod_a (…): text` or `mod_a …` with the name of the mod in front.
fn with_name(text: &str, mods: &ModNames) -> String {
    match text.split_once(' ') {
        Some((id, rest)) => format!("{} {rest}", mods.of(id)),
        None => mods.of(text).to_owned(),
    }
}

/// The report in the order of the page: what needs attention, what is fine, the rest.
pub(crate) fn lines(report: &DoctorReport, facts: SetupFacts<'_>, mods: &ModNames) -> Vec<SetupLine> {
    let mut out = Vec::new();
    let no_game = report.install.exe == ExeEvidence::Missing;
    let mut fableext_said = false;
    for check in &report.checks {
        let about_game = matches!(check.id.as_str(), "game_dir" | "store_build");
        let about_fableext = matches!(
            check.id.as_str(),
            "proxy" | "core_files" | "release_hashes" | "id_table" | "config" | "boot_status" | "logs"
        );
        if facts.practice && (about_game || about_fableext) {
            continue;
        }
        if about_fableext && (no_game || facts.fableext_problem.is_some() || facts.mods_off) {
            // One line for all of them: they have one cause.
            if !fableext_said {
                fableext_said = true;
                out.push(fableext_line(no_game, facts));
            }
            if no_game || facts.fableext_problem.is_some() || check.id == "proxy" {
                continue;
            }
        }
        out.extend(read(check, facts, mods));
    }
    if facts.practice {
        out.push(
            line(SetupState::Later, "The game and FableExt")
                .say("The practice library has no game, so there is nothing to check."),
        );
    }
    out.sort_by_key(|l| l.state);
    out
}

fn fableext_line(no_game: bool, facts: SetupFacts<'_>) -> SetupLine {
    if no_game {
        return line(SetupState::Later, "FableExt").say("It is checked once the game is found.");
    }
    match facts.fableext_problem {
        Some(problem) => line(SetupState::Attention, problem)
            .button(facts.fableext_button, AttentionAction::InstallFableExt),
        None => line(SetupState::Attention, "Your mods are turned off.")
            .say("The game starts without them until you turn them back on.")
            .button("Turn mods back on", AttentionAction::TurnModsOn),
    }
}

fn read(check: &DoctorCheck, facts: SetupFacts<'_>, mods: &ModNames) -> Option<SetupLine> {
    use SetupState::{Attention, Good, Later};
    let fine = check.status == Status::Ok;
    let bad = check.status >= Status::Warn;
    let title = check.title.as_str();
    let has = |text: &str| title.contains(text) || check.details.iter().any(|d| d.contains(text));
    let repair = |l: SetupLine| l.button(facts.fableext_button, AttentionAction::InstallFableExt);
    let named = || check.details.iter().map(|d| without_code(d, mods)).collect::<Vec<_>>();

    Some(match check.id.as_str() {
        "game_dir" if fine => line(Good, "Your game was found."),
        "game_dir" if title.contains("not a working") => {
            line(Attention, "The game's program file is empty or damaged.")
                .say("In Steam, right-click Fable, then choose Properties, Installed Files, Verify integrity of game files.")
                .button("Choose game folder…", AttentionAction::ChooseGameFolder)
        }
        "game_dir" if check.status == Status::Warn => {
            line(Attention, "It is not clear which program in this folder is the game.")
                .say("If this is not the folder with Fable.exe, choose the right one.")
                .button("Choose game folder…", AttentionAction::ChooseGameFolder)
        }
        "game_dir" if has("No FableExtMods folder") && !title.contains("game .exe") => repair(
            line(Attention, "The folder for mods is missing.")
                .say("Installing FableExt creates it."),
        ),
        "game_dir" => line(Attention, "The game is not in this folder.")
            .say("Choose the folder that contains Fable.exe.")
            .button("Choose game folder…", AttentionAction::ChooseGameFolder),

        "store_build" if fine => line(Good, "This is the Steam version of the game."),
        "store_build" if bad => {
            line(Attention, "This is the Microsoft Store or Game Pass version of the game.")
                .say("FableExt works with the Steam version only.")
        }
        "store_build" => line(Later, "Where the game came from")
            .say("This could not be found out. FableExt works with the Steam version. If yours is from Steam, there is nothing to do."),

        "proxy" if fine => line(Good, "FableExt starts with the game."),
        "proxy" if title.starts_with("Both") => line(Attention, "FableExt would start twice.")
            .say("Both version.dll and winhttp.dll in the game folder belong to it. Move winhttp.dll out of the game folder.")
            .button("Open game folder", AttentionAction::OpenGameFolder),
        "proxy" if check.status == Status::Warn => line(Good, "FableExt starts with the game.")
            .say("Another mod loads the same way. If the game crashes when it starts, try it without that mod."),
        "proxy" => repair(line(Attention, "FableExt does not start with the game.")),

        "core_files" if fine => line(Good, "FableExt's files are in place."),
        "core_files" if title.contains("crashwatch") => repair(
            line(Attention, "An optional FableExt file for crash reports is empty.")
                .say("Your antivirus may have emptied it. The game still makes simpler crash reports."),
        ),
        "core_files" => repair(
            line(Attention, "FableExt's main file is missing or empty.")
                .say("If it goes missing again, your antivirus removed it. Allow it there first."),
        ),

        "release_hashes" if fine => line(Good, "FableExt's files are unchanged."),
        "release_hashes" => repair(
            line(Attention, "Some FableExt files are not the ones that came with it.")
                .say("Files of two versions may be mixed, or an antivirus changed one. Installing FableExt again fixes both.")
                .list(check.details.iter().filter(|d| d.starts_with("Changed:")).cloned().collect()),
        ),

        "config" if !bad => line(Good, "FableExt's own settings are fine."),
        "config" => config(check),

        "id_table" if fine => line(Good, "FableExt supports your game version."),
        "id_table" if title.contains("does not know") || title.contains("newer") => {
            line(Attention, "FableExt does not know this version of the game yet.")
                .say("Most mods keep working. The ones that need code FableExt cannot find are switched off in the game.")
                .button("Get game support…", AttentionAction::GetGameSupport)
                .button("Look for a new FableExt", AttentionAction::InstallFableExt)
        }
        "id_table" if bad => repair(
            line(Attention, "FableExt's list of supported game versions is missing or damaged.")
                .say("Without it, mods that change game code are switched off. It comes with FableExt."),
        ),
        "id_table" => line(Later, "Game version")
            .say("It could not be compared with the versions FableExt supports."),

        "anti_cheat" => line(Later, "Anti-cheat")
            .say("The game has anti-cheat files. That is fine: if anti-cheat runs, FableExt switches itself off."),
        "other_wrappers" => line(Later, "Other add-ons in the game folder")
            .list(check.details.iter().filter_map(|d| d.strip_prefix("Found: ")).map(|d| format!("{d}.")).collect())
            .say("These usually work with FableExt. If the game crashes when it starts, try it without them."),

        "mod_layout" if fine => line(Good, format!("{} in the right place.", count(number(title), "mod is", "mods are"))),
        "mod_layout" if !bad => line(Later, "Your mods").say("There are none yet."),
        "mod_layout" => {
            let n = check.details.len();
            line(Attention, format!("{} in the wrong place, so the game does not load {}.",
                count(n, "mod is", "mods are"), if n == 1 { "it" } else { "them" }))
                .list(check.details.clone())
                .say("Add the mod again from its download, then delete the misplaced files.")
                .button("Open mods folder", AttentionAction::OpenModsFolder)
        }

        // This app is the mod manager. Only another one's leftovers matter.
        "mod_manager" if !bad => return None,
        "mod_manager" if title.contains("Vortex") => {
            line(Attention, format!("{} from Vortex missing.", count(number(title), "file is", "files are")))
                .list(check.details.iter().filter_map(|d| d.strip_prefix("Missing, for example: ")).map(|d| format!("For example: {d}.")).collect())
                .say("Open Vortex and choose Deploy Mods.")
        }
        "mod_manager" if title.contains("Mod Organizer") => {
            line(Attention, "Some mods are kept in Mod Organizer 2.")
                .say("They only load when you start the game from there.")
        }
        "mod_manager" => {
            let ids: Vec<&str> = check.details.iter()
                .filter_map(|d| d.strip_prefix("Missing: "))
                .flat_map(|d| d.split(", ")).map(|id| mods.of(id)).collect();
            let n = number(title);
            line(Later, "Mods that are gone")
                .say(format!("The load order still has {} that {} no longer installed: {}{}. This does no harm.",
                    count(n, "mod", "mods"), if n == 1 { "is" } else { "are" }, ids.join(", "),
                    if n > ids.len() { " and more" } else { "" }))
        }

        "mods" if fine => line(Good, "No mod misses anything it needs."),
        "mods" if title.starts_with("Could not") => line(Attention, "Your mods could not be checked.")
            .list(check.details.clone()),
        "mods" if !bad => return None,
        "mods" => {
            let all: Vec<String> = check.details.iter()
                .filter(|d| !d.starts_with("...")).filter_map(|d| mod_problem(d, mods)).collect();
            if all.is_empty() {
                return None;
            }
            let broken = check.status == Status::Fail;
            line(Attention, if broken { "Some mods will not work." } else { "Some mods may not work as they should." })
                .list(all)
                .button("Show my mods", AttentionAction::Open(ActivePage::Mods))
        }

        "native_mods" if fine => line(Good, "No mod contains program files."),
        "native_mods" => {
            let ids: Vec<String> = check.details.iter()
                .filter_map(|d| d.strip_prefix("native: ").or_else(|| d.strip_prefix("game memory access: ")))
                .filter_map(|d| d.split(' ').next()).map(|id| mods.of(id).to_owned()).collect();
            if ids.is_empty() {
                return None;
            }
            line(Later, "Mods with full access")
                .say(format!("{} can do more than other mods. Keep only the ones from people you trust.",
                    crate::wording::names(&ids)))
                .button("Open Mod safety", AttentionAction::OpenTool(ToolsTab::Security))
        }
        "native_dll_deps" => {
            let l = line(Attention, "A mod needs a Windows file that is not there.")
                .list(check.details.iter().map(|d| with_name(d, mods)).collect());
            if check.fix.iter().any(|f| f.contains("Visual C++")) {
                l.say("Install the Microsoft Visual C++ 2015-2022 Redistributable (x64) from Microsoft's website.")
            } else {
                l.say("Install the mod again. If that does not help, tell its author.")
            }
        }

        "cosave_sync" if fine => line(Good, "Mod data matches your saves."),
        "cosave_sync" => {
            line(Attention, format!("Mod data for {} is from an older point.", count(number(title), "save", "saves")))
                .say("This happens when a save comes from another PC, or was made while FableExt was off. Mods may have forgotten some things in it.")
                .button("Open Saves", AttentionAction::OpenTool(ToolsTab::SaveGuard))
        }

        "boot_status" if !bad && title.contains("safe mode") => {
            line(Attention, "The game last started without some mods, in safe mode.")
                .say("If you did not want that, remove the safe_mode line from FableExtMods\\_config\\fablex.toml.")
                .button("Open mods folder", AttentionAction::OpenModsFolder)
        }
        // The log line says when the game last started.
        "boot_status" if !bad => return None,
        "boot_status" if title.contains("without native") => {
            line(Attention, "FableExt left out mods with program files, because the game did not start several times.")
                .say("Find the mod that causes it, then start the game once to clear this.")
                .button("Find a crashing mod", AttentionAction::Open(ActivePage::Bisector))
        }
        "boot_status" if has("Windows error") || has("not found") => repair(
            line(Attention, "Windows could not load FableExt the last time the game started.")
                .say("Your antivirus may have blocked or removed one of its files. Allow it there, then install FableExt again."),
        ),
        "boot_status" => line(Attention, "The game closed before your mods were ready.")
            .say("If it is still starting, this is normal.")
            .button("Find a crashing mod", AttentionAction::Open(ActivePage::Bisector))
            .button("Open logs", AttentionAction::Open(ActivePage::Logs)),

        "logs" if fine => line(Good, "FableExt ran normally the last time you played."),
        "logs" if title.contains("not written") => line(Later, "Game log")
            .say("There is none yet. FableExt writes it when you play with mods. If you already did, FableExt did not load: check that your antivirus did not block version.dll."),
        "logs" => {
            let off = title.contains("stayed off");
            let all = named().into_iter()
                .filter(|d| !d.starts_with("Got as far") && !d.starts_with("Full log") && !d.starts_with("Read from"))
                .collect();
            line(Attention, if off { "FableExt switched itself off the last time you played." } else { "Something went wrong the last time you played." })
                .list(all)
                .button("Open logs", AttentionAction::Open(ActivePage::Logs))
        }
        // Load times has its own page.
        "startup_times" => return None,

        "crash_reports" if fine => line(Good, "There are no crash reports."),
        "crash_reports" => {
            let mut blamed: Vec<String> = check.details.iter()
                .filter_map(|d| d.rsplit_once('[')?.1.strip_suffix(']'))
                .filter(|id| *id != "no mod named").map(|id| mods.of(id).to_owned()).collect();
            blamed.sort();
            blamed.dedup();
            let recent = title.split(", ").nth(1).map_or(0, number);
            let l = if recent == 0 {
                line(Later, "Older crash reports")
                    .say(format!("There {}, none from the last 7 days.", count_be(number(title))))
            } else {
                line(Attention, format!("The game made {} in the last 7 days.", count(recent, "crash report", "crash reports")))
            };
            let l = if blamed.is_empty() { l } else {
                l.say(format!("The newest name {}.", crate::wording::names(&blamed)))
            };
            if recent == 0 { l } else {
                l.button("Find a crashing mod", AttentionAction::Open(ActivePage::Bisector))
                    .button("Create a report", AttentionAction::OpenTool(ToolsTab::SupportBundle))
            }
        }
        "asset_strikes" if !bad => return None,
        "asset_strikes" => line(Attention, format!("FableExt left out {} after repeated crashes.", count(number(title), "mod file", "mod files")))
            .list(check.details.clone())
            .say("Update or remove the mod. A changed file is tried again."),

        // A check this version of the app does not know.
        _ => line(match check.status { Status::Ok => Good, Status::Info => Later, _ => Attention }, title)
            .list(check.details.clone()),
    })
}

fn count_be(n: usize) -> String {
    format!("{} {}", if n == 1 { "is" } else { "are" }, count(n, "crash report", "crash reports"))
}

fn config(check: &DoctorCheck) -> SetupLine {
    let title = check.title.as_str();
    let file = "FableExtMods\\_config\\fablex.toml";
    let l = |t: &str| line(SetupState::Attention, t);
    let l = if title.contains("environment variable") {
        l("FableExt is switched off on this PC.")
            .say("The Windows environment variable FABLEX_DISABLE is set to 1. Remove it in Windows Settings.")
    } else if title.contains("kill switch") {
        l("FableExt is switched off by its emergency switch.").say(
            if check.fix.iter().any(|f| f.contains("DISABLE_FABLEX")) {
                "Delete the file DISABLE_FABLEX in FableExtMods\\_config to switch it on again.".to_owned()
            } else {
                format!("Change kill_switch to false in {file} to switch it on again.")
            },
        )
    } else if title.contains("allowed_exes") {
        l("FableExt's settings do not allow this game program.")
            .say(format!("Add it to allowed_exes in {file}, or delete that line."))
    } else if title.contains("typo") {
        l("FableExt's settings file has a mistake, so its settings are ignored.")
            .say(format!("Fix it, or delete {file} to go back to the standard settings."))
            .list(check.details.iter().filter(|d| !d.starts_with("Settings file")).cloned().collect())
    } else if check.details.iter().any(|d| d.contains("selftest")) {
        l("FableExt's test mode is on.")
            .say(format!("Turn it off for normal play: change enabled to false under [selftest] in {file}."))
    } else {
        l("FableExt's settings file has a value it cannot read.")
            .say(format!("kill_switch in {file} must be true or false, without quotes."))
    };
    l.button("Open mods folder", AttentionAction::OpenModsFolder)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use fablex_cli::commands::doctor::{inspect_install, DoctorOptions};
    use tempfile::TempDir;

    use super::*;

    const WORKING: SetupFacts<'static> = SetupFacts {
        practice: false,
        fableext_problem: None,
        fableext_button: "Update FableExt…",
        mods_off: false,
    };

    fn names() -> ModNames {
        ModNames(
            [("mod_a", "Better Swords"), ("mod_b", "Old Albion")]
                .map(|(id, name)| (id.to_owned(), name.to_owned()))
                .into(),
        )
    }

    fn check(game: &Path, facts: SetupFacts<'_>) -> Vec<SetupLine> {
        let report = inspect_install(&DoctorOptions {
            game_dir: Some(game.to_path_buf()),
            ..DoctorOptions::default()
        });
        lines(&report, facts, &names())
    }

    fn one(id: &str, status: Status, title: &str, details: &[&str], fix: &[&str]) -> Option<SetupLine> {
        let check = DoctorCheck {
            id: id.to_owned(),
            status,
            title: title.to_owned(),
            details: details.iter().map(|d| (*d).to_owned()).collect(),
            fix: fix.iter().map(|d| (*d).to_owned()).collect(),
            codes: Vec::new(),
        };
        read(&check, WORKING, &names())
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn mod_in(mods: &Path, id: &str, needs: &str) {
        write(
            &mods.join(id).join("manifest.json"),
            &format!(r#"{{"schema_version":1,"mod_id":"{id}","name":"{id}","version":"1.0.0","dependencies":{{{needs}}}}}"#),
        );
    }

    /// The least that counts as a Windows program.
    fn program() -> String {
        format!("MZ{}\u{40}\0\0\0PE\0\0", "\0".repeat(58))
    }

    /// Game folders in every state the doctor tells apart without the game itself.
    fn folders(base: &Path) -> Vec<std::path::PathBuf> {
        let game = |name: &str| base.join(name);
        fs::create_dir_all(game("empty")).unwrap();
        write(&game("bare/Fable.exe"), &program());
        for name in ["ready", "broken_mods", "misplaced", "off", "typo", "crashed", "logged"] {
            write(&game(name).join("Fable.exe"), &program());
            write(&game(name).join("version.dll"), "MZ FABLEX_PROXY_BOOT");
            write(&game(name).join("FableExtMods/_bin/fablex_core.dll"), "MZ core");
        }
        mod_in(&game("ready/FableExtMods"), "mod_a", "");
        mod_in(&game("broken_mods/FableExtMods"), "mod_a", r#""not_there": "*""#);
        mod_in(&game("misplaced/FableExtMods/download"), "mod_a", "");
        mod_in(&game("misplaced"), "mod_b", "");
        write(&game("off/FableExtMods/_config/DISABLE_FABLEX"), "");
        write(&game("typo/FableExtMods/_config/fablex.toml"), "[boot\nx = ");
        write(&game("crashed/FableExtMods/_runtime/crash_reports/crash_report_1.zip"), "x");
        write(
            &game("logged/FableExtMods/_runtime/logs/fablex.jsonl"),
            concat!(
                r#"{"level":"info","code":"FX-I001","message":"start"}"#, "\n",
                r#"{"level":"error","code":"FX-E401","message":"stopped","mods":["mod_a"]}"#, "\n",
            ),
        );
        ["empty", "bare", "ready", "broken_mods", "misplaced", "off", "typo", "crashed", "logged"]
            .map(game)
            .to_vec()
    }

    #[test]
    fn no_line_sends_the_player_to_a_command_line_or_another_tool() {
        let tmp = TempDir::new().unwrap();
        for game in folders(tmp.path()) {
            for l in check(&game, WORKING) {
                let text = format!("{}\n{}", l.title, l.details.join("\n"));
                for bad in ["fablex ", "MO2", "Extract", "runtime zip", "(s)", "FX-", "proxy", "Stage", "--"] {
                    assert!(!text.contains(bad), "{}: '{bad}' in {text}", game.display());
                }
                assert!(!l.title.is_empty());
            }
        }
    }

    #[test]
    fn the_cause_is_named_once_and_comes_first() {
        let tmp = TempDir::new().unwrap();
        folders(tmp.path());

        let empty = check(&tmp.path().join("empty"), WORKING);
        assert_eq!(empty[0].title, "The game is not in this folder.");
        assert_eq!(empty[0].actions[0].1, AttentionAction::ChooseGameFolder);
        assert_eq!(empty.iter().filter(|l| l.state == SetupState::Attention).count(), 1, "{empty:#?}");

        let facts = SetupFacts {
            fableext_problem: Some("FableExt isn't installed, so mods will not load."),
            fableext_button: "Install FableExt…",
            ..WORKING
        };
        let bare = check(&tmp.path().join("bare"), facts);
        let about: Vec<_> = bare
            .iter()
            .filter(|l| l.actions.iter().any(|a| a.1 == AttentionAction::InstallFableExt))
            .collect();
        assert!(about.iter().any(|l| l.title.starts_with("FableExt isn't installed")));

        let practice = check(&tmp.path().join("empty"), SetupFacts { practice: true, ..WORKING });
        assert!(practice.iter().all(|l| l.state != SetupState::Attention), "{practice:#?}");

        let off = check(&tmp.path().join("ready"), SetupFacts { mods_off: true, ..WORKING });
        let turned = off.iter().find(|l| l.title == "Your mods are turned off.").unwrap();
        assert_eq!(turned.actions[0].1, AttentionAction::TurnModsOn);
    }

    #[test]
    fn mods_are_named_and_every_problem_folder_shows_its_problem() {
        let tmp = TempDir::new().unwrap();
        folders(tmp.path());
        let attention = |name: &str| -> String {
            check(&tmp.path().join(name), WORKING)
                .into_iter()
                .filter(|l| l.state == SetupState::Attention)
                .map(|l| format!("{} {}\n", l.title, l.details.join(" ")))
                .collect()
        };
        assert!(attention("broken_mods").contains("Better Swords needs not_there, which is not installed."), "{}", attention("broken_mods"));
        assert!(attention("misplaced").contains("2 mods are in the wrong place"));
        assert!(attention("off").contains("Delete the file DISABLE_FABLEX"));
        assert!(attention("typo").contains("settings file has a mistake"));
        assert!(attention("crashed").contains("The game made 1 crash report in the last 7 days."));
        assert!(attention("logged").contains("Better Swords: "), "{}", attention("logged"));
    }

    #[test]
    fn rarer_checks_read_well() {
        let gone = one("mod_manager", Status::Warn, "3 enabled mods in the load order are not installed", &["Missing: mod_a, gone"], &[]).unwrap();
        assert_eq!(gone.state, SetupState::Later);
        assert_eq!(gone.details[0], "The load order still has 3 mods that are no longer installed: Better Swords, gone and more. This does no harm.");
        let dll = one("native_dll_deps", Status::Fail, "1 missing DLL dependency(ies)", &["mod_b (plugins/x.dll): missing VCRUNTIME140.dll"], &["Install the Microsoft Visual C++ 2015-2022 Redistributable"]).unwrap();
        assert_eq!(dll.details[0], "Old Albion (plugins/x.dll): missing VCRUNTIME140.dll");
        assert!(dll.details[1].contains("Visual C++"));
        let crash = one("crash_reports", Status::Warn, "4 crash reports, 2 from the last 7 days", &["a.zip (today): FX-E401 [mod_b]", "b.zip (today): crash [no mod named]"], &[]).unwrap();
        assert_eq!(crash.title, "The game made 2 crash reports in the last 7 days.");
        assert_eq!(crash.details, ["The newest name Old Albion."]);
        let new = one("something_new", Status::Warn, "A later check", &["what it found"], &["fablex do-something"]).unwrap();
        assert_eq!((new.state, new.details.len()), (SetupState::Attention, 1));
        assert!(one("startup_times", Status::Info, "x", &[], &[]).is_none());
    }
}
