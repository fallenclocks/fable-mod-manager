//! The first-run welcome screen, shown until a game folder is chosen.

use crate::theme::Weight as _;
use super::*;

impl ModsApp {
    pub(super) fn render_welcome_screen(&mut self, ui: &mut Ui, p: &Palette) {
        theme::paint_albion_backdrop(ui.painter(), ui.max_rect(), self.theme_mode);
        
        ScrollArea::vertical()
            .id_salt("welcome_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail_w = ui.available_width();
                let card_w = (avail_w - 32.0).clamp(280.0, 560.0);
                let roomy = ui.available_height() >= 480.0;
                ui.add_space(if roomy { 36.0 } else { 12.0 });
                ui.horizontal(|ui| {
                    ui.add_space(((avail_w - card_w) * 0.5).max(0.0));
                    egui::Frame::new()
                        .fill(p.bg_modal)
                        .stroke(Stroke::new(1.0, p.border_strong))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(20))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(card_w - 40.0);
                                ui.label(
                                    RichText::new("Welcome to Fable Mod Manager")
                                        .size(20.0)
                                        .semibold()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new("Add mods, switch them on or off, and play. No account needed.")
                                        .color(p.text_secondary),
                                );
                                ui.add_space(12.0);
                                if self.is_starting() {
                                    // Which steps are left is only known once the search ends.
                                    setup::looking_for_game(ui, p);
                                    ui.add_space(8.0);
                                    let choose = egui::Button::new("Choose game folder…");
                                    if ui.add_enabled(!self.is_opening_folder(), choose).clicked() {
                                        self.pick_and_open_game_folder();
                                    }
                                } else {
                                    self.render_setup_checklist(ui, p);
                                }
                                // Offered above when the game was not found.
                                if self.sample_library_opener.is_some()
                                    && (self.is_starting() || !self.show_not_found_help())
                                {
                                    ui.add_space(12.0);
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.button("Open practice library").clicked() {
                                            self.open_practice_library();
                                        }
                                        ui.label(
                                            RichText::new("Practice with example mods. No game needed.")
                                                .color(p.text_secondary),
                                        );
                                    });
                                }
                            });
                        });
                });
                ui.add_space(12.0);
            });

        }

    pub(super) fn open_practice_library(&mut self) {
        match self.sample_library_opener.as_mut().map(|opener| opener()) {
                Some(Ok(dir)) => self.open_game_dir(dir, true),
                Some(Err(err)) => self.push_toast(true, err, None),
                None => {}
        }
    }
}
