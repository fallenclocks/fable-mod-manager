//! The Logs page.

use crate::wording::count;
use super::*;

impl ModsApp {
    pub(crate) fn render_logs_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let close = theme::page_header(
            ui,
            p,
            "Game logs",
            "What FableExt and your mods reported while the game was running.",
            Some(Section::Fix.label()),
        );

        let mut do_refresh = false;
        let mut do_open_raw = false;
        let mut clicked_mod_id: Option<String> = None;
        let mut disable_suspect: Option<String> = None;
        let mut open_bisector = false;

        let names = self.mod_names();
        // Which mods reported problems, the worst first
        let triage = mod_insights::triage_log_entries(&self.log_entries);
        if !triage.is_empty() {
            let installed_enabled: std::collections::BTreeSet<String> = self
                .report
                .as_ref()
                .map(|r| {
                    r.mods
                        .iter()
                        .filter(|m| !m.player_off)
                        .map(|m| m.mod_id.clone())
                        .collect()
                })
                .unwrap_or_default();

            egui::Frame::new()
                .fill(p.coral_soft)
                .stroke(Stroke::new(1.0, p.coral.linear_multiply(0.55)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(
                            p.coral,
                            RichText::new(format!(
                                "{} reported problems",
                                count(triage.len(), "mod", "mods")
                            ))
                            .strong(),
                        );
                        if ui.button("Find a crashing mod").clicked() {
                            open_bisector = true;
                        }
                    });
                    ui.add_space(4.0);
                    for item in triage.iter().take(4) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(names.of(&item.mod_id))
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if names.of(&item.mod_id) != item.mod_id {
                                theme::copyable_id(ui, p, &item.mod_id);
                            }
                            if item.errors > 0 {
                                theme::badge_pill(
                                    ui,
                                    &count(item.errors, "error", "errors"),
                                    p.coral,
                                    p.bg_deep,
                                );
                            }
                            if item.warnings > 0 {
                                theme::badge_pill(
                                    ui,
                                    &count(item.warnings, "warning", "warnings"),
                                    p.gold,
                                    p.bg_deep,
                                );
                            }
                            if ui
                                .button("Show only these")
                                .on_hover_text(format!("Only entries of {}", names.of(&item.mod_id)))
                                .clicked() {
                                clicked_mod_id = Some(item.mod_id.clone());
                            }
                            if installed_enabled.contains(&item.mod_id)
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("Switch off {}", names.of(&item.mod_id)))
                                                .size(12.0)
                                                .color(theme::ON_DANGER),
                                        )
                                        .fill(theme::DANGER),
                                    )
                                    .clicked()
                            {
                                disable_suspect = Some(item.mod_id.clone());
                            }
                        });
                    }
                });
            ui.add_space(6.0);
        }

        egui::Frame::new()
            .fill(p.bg_card)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Show").color(p.text_muted));
                    let levels: [(&str, Option<LogLevel>); 5] = [
                        ("Everything", None),
                        ("Debug", Some(LogLevel::Debug)),
                        ("Info", Some(LogLevel::Info)),
                        ("Warnings", Some(LogLevel::Warn)),
                        ("Errors", Some(LogLevel::Error)),
                    ];
                    for (label, lvl) in levels {
                        let selected = self.log_filter.min_level == lvl;
                        if ui.selectable_label(selected, label).clicked() {
                            self.log_filter.min_level = lvl;
                        }
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let lbl = ui.label("Filter logs");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.log_filter.query)
                            .desired_width(250.0)
                            .hint_text("Search text, mod or code…"),
                    )
                    .labelled_by(lbl.id);

                    if let Some(ref mod_id) = self.log_filter.mod_id.clone() {
                        ui.colored_label(p.accent_highlight, format!("Only {}", names.of(mod_id)));
                        if ui.button("Show all mods").clicked() {
                            self.log_filter.mod_id = None;
                        }
                    }

                    if ui.button("Refresh logs").clicked() {
                        do_refresh = true;
                    }
                    if ui.button("Open log file").clicked() {
                        do_open_raw = true;
                    }
                });
            });

        // A search for a mod's name finds its entries too, although the log only has IDs.
        let needle = self.log_filter.query.trim().to_ascii_lowercase();
        let by_name = (!needle.is_empty()).then(|| {
            let rest = LogFilter {
                query: String::new(),
                ..self.log_filter.clone()
            };
            (needle, rest)
        });
        let matching: Vec<_> = self
            .log_entries
            .iter()
            .filter(|e| {
                self.log_filter.matches(e)
                    || by_name.as_ref().is_some_and(|(needle, rest)| {
                        rest.matches(e)
                            && e.mod_id.as_deref().is_some_and(|id| names.matches(id, needle))
                    })
            })
            .collect();

        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Showing {} of {} recent entries",
                matching.len(),
                self.log_entries.len()
            ))
            .size(12.0)
            .color(p.text_muted),
        );
        ui.add_space(4.0);

        if self.log_entries.is_empty() {
            egui::Frame::new()
                .fill(p.bg_card)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        "Nothing here yet. Play with mods once, and the log appears here.",
                    );
                });
        } else if matching.is_empty() {
            ui.label(RichText::new("No log entries match the current filters.").color(p.text_muted));
        } else {
            egui::Frame::new()
                .fill(p.bg_card)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::page_scroll(ui, "logs_page_scroll", 0.0, |ui| {
                        let mut last_day = None;
                        for entry in matching {
                            let when = entry.timestamp.as_deref().map(dates::day_and_time);
                            let (day, time) = when.map_or((None, None), |(d, t)| (d, Some(t)));
                            if day.is_some() && day != last_day {
                                if let Some(day) = &day {
                                    ui.label(RichText::new(day).strong().color(p.text_secondary));
                                }
                                last_day = day;
                            }
                            ui.horizontal_wrapped(|ui| {
                                let badge_color = match entry.level {
                                    LogLevel::Error => p.coral,
                                    LogLevel::Warn => p.gold,
                                    LogLevel::Info => p.accent_highlight,
                                    LogLevel::Debug => p.text_muted,
                                };
                                ui.colored_label(
                                    badge_color,
                                    RichText::new(entry.level.label()).strong(),
                                );
                                if let Some(time) = time {
                                    ui.label(RichText::new(time).color(p.text_muted));
                                }
                                if let Some(ref code) = entry.code {
                                    ui.colored_label(p.gold, RichText::new(code).monospace());
                                }
                                if let Some(ref mod_id) = entry.mod_id {
                                    if ui
                                        .button(names.of(mod_id))
                                        .on_hover_text(format!(
                                            "Show only entries of this mod ({mod_id})"
                                        ))
                                        .clicked()
                                    {
                                        clicked_mod_id = Some(mod_id.clone());
                                    }
                                }
                                ui.label(&entry.message);
                            });
                        }
                    });
                });
        }

        if let Some(mod_id) = disable_suspect {
            self.request_mod_toggle(mod_id, false);
        }
        if open_bisector {
            self.active_page = ActivePage::Bisector;
            return;
        }
        if let Some(mod_id) = clicked_mod_id {
            self.log_filter.mod_id = Some(mod_id);
        }
        if do_refresh {
            self.refresh_logs();
        }
        if do_open_raw {
            let log_path = log_viewer::resolve_log_file(&mods_dir)
                .unwrap_or_else(|| mods_dir.join("_runtime").join("logs").join("fablex.jsonl"));
            if let Err(err) = self.platform.open_local_path(&log_path) {
                self.push_toast(true, err, None);
            }
        }
        if close {
            self.navigate_to_page(Section::Fix.page());
        }
    }
}
