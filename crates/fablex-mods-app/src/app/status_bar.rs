//! The bottom status bar.

use super::*;

impl ModsApp {
    /// Draws the bottom status bar.
    pub(super) fn render_status_bar(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts) {
        let FrameFacts {
            game_running,
            has_ready_mods,
            viewport_w,
            ..
        } = *frame;
        // 2. Clean single-line Bottom Status Bar
        let status_frame = egui::Frame::new()
            .fill(p.bg_panel)
            .inner_margin(Margin::symmetric(14, 5))
            .stroke(Stroke::new(1.0, p.border_subtle));
        egui::Panel::bottom("status_bar")
            .frame(status_frame)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dot_col = if game_running || self.vanilla_unmounted {
                        p.gold
                    } else if has_ready_mods {
                        p.accent_highlight
                    } else {
                        p.text_muted
                    };
                    let (dot_r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(dot_r.center(), 3.5, dot_col);

                    let folder_display = if self.in_sample_mode {
                        "Practice Library (Samples)".to_owned()
                    } else {
                        self.game_dir
                            .as_deref()
                            .map_or_else(|| "No folder selected".to_owned(), compact_path_label)
                    };
                    let folder_lbl = ui.label(
                        RichText::new(folder_display)
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    if let Some(ref full) = self.game_dir {
                        folder_lbl.on_hover_text(full.display().to_string());
                    }

                    ui.separator();
                    let short_ver = self
                        .fablex_version
                        .split_whitespace()
                        .next()
                        .unwrap_or(&self.fablex_version);
                    ui.label(
                        RichText::new(format!("FableExt {short_ver}"))
                            .size(11.5)
                            .color(p.text_muted),
                    );

                    ui.separator();
                    let id_col = if self.id_table_status.starts_with("OK") || self.in_sample_mode {
                        p.text_secondary
                    } else if self.id_table_status.starts_with("Mismatch") {
                        p.coral
                    } else {
                        p.gold
                    };
                    ui.label(
                        RichText::new(format!("ID table: {}", self.id_table_status))
                            .size(11.5)
                            .color(id_col),
                    );

                    if self.storage_summary.total_mods_bytes > 0 && viewport_w >= 820.0 {
                        ui.separator();
                        ui.label(
                            RichText::new(format_bytes(self.storage_summary.total_mods_bytes))
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if !self.conflict_report.all_conflicts.is_empty() {
                            theme::badge_pill(
                                ui,
                                &format!(
                                    "{} file conflict(s)",
                                    self.conflict_report.all_conflicts.len()
                                ),
                                p.gold,
                                p.gold_soft,
                            );
                        }
                        if viewport_w >= 860.0 {
                            ui.label(
                                RichText::new("Ctrl+K Palette · Ctrl+Z Undo")
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        }
                    });
                });
            });
    }
}
