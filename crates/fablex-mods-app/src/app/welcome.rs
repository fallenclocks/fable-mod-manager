//! The first-run welcome screen.

use super::*;

impl ModsApp {
    pub(super) fn render_welcome_screen(
        &self,
        ui: &mut Ui,
        p: &Palette,
        choose_folder_clicked: &mut bool,
        try_sample_clicked: &mut bool,
        rescan_clicked: &mut bool,
        open_discovered: &mut Option<PathBuf>,
    ) {
        let full_rect = ui.max_rect();
        theme::paint_albion_backdrop(ui.painter(), full_rect, self.theme_mode);

        let card_bg = if p.is_dark {
            Color32::from_rgba_unmultiplied(18, 22, 29, 240)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 244)
        };
        let shadow_alpha = if p.is_dark { 130 } else { 36 };

        ScrollArea::vertical().show(ui, |ui| {
            let avail_w = ui.available_width();
            let avail_h = ui.available_height();
            let card_w = (avail_w - 40.0).clamp(320.0, 560.0);
            let compact = avail_h < 420.0;
            let top_pad = if compact {
                12.0
            } else {
                ((avail_h - 340.0) * 0.32).clamp(20.0, 88.0)
            };

            ui.add_space(top_pad);
            ui.horizontal(|ui| {
                let side_pad = ((avail_w - card_w) * 0.5).max(16.0);
                ui.add_space(side_pad);

                egui::Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(14))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 12],
                        blur: 30,
                        spread: 2,
                        color: Color32::from_black_alpha(shadow_alpha),
                    })
                    .inner_margin(Margin::symmetric(26, if compact { 16 } else { 24 }))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(card_w - 52.0);
                            ui.vertical_centered(|ui| {
                                let logo_sz = if compact { 48.0 } else { 64.0 };
                                let (emblem_rect, _) =
                                    ui.allocate_exact_size(vec2(logo_sz, logo_sz), Sense::hover());
                                theme::draw_brand_logo(ui, emblem_rect);
                                ui.add_space(if compact { 8.0 } else { 12.0 });
                                ui.label(
                                    RichText::new("Welcome to Fable Mod Manager")
                                        .size(if compact { 19.0 } else { 23.0 })
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.add_space(5.0);
                                ui.label(
                                    RichText::new(
                                        "Point at your modded or vanilla Fable installation, or explore the built-in practice library before launch.",
                                    )
                                    .size(13.0)
                                    .color(p.text_secondary),
                                );
                                ui.add_space(if compact { 12.0 } else { 16.0 });
                            });

                            ui.columns(1, |cols| {
                                cols[0].with_layout(
                                    egui::Layout::top_down(Align::Center),
                                    |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            let row_pad =
                                                ((ui.available_width() - 454.0) * 0.5).max(0.0);
                                            if row_pad > 0.0 {
                                                ui.add_space(row_pad);
                                            }
                                            let choose_btn = egui::Button::new(
                                                RichText::new("Choose game folder…")
                                                    .size(13.5)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(p.accent)
                                            .stroke(Stroke::new(
                                                1.0,
                                                p.accent_highlight.linear_multiply(0.6),
                                            ))
                                            .corner_radius(CornerRadius::same(8))
                                            .min_size(vec2(0.0, 34.0));
                                            if ui.add(choose_btn).clicked() {
                                                *choose_folder_clicked = true;
                                            }

                                            if self.sample_library_opener.is_some() {
                                                let sample_btn = egui::Button::new(
                                                    RichText::new("Try sample library")
                                                        .size(13.5)
                                                        .strong()
                                                        .color(p.gold),
                                                )
                                                .fill(p.gold_soft)
                                                .stroke(Stroke::new(
                                                    1.0,
                                                    p.gold.linear_multiply(0.55),
                                                ))
                                                .corner_radius(CornerRadius::same(8))
                                                .min_size(vec2(0.0, 34.0));
                                                if ui.add(sample_btn).clicked() {
                                                    *try_sample_clicked = true;
                                                }
                                            }

                                            let scan_btn = egui::Button::new(
                                                RichText::new("Scan for installations")
                                                    .size(13.0)
                                                    .color(p.text_primary),
                                            )
                                            .corner_radius(CornerRadius::same(8))
                                            .min_size(vec2(0.0, 34.0));
                                            if ui.add(scan_btn).clicked() {
                                                *rescan_clicked = true;
                                            }
                                        });
                                    },
                                );
                            });

                            ui.add_space(if compact { 10.0 } else { 16.0 });
                            ui.separator();
                            ui.add_space(if compact { 8.0 } else { 10.0 });

                            if !self.discovered_installs.is_empty() {
                                ui.label(
                                    RichText::new("Detected Fable installations")
                                        .size(12.5)
                                        .strong()
                                        .color(p.accent_highlight),
                                );
                                ui.add_space(6.0);
                                for item in &self.discovered_installs {
                                    egui::Frame::new()
                                        .fill(p.bg_card)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal_wrapped(|ui| {
                                                theme::badge_pill(
                                                    ui,
                                                    &format!("[{}]", item.store.label()),
                                                    p.accent_highlight,
                                                    p.accent_soft,
                                                );
                                                theme::badge_pill(
                                                    ui,
                                                    &format!("[{}]", item.state.label()),
                                                    p.gold,
                                                    p.gold_soft,
                                                );
                                                ui.label(
                                                    RichText::new(item.path.display().to_string())
                                                        .size(12.0)
                                                        .color(p.text_secondary),
                                                );
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(format!(
                                                                "Open {}",
                                                                item.path.display()
                                                            ))
                                                            .color(Color32::WHITE),
                                                        )
                                                        .fill(p.accent),
                                                    )
                                                    .clicked()
                                                {
                                                    *open_discovered = Some(item.path.clone());
                                                }
                                            });
                                        });
                                    ui.add_space(4.0);
                                }
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    let pill_pad = ((ui.available_width() - 404.0) * 0.5).max(0.0);
                                    if pill_pad > 0.0 {
                                        ui.add_space(pill_pad);
                                    }
                                    theme::badge_pill(
                                        ui,
                                        "100% Offline",
                                        p.accent_highlight,
                                        p.accent_soft,
                                    );
                                    theme::badge_pill(
                                        ui,
                                        "Virtual Data Explorer",
                                        p.text_secondary,
                                        p.bg_card,
                                    );
                                    theme::badge_pill(
                                        ui,
                                        "Visual TOML Editor",
                                        p.text_secondary,
                                        p.bg_card,
                                    );
                                    theme::badge_pill(
                                        ui,
                                        "Crash Bisector",
                                        p.text_secondary,
                                        p.bg_card,
                                    );
                                });
                                if !compact {
                                    ui.add_space(8.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(
                                                "No Fable installation was auto-detected yet. Choose your folder above, try the sample library, or pass --game-dir <path>.",
                                            )
                                            .size(12.0)
                                            .color(p.text_muted),
                                        );
                                    });
                                }
                            }
                        });
                    });
            });
            ui.add_space(24.0);
        });
    }
}
