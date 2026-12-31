//! Check my setup: what needs attention, what is fine, and what does not matter now.

use crate::theme::Weight as _;
use super::*;
use crate::app::AttentionAction;
use crate::setup_report::{self, SetupLine, SetupState};
use crate::wording::count;

impl ModsApp {
    pub(crate) fn render_doctor_page(&mut self, ui: &mut Ui, p: &Palette) {
        let close = theme::page_header(
            ui,
            p,
            "Check my setup",
            "Looks at your game, FableExt and every mod.",
            Some(Section::Fix.label()),
        );

        let checking = self.is_checking_setup();
        let lines = self.setup_lines();
        let mut run: Option<AttentionAction> = None;
        let mut again = false;

        ui.horizontal_wrapped(|ui| {
            again = ui.add_enabled(!checking, egui::Button::new("Check again")).clicked();
            if ui
                .add_enabled(lines.is_some(), egui::Button::new("Copy report"))
                .on_hover_text("Copies the full technical report, for when you ask for help")
                .clicked()
            {
                if let Some(text) = self.setup_report_text() {
                    ui.ctx().copy_text(text);
                    self.push_toast(false, "Report copied.".to_owned(), None);
                }
            }
        });
        ui.add_space(8.0);

        if checking {
            theme::working(ui, p, "Checking your setup…");
        }
        if let Some(lines) = &lines {
            theme::page_scroll(ui, "doctor_page_scroll", 0.0, |ui| {
                run = render_setup_lines(ui, p, lines);
            });
        }

        if again {
            self.request_setup_check();
        }
        if let Some(action) = run {
            self.run_attention_action(action);
        }
        if close {
            self.navigate_to_page(Section::Fix.page());
        }
    }

    /// The report in plain words, or `None` before there is one.
    pub(crate) fn setup_lines(&self) -> Option<Vec<SetupLine>> {
        let report = self.setup_report.as_ref()?;
        Some(setup_report::lines(report, self.setup_facts(), &self.mod_names()))
    }
}

fn render_setup_lines(ui: &mut Ui, p: &Palette, lines: &[SetupLine]) -> Option<AttentionAction> {
    let mut run = None;
    let of = |state| lines.iter().filter(move |l| l.state == state);
    let heading = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).size(15.0).semibold().color(p.text_primary));
        ui.add_space(2.0);
    };

    match of(SetupState::Attention).count() {
        0 => heading(ui, "Nothing needs your attention"),
        n => heading(ui, &count(n, "thing needs attention", "things need attention")),
    }
    for l in of(SetupState::Attention) {
        egui::Frame::new()
            .fill(p.gold_soft)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(&l.title).semibold().color(p.gold));
                for detail in &l.details {
                    ui.label(RichText::new(detail).size(13.0).color(p.text_primary));
                }
                if !l.actions.is_empty() {
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        for (label, action) in &l.actions {
                            if ui.button(*label).clicked() {
                                run = Some(*action);
                            }
                        }
                    });
                }
            });
        ui.add_space(4.0);
    }

    for (state, title) in [(SetupState::Good, "Looks good"), (SetupState::Later, "Not needed now")] {
        if of(state).next().is_none() {
            continue;
        }
        ui.add_space(8.0);
        heading(ui, title);
        theme::card_frame(p, false, 8)
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().interact_size.y = 20.0;
                for l in of(state) {
                    ui.horizontal_wrapped(|ui| {
                        if state == SetupState::Good {
                            ui.label(RichText::new("OK").size(12.0).semibold().color(p.accent_highlight));
                        }
                        ui.label(RichText::new(&l.title).color(p.text_primary));
                    });
                    for detail in &l.details {
                        ui.label(RichText::new(detail).size(13.0).color(p.text_secondary));
                    }
                    if !l.actions.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            for (label, action) in &l.actions {
                                if ui.button(*label).clicked() {
                                    run = Some(*action);
                                }
                            }
                        });
                    }
                    ui.add_space(4.0);
                }
            });
    }
    run
}
