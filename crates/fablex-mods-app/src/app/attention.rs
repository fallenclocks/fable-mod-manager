//! What needs the player's attention: one line under the top bar, listed in full under
//! **Fix a problem**. Nothing is drawn when everything is fine.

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
    PlayWithoutMods,
    AcceptGameUpdate,
    ShowUnsavedSettings,
    ReviewOldCopies,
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
}

/// How serious an item is. The line under the top bar shows the first one only.
mod rank {
    /// Mods can't work like this, or parts of the app are paused.
    pub(super) const BROKEN: u8 = 0;
    /// Explains why some or all mods do nothing right now.
    pub(super) const MODS_OFF: u8 = 1;
    /// A mod did something wrong, or could.
    pub(super) const MOD_PROBLEM: u8 = 2;
    /// Nothing is wrong in the game.
    pub(super) const TIDY: u8 = 3;
    pub(super) const OLD_COPIES: u8 = 4;
}

/// What the crash finder has done to the switches.
fn crash_finder_text(session: &fablex_scene::BisectSessionState) -> String {
    if !matches!(session.outcome(), fablex_scene::BisectOutcome::InProgress { .. }) {
        return "The crash finder is done. Open it to get your mods back.".to_owned();
    }
    match session.disabled_mods_for_current_step().len() {
        0 => "The crash finder is running. All the mods you had on are on for this test.".to_owned(),
        n => format!(
            "The crash finder is running. {} off for this test.",
            count(n, "mod is", "mods are")
        ),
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
        if self.game_dir.is_none() {
            return Vec::new();
        }
        let mut push = |rank: u8, text: String, setup: bool, actions: Vec<(&'static str, AttentionAction)>| {
            items.push((rank, AttentionItem { text, actions, setup }));
        };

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
                    rank::MODS_OFF,
                    crash_finder_text(session),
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
        // The Mods page shows the whole notice itself.
        if self.active_page != ActivePage::Mods {
            if let Some(text) = self.kept_copies_summary() {
                push(
                    rank::MOD_PROBLEM,
                    text,
                    false,
                    vec![("Show on Mods", AttentionAction::Open(ActivePage::Mods))],
                );
            }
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
                    ("Add support file…", AttentionAction::AddSupportFile),
                    ("Launch without mods", AttentionAction::PlayWithoutMods),
                    ("Hide this until the next update", AttentionAction::AcceptGameUpdate),
                ],
                "id_table" => vec![
                    ("Add support file…", AttentionAction::AddSupportFile),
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
        items.into_iter().map(|(_, item)| item).collect()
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
            AttentionAction::AddSupportFile => {
                if let Some(path) = self.platform.pick_mod_archive() {
                    self.queue_install_path(path);
                }
            }
            AttentionAction::PlayWithoutMods => self.trigger_launch(LaunchMode::Vanilla),
            AttentionAction::AcceptGameUpdate => self.accept_game_update(),
            AttentionAction::ShowUnsavedSettings => self.show_unsaved_settings(),
            AttentionAction::ReviewOldCopies => self.open_old_copies(),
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

    /// Asks once whether the app may contact GitHub. Nothing is sent until the answer is yes.
    pub(super) fn render_update_question(&mut self, ui: &mut Ui, p: Palette) {
        if self.auto_check_updates.is_some() || self.update_backend.is_none() {
            return;
        }
        let mut answer = None;
        egui::Panel::top("update_question")
            .frame(
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .inner_margin(Margin::symmetric(14, 7)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Check for app updates each time you start? This contacts GitHub.")
                            .color(p.text_primary),
                    );
                    if ui.button("Yes, check").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("No thanks").clicked() {
                        answer = Some(false);
                    }
                });
            });
        if let Some(enabled) = answer {
            self.choose_auto_update_check(enabled);
        }
    }

    /// Draws the one-line strip, or nothing when all is well.
    pub(super) fn render_attention_line(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts) {
        // Fix a problem lists every item in full.
        if self.active_page == ActivePage::FixProblem {
            return;
        }
        let on_home = self.active_page == ActivePage::Home;
        let items: Vec<&AttentionItem> = frame
            .attention
            .iter()
            .filter(|i| !(on_home && i.setup))
            .collect();
        let Some(first) = items.first() else {
            return;
        };
        let mut clicked = None;
        egui::Panel::top("attention_line")
            .frame(
                egui::Frame::new()
                    .fill(p.gold_soft)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .inner_margin(Margin::symmetric(14, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if items.len() > 1
                            && ui
                                .button(format!("{} more", items.len() - 1))
                                .on_hover_text("See everything that needs attention")
                                .clicked()
                        {
                            clicked = Some(AttentionAction::Open(ActivePage::FixProblem));
                        }
                        match first.actions.as_slice() {
                            [] => {}
                            [(label, action)] => {
                                if ui.button(*label).clicked() {
                                    clicked = Some(*action);
                                }
                            }
                            _ => {
                                if ui.button("See options").clicked() {
                                    clicked = Some(AttentionAction::Open(ActivePage::FixProblem));
                                }
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                            ui.label(RichText::new("!").strong().color(p.gold));
                            ui.add(
                                egui::Label::new(RichText::new(&first.text).color(p.gold)).truncate(),
                            );
                        });
                    });
                });
            });
        if let Some(action) = clicked {
            self.run_attention_action(action);
        }
    }
}
