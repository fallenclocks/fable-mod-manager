//! The Doctor report page.

use super::*;

impl ModsApp {
    pub(crate) fn render_doctor_page(&mut self, ui: &mut Ui, p: &Palette) {
        let close = theme::page_header(
            ui,
            p,
            "Check my setup",
            "Looks at your game, FableExt and every mod. Share the report when you ask for help.",
            Some(Section::Fix.label()),
        );

        let text = self.doctor_report_text.clone().unwrap_or_default();
        let mut do_rerun = false;

        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("Copy report").strong().color(p.on_accent))
                        .fill(p.accent),
                )
                .clicked()
            {
                ui.ctx().copy_text(text.clone());
                self.push_toast(false, "Report copied.".to_owned(), None);
            }
            if ui.button("Check again").clicked() {
                do_rerun = true;
            }
        });
        ui.add_space(8.0);

        egui::Frame::new()
            .fill(p.bg_card)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::both()
                    .id_salt("doctor_page_scroll")
                    .show(ui, |ui| {
                        ui.label(RichText::new(&text).monospace().color(p.text_primary));
                    });
            });

        if do_rerun {
            self.run_doctor_now();
        }
        if close {
            self.navigate_to_page(Section::Fix.page());
            self.doctor_report_text = None;
        }
    }
}
