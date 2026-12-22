//! The guided crash bisector page.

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
            "Crash Bisector",
            "Dependency-aware binary search that isolates a crashing mod in O(log N) launches while keeping dependencies active.",
            "Close bisector",
        );

        let mut do_start = false;
        let mut verdict_click: Option<BisectVerdict> = None;
        let mut do_finish: Option<Option<String>> = None;
        let mut do_launch = false;

        ScrollArea::vertical()
            .id_salt("bisector_page_scroll")
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        match &self.bisect_session {
                            None => {
                                ui.label(
                                    "Ready to start. Make sure your crashing loadout is currently active, then click below. Your original setup is automatically snapshotted and restored when finished.",
                                );
                                ui.add_space(12.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Start Crash Bisector")
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    do_start = true;
                                }
                            }
                            Some(session) => {
                                let outcome = session.outcome();
                                match outcome {
                                    BisectOutcome::InProgress {
                                        test_mods,
                                        disabled_for_step,
                                        suspects,
                                        estimated_steps_left,
                                    } => {
                                        ui.label(
                                            RichText::new(format!(
                                                "Step {}  •  {} suspect(s) remaining  •  ~{} test(s) left",
                                                session.history.len() + 1,
                                                suspects.len(),
                                                estimated_steps_left
                                            ))
                                            .size(15.0)
                                            .strong()
                                            .color(p.text_primary),
                                        );
                                        ui.add_space(6.0);
                                        ui.colored_label(
                                            p.accent_highlight,
                                            format!(
                                                "Active for this probe ({}): {}",
                                                test_mods.len(),
                                                test_mods.join(", ")
                                            ),
                                        );
                                        if !disabled_for_step.is_empty() {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Temporarily disabled ({}): {}",
                                                    disabled_for_step.len(),
                                                    disabled_for_step.join(", ")
                                                ))
                                                .color(p.text_muted),
                                            );
                                        }

                                        if !session.ranked_suspects.is_empty() {
                                            ui.add_space(4.0);
                                            let top: Vec<String> = session
                                                .ranked_suspects
                                                .iter()
                                                .take(3)
                                                .map(|s| {
                                                    format!("{} (score {})", s.mod_id, s.score)
                                                })
                                                .collect();
                                            ui.label(
                                                RichText::new(format!(
                                                    "Top ranked suspects: {}",
                                                    top.join(", ")
                                                ))
                                                .color(p.text_muted),
                                            );
                                        }

                                        ui.add_space(12.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if !self.in_sample_mode
                                                && ui.button("Launch Modded to Test").clicked()
                                            {
                                                do_launch = true;
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Worked (No Crash)")
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(p.accent),
                                                )
                                                .clicked()
                                            {
                                                verdict_click = Some(BisectVerdict::Good);
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Crashed / Reproduced")
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(Color32::from_rgb(164, 48, 52)),
                                                )
                                                .clicked()
                                            {
                                                verdict_click = Some(BisectVerdict::Bad);
                                            }
                                        });
                                        ui.add_space(8.0);
                                        if ui.button("Cancel & Restore Original").clicked() {
                                            do_finish = Some(None);
                                        }
                                    }
                                    BisectOutcome::Isolated {
                                        culprit,
                                        required_ancestors,
                                        steps_taken,
                                    } => {
                                        ui.colored_label(
                                            p.coral,
                                            RichText::new(format!(
                                                "Isolated culprit: {culprit} (in {steps_taken} step(s))"
                                            ))
                                            .size(15.0)
                                            .strong(),
                                        );
                                        if !required_ancestors.is_empty() {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Required dependencies loaded with it: {}",
                                                    required_ancestors.join(", ")
                                                ))
                                                .color(p.text_muted),
                                            );
                                        }
                                        ui.add_space(10.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(
                                                            "Disable culprit & restore rest",
                                                        )
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                    )
                                                    .fill(p.accent),
                                                )
                                                .clicked()
                                            {
                                                do_finish = Some(Some(culprit.clone()));
                                            }
                                            if ui.button("Restore all original mods").clicked() {
                                                do_finish = Some(None);
                                            }
                                        });
                                    }
                                    BisectOutcome::NoSingleCulprit {
                                        detail,
                                        steps_taken,
                                    } => {
                                        ui.colored_label(
                                            p.gold,
                                            format!(
                                                "No single culprit found ({steps_taken} step(s))"
                                            ),
                                        );
                                        ui.label(detail);
                                        ui.add_space(10.0);
                                        if ui.button("Restore original mods").clicked() {
                                            do_finish = Some(None);
                                        }
                                    }
                                }
                            }
                        }
                    });
            });

        if do_start {
            match bisector::start_session(&mods_dir) {
                Ok(session) => {
                    self.bisect_session = Some(session);
                    self.push_toast(
                        false,
                        "Started Crash Bisector session. Test the staged mod subset and record whether it worked or crashed.".to_owned(),
                        None,
                    );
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
                match bisector::record_verdict(&mods_dir, session, v) {
                    Ok(_) => self.refresh_switches(),
                    Err(err) => self.push_toast(true, err, None),
                }
            }
        }
        if let Some(disable_culprit) = do_finish {
            if let Some(session) = self.bisect_session.take() {
                match bisector::finish_session(&mods_dir, &session, disable_culprit.as_deref()) {
                    Ok(()) => {
                        let msg = match disable_culprit {
                            Some(ref c) => format!(
                                "Bisector finished: disabled '{c}' and restored the rest of your original loadout."
                            ),
                            None => "Bisector cancelled: restored your original loadout.".to_owned(),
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
        if close {
            self.active_page = ActivePage::Mods;
        }
    }
}
