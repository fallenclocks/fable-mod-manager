//! What needs the player's attention: one line in the status bar, listed in full under
//! **Fix a problem**.

use super::*;
use crate::wording::count;
use crate::mod_insights::ReadinessCheck;

/// What a button next to a problem does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttentionAction {
    Open(ActivePage),
    TurnModsOn,
    InstallFableExt,
    CreateFolders,
    ChooseGameFolder,
    SwitchOnNeededMods,
    FixLoadOrder,
    AddSupportFile,
    GetGameSupport,
    CheckModsFit,
    PlayWithoutMods,
    AcceptGameUpdate,
    ShowUnsavedSettings,
    ReviewOldCopies,
    ShowKeptCopies,
    ShowLastSession,
    OpenModsFolder,
    OpenGameFolder,
    OpenTool(ToolsTab),
}

/// One problem or temporary state, in plain words, with what can be done about it.
#[derive(Debug, Clone)]
pub(crate) struct AttentionItem {
    pub(crate) text: String,
    pub(crate) actions: Vec<(&'static str, AttentionAction)>,
    /// Covered by the setup checklist, so Home does not repeat it.
    pub(crate) setup: bool,
    /// The most important part, for a window with no room for the whole text.
    pub(crate) short: Option<String>,
}

impl AttentionItem {
    /// Whether this is about the crash finder, which has switched mods off for a while.
    pub(super) fn is_crash_finder(&self) -> bool {
        matches!(self.actions.as_slice(), [(_, AttentionAction::Open(ActivePage::Bisector))])
    }
}

/// How serious an item is. The status bar shows the first one only.
mod rank {
    /// The crash finder has switched mods off and waits for an answer.
    pub(super) const CRASH_FINDER: u8 = 0;
    /// Mods can't work like this, or parts of the app are paused.
    pub(super) const BROKEN: u8 = 1;
    /// Explains why some or all mods do nothing right now.
    pub(super) const MODS_OFF: u8 = 2;
    /// A mod did something wrong, or could.
    pub(super) const MOD_PROBLEM: u8 = 3;
    /// Nothing is wrong in the game.
    pub(super) const TIDY: u8 = 4;
    pub(super) const OLD_COPIES: u8 = 5;
}

/// What the crash finder waits for, and what it has done to the switches.
fn crash_finder_text(session: &fablex_scene::BisectSessionState, game_running: bool) -> String {
    if !matches!(session.outcome(), fablex_scene::BisectOutcome::InProgress { .. }) {
        return "The crash finder is done. Open it to get your mods back.".to_owned();
    }
    let waits = if game_running {
        "The crash finder is testing this game."
    } else {
        "The crash finder is waiting for your answer."
    };
    match session.disabled_mods_for_current_step().len() {
        0 => format!("{waits} All your mods are on for now."),
        n => format!("{waits} {} off for now.", count(n, "mod is", "mods are")),
    }
}

/// The same for a narrow window.
fn crash_finder_short(session: &fablex_scene::BisectSessionState) -> String {
    if !matches!(session.outcome(), fablex_scene::BisectOutcome::InProgress { .. }) {
        return "Get your mods back".to_owned();
    }
    match session.disabled_mods_for_current_step().len() {
        0 => "Crash test running".to_owned(),
        n => format!("Crash test: {n} off"),
    }
}

impl ModsApp {
    /// Lists everything that needs attention, most important first.
    pub(super) fn attention_items(
        &self,
        game_running: bool,
        checks: &[ReadinessCheck],
    ) -> Vec<AttentionItem> {
        let mut items: Vec<(u8, AttentionItem)> = Vec::new();
        let mut push = |rank: u8, text: String, setup: bool, actions: Vec<(&'static str, AttentionAction)>| {
            items.push((rank, AttentionItem { text, actions, setup, short: None }));
        };

        if let Some(release) = &self.updater.available_release {
            if self.active_page != ActivePage::Updates {
                push(
                    rank::TIDY,
                    format!("Version {} of this app is ready to install.", release.version),
                    false,
                    vec![("See the update", AttentionAction::Open(ActivePage::Updates))],
                );
            }
        }
        let mod_updates = self.known_mod_updates();
        if mod_updates > 0 && self.active_page != ActivePage::Updates {
            push(
                rank::TIDY,
                format!("{} a newer version.", count(mod_updates, "mod has", "mods have")),
                false,
                vec![("See updates", AttentionAction::Open(ActivePage::Updates))],
            );
        }
        // Nothing else can be said before there is a game.
        let checks = if self.game_dir.is_some() { checks } else { &[] };
        if game_running {
            push(
                rank::BROKEN,
                "The game is running. Switches apply next time you start it. Adding and removing mods is paused."
                    .to_owned(),
                false,
                Vec::new(),
            );
        }
        if let Some(session) = &self.bisect_session {
            // Its own page says all this.
            if self.active_page != ActivePage::Bisector {
                push(
                    rank::CRASH_FINDER,
                    crash_finder_text(session, game_running),
                    false,
                    vec![("Open crash finder", AttentionAction::Open(ActivePage::Bisector))],
                );
            }
        }
        if let Some(warning) = self.report.as_ref().and_then(|r| r.state_warning.as_ref()) {
            push(
                rank::BROKEN,
                format!("Your mod switches could not be read fully: {warning}"),
                false,
                vec![("Check my setup", AttentionAction::Open(ActivePage::Doctor))],
            );
        }
        if let Some(text) = self.kept_copies_summary() {
            push(
                rank::MOD_PROBLEM,
                text,
                false,
                vec![("Get it back…", AttentionAction::ShowKeptCopies)],
            );
        }
        if let Some(text) = self.last_session_summary() {
            push(
                rank::MOD_PROBLEM,
                text,
                false,
                vec![("See why", AttentionAction::ShowLastSession)],
            );
        }
        match self.unsaved_from_last_time().as_slice() {
            [] => {}
            [first, rest @ ..] => {
                let more = match rest.len() {
                    0 => String::new(),
                    1 => " and 1 other mod".to_owned(),
                    n => format!(" and {n} other mods"),
                };
                push(
                    rank::TIDY,
                    format!("Last time you changed settings for {first}{more} without saving them. They are not used until you save."),
                    false,
                    vec![("Show them", AttentionAction::ShowUnsavedSettings)],
                );
            }
        }
        for check in checks {
            if check.state == CheckState::Pass || check.id == "conflicts" {
                continue;
            }
            let modded = self.has_ready_mods_dir();
            let actions = match check.id {
                "exe" if modded => vec![("Launch options", AttentionAction::Open(ActivePage::Preferences))],
                "exe" => vec![("Choose game folder…", AttentionAction::ChooseGameFolder)],
                "proxy" if check.state == CheckState::Warn => {
                    vec![("Turn mods back on", AttentionAction::TurnModsOn)]
                }
                "folders" => vec![("Create them", AttentionAction::CreateFolders)],
                "proxy" => vec![(self.fableext_button_label(), AttentionAction::InstallFableExt)],
                "id_table" if check.state == CheckState::Warn => vec![
                    ("Get game support…", AttentionAction::GetGameSupport),
                    ("Check my mods", AttentionAction::CheckModsFit),
                    ("Launch without mods", AttentionAction::PlayWithoutMods),
                    ("Hide this until the next update", AttentionAction::AcceptGameUpdate),
                ],
                "id_table" => vec![
                    ("Get game support…", AttentionAction::GetGameSupport),
                    ("Check my setup", AttentionAction::Open(ActivePage::Doctor)),
                ],
                "deps" => vec![("Switch them on", AttentionAction::SwitchOnNeededMods)],
                "order" => vec![("Fix load order", AttentionAction::FixLoadOrder)],
                "logs" => vec![("Open logs", AttentionAction::Open(ActivePage::Logs))],
                _ => Vec::new(),
            };
            let rank = match (check.state, check.id) {
                (CheckState::Fail, _) => rank::BROKEN,
                (_, "proxy" | "id_table") => rank::MODS_OFF,
                (_, "folders") => rank::TIDY,
                _ => rank::MOD_PROBLEM,
            };
            push(rank, check.detail.clone(), check.id == "proxy" && check.state == CheckState::Fail, actions);
        }
        if let Some(text) = self.old_copies_summary() {
            push(rank::OLD_COPIES, text, false, vec![("Review", AttentionAction::ReviewOldCopies)]);
        }
        items.sort_by_key(|(rank, _)| *rank);
        let mut items: Vec<AttentionItem> = items.into_iter().map(|(_, item)| item).collect();
        if let (Some(item), Some(session)) = (items.first_mut(), &self.bisect_session) {
            if item.is_crash_finder() {
                item.short = Some(crash_finder_short(session));
            }
        }
        items
    }

