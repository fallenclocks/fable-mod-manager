//! The guided crash bisector page.

use crate::theme::Weight as _;
use crate::wording::count;
use super::*;

impl ModsApp {
    pub(crate) fn render_bisector_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let close = theme::page_header(
            ui,
            p,
            "Find a crashing mod",
            // Room for the question once it is asked.
            if self.bisect_session.is_some() {
                ""
            } else {
                "Test the game a few times with some mods off until the crashing one is found."
            },
            Some(Section::Fix.label()),
        );

        let mut do_start = false;
        let mut verdict_click: Option<BisectVerdict> = None;
        let mut do_finish: Option<Option<String>> = None;
        let mut do_launch = false;

        let names = self.mod_names();
        let Some(session) = &self.bisect_session else {
            theme::card_frame(p, false, 9)
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        "First switch on the mods you had when the game crashed, then press Start. Your setup is saved now and put back at the end.",
                    );
                    ui.add_space(12.0);
                    if theme::primary_button(ui, p, None, "Start", true, "").clicked() {
                        do_start = true;
                    }
                });
            self.run_bisector(&mods_dir, do_start, None, None, false);
            if close {
                self.navigate_to_page(Section::Fix.page());
            }
            return;
        };

        // The question and its answers stay above the lists, so they are always in view.
        let outcome = session.outcome();
        theme::card_frame(p, false, 9)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let title = |ui: &mut Ui, text: String| {
                    ui.label(RichText::new(text).size(15.0).semibold().color(p.text_primary));
                };
                match &outcome {
                    BisectOutcome::InProgress {
                        suspects,
                        estimated_steps_left,
                        ..
                    } => {
                        title(
                            ui,
                            format!(
                                "Test {}: play, then say what happened",
                                session.history.len() + 1
                            ),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if !self.in_sample_mode && ui.button("Play to test").clicked() {
                                do_launch = true;
                            }
                            if theme::primary_button(ui, p, None, "It worked", true, "").clicked() {
                                verdict_click = Some(BisectVerdict::Good);
                            }
                            if theme::danger_button(ui, "It crashed").clicked() {
                                verdict_click = Some(BisectVerdict::Bad);
                            }
                            if ui.button("Stop and restore my mods").clicked() {
                                do_finish = Some(None);
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "{} could be the cause. About {} left.",
                                count(suspects.len(), "mod", "mods"),
                                count(*estimated_steps_left, "test", "tests")
                            ))
                            .color(p.text_secondary),
                        );
                    }
                    BisectOutcome::Isolated {
                        culprit,
                        steps_taken,
                        ..
                    } => {
                        title(ui, format!("This mod causes the crash: {}", names.of(culprit)));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Found in {}.",
                                    count(*steps_taken, "test", "tests")
                                ))
                                .color(p.text_secondary),
                            );
                            if names.of(culprit) != culprit {
                                theme::copyable_id(ui, p, culprit);
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let off = "Switch it off and restore the rest";
                            if theme::primary_button(ui, p, None, off, true, "").clicked() {
                                do_finish = Some(Some(culprit.clone()));
                            }
                            if ui.button("Restore all my mods").clicked() {
                                do_finish = Some(None);
                            }
                        });
                    }
                    BisectOutcome::NoSingleCulprit { steps_taken, .. } => {
                        title(ui, "No single mod causes the crash".to_owned());
                        ui.label(
                            RichText::new(format!(
                                "It did not crash in {}. It may take two mods together, or something other than a mod.",
                                count(*steps_taken, "test", "tests")
                            ))
                            .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                        if theme::primary_button(ui, p, None, "Restore my mods", true, "").clicked() {
                            do_finish = Some(None);
                        }
                    }
                }
            });
        ui.add_space(8.0);

        theme::page_scroll(ui, "bisector_page_scroll", 0.0, |ui| {
                let list = |ui: &mut Ui, title: &str, ids: &[String]| {
                    if ids.is_empty() {
                        return;
                    }
                    let heading = format!("{title} ({})", ids.len());
                    // A few are shown right away, 200 only when asked for.
                    egui::CollapsingHeader::new(heading)
                        .id_salt(title)
                        .default_open(ids.len() <= 8)
                        .show(ui, |ui| {
                            for id in ids {
                                ui.horizontal(|ui| {
                                    ui.label(names.of(id));
                                    if names.of(id) != id {
                                        theme::copyable_id(ui, p, id);
                                    }
                                });
                            }
                        });
                };
                match &outcome {
                    BisectOutcome::InProgress {
                        test_mods,
                        disabled_for_step,
                        suspects,
                        ..
                    } => {
                        let likely: Vec<_> = session
                            .ranked_suspects
                            .iter()
                            .filter(|s| suspects.contains(&s.mod_id) && !clues(s).is_empty())
                            .take(3)
                            .collect();
                        if !likely.is_empty() {
                            ui.label(RichText::new("Look at these first").semibold());
                            for suspect in likely {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(names.of(&suspect.mod_id));
                                    ui.label(
                                        RichText::new(clues(suspect).join(", "))
                                            .color(p.text_secondary),
                                    );
                                });
                            }
                            ui.add_space(8.0);
                        }
                        list(ui, "On for this test", test_mods);
                        let off: Vec<String> = disabled_for_step.to_vec();
                        list(ui, "Off for this test", &off);
                    }
                    BisectOutcome::Isolated {
                        required_ancestors, ..
                    } => list(ui, "Mods it needs, loaded with it", required_ancestors),
                    BisectOutcome::NoSingleCulprit { .. } => {}
                }
            });

        self.run_bisector(&mods_dir, false, verdict_click, do_finish, do_launch);
        if close {
            self.navigate_to_page(Section::Fix.page());
        }
    }

    /// Does what was clicked on the page.
    fn run_bisector(
        &mut self,
        mods_dir: &Path,
        do_start: bool,
        verdict_click: Option<BisectVerdict>,
        do_finish: Option<Option<String>>,
        do_launch: bool,
    ) {
        if do_start {
            match bisector::start_session(mods_dir) {
                Ok(session) => {
                    self.bisect_session = Some(session);
                    // The page itself asks what to do next.
                    self.refresh_switches();
                }
                Err(err) => {
                    self.push_toast(true, err, None);
                }
            }
        }
        if do_launch {
            self.trigger_launch(LaunchMode::Modded);
        }
        if let Some(v) = verdict_click {
            if let Some(ref mut session) = self.bisect_session {
                match bisector::record_verdict(mods_dir, session, v) {
                    Ok(_) => self.refresh_switches(),
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
        if let Some(disable_culprit) = do_finish {
            if let Some(session) = self.bisect_session.take() {
                match bisector::finish_session(mods_dir, &session, disable_culprit.as_deref()) {
                    Ok(()) => {
                        let msg = match disable_culprit {
                            Some(ref c) => format!(
                                "Switched off {} and restored your other mods.",
                                self.mod_name(c)
                            ),
                            None => "Stopped. Your mods are as they were.".to_owned(),
                        };
                        self.push_toast(false, msg, None);
                        self.refresh_switches();
                    }
                    Err(err) => {
                        self.bisect_session = Some(session);
                        self.push_toast(true, err, None);
                    }
                }
            }
        }
    }
}

/// Why a mod is a likely cause, in the player's words. Empty when nothing points to it.
fn clues(suspect: &fablex_scene::BisectSuspectScore) -> Vec<&str> {
    use fablex_scene::ModTrustLevel;
    let mut clues: Vec<&str> = Vec::new();
    for reason in &suspect.reasons {
        // Those from the log are written by this app.
        if reason.ends_with("in the game log") {
            clues.push(reason);
        }
    }
    match suspect.trust_level {
        ModTrustLevel::Native => clues.push("has program files"),
        ModTrustLevel::GameMemoryAccess => clues.push("changes how the game works"),
        ModTrustLevel::Sandboxed => {}
    }
    clues
}