    /// Runs the button of an [`AttentionItem`].
    pub(crate) fn run_attention_action(&mut self, action: AttentionAction) {
        match action {
            AttentionAction::Open(page) => self.navigate_to_page(page),
            AttentionAction::TurnModsOn => self.turn_mods_back_on(),
            AttentionAction::InstallFableExt => self.open_fableext_setup(),
            AttentionAction::CreateFolders => self.run_bootstrap(),
            AttentionAction::ChooseGameFolder => self.pick_and_open_game_folder(),
            AttentionAction::SwitchOnNeededMods => self.fix_all_disabled_deps(),
            AttentionAction::FixLoadOrder => self.auto_sort_load_order(),
            AttentionAction::GetGameSupport => self.open_game_support(),
            AttentionAction::CheckModsFit => self.open_game_fit(),
            AttentionAction::AddSupportFile => {
                if let Some(path) = self.platform.pick_mod_archive() {
                    self.queue_install_path(path);
                }
            }
            AttentionAction::PlayWithoutMods => self.trigger_launch(LaunchMode::Vanilla),
            AttentionAction::AcceptGameUpdate => self.accept_game_update(),
            AttentionAction::ShowUnsavedSettings => self.show_unsaved_settings(),
            AttentionAction::ReviewOldCopies => self.open_old_copies(),
            AttentionAction::ShowKeptCopies => self.kept_copies.open = true,
            AttentionAction::ShowLastSession => self.last_session_open = true,
            AttentionAction::OpenModsFolder => self.open_mods_folder(),
            AttentionAction::OpenGameFolder => self.open_game_folder(),
            AttentionAction::OpenTool(tab) => self.open_tool(tab),
        }
    }

    /// Undoes "Turn all mods off" or a "Play without mods" launch, whichever is active.
    pub(crate) fn turn_mods_back_on(&mut self) {
        if self.vanilla_unmounted {
            self.execute_remount_modded();
            return;
        }
        let Some(dir) = self.game_dir.clone() else {
            return;
        };
        match launcher::prepare_launch_mode(&dir, LaunchMode::Modded) {
            Ok(_) => {
                self.push_toast(false, "Mods are back on.".to_owned(), None);
                self.refresh_switches();
            }
            Err(err) => {
                self.push_toast(true, format!("Could not turn mods back on: {err}"), None);
            }
        }
    }

    fn accept_game_update(&mut self) {
        let (Some(game_dir), Some(mods_dir)) = (&self.game_dir, &self.mods_dir) else {
            return;
        };
        // The game file that was found changed, not whatever is there by now: a newer one must be
        // reported again. That also saves reading the whole file here.
        match update_shield::acknowledge_status(game_dir, mods_dir, &self.game_update_status) {
            Ok(status) => {
                self.game_update_status = status;
                self.push_toast(
                    false,
                    "Okay. You will be told the next time the game updates.".to_owned(),
                    None,
                );
                self.refresh_switches();
            }
            Err(err) => {
                self.push_toast(true, format!("Could not save that choice: {err}"), None);
            }
        }
    }
}
