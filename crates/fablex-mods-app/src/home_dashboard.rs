//! The Home page: the setup checklist until it is done, then a short overview of the mods.

use egui::{Margin, RichText, ScrollArea, Ui};

use crate::app::{ActivePage, ModsApp};
use crate::mod_insights::format_bytes;
use crate::theme::{self, Palette};

/// Mods listed on Home before "See all mods".
const HOME_MOD_LIMIT: usize = 5;

impl ModsApp {
    pub(crate) fn render_home_dashboard(&mut self, ui: &mut Ui, p: &Palette) {
        let ordered = self.ordered_mod_entries();
        let on = ordered.iter().filter(|m| !m.player_off).count();
        let summary = if ordered.is_empty() {
            "No mods yet.".to_owned()
        } else {
            let mut text = format!(
                "{on} of {} mods on, using {}.",
                ordered.len(),
                format_bytes(self.storage_summary.total_mods_bytes)
            );
            if let Some(name) = self.active_matching_loadout_name() {
                text.push_str(&format!(" Loadout: {name}."));
            } else if !self.loadouts.is_empty() {
                text.push_str(" Changed since your last loadout.");
            }
            text
        };

        let mut open_mod: Option<String> = None;
        let mut see_all = false;
        ScrollArea::vertical()
            .id_salt("home_dashboard_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::page_header(
                    ui,
                    p,
                    if self.in_sample_mode {
                        "Practice library"
                    } else {
                        "Your game"
                    },
                    &summary,
                    None,
                );
                if self.in_sample_mode {
                    ui.label(
                        RichText::new(
                            "Try anything here. It is separate from your real game, and nothing is launched.",
                        )
                        .color(p.text_secondary),
                    );
                    ui.add_space(8.0);
                }
                if !self.setup_complete() {
                    self.render_setup_checklist(ui, p);
                    ui.add_space(12.0);
                }
                if ordered.is_empty() {
                    return;
                }

                let favorites = &self.mod_layout.favorites;
                let any_favorite = ordered.iter().any(|m| favorites.contains(&m.mod_id));
                theme::card_frame(p, false, 10)
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(if any_favorite {
                                "Favourite mods"
                            } else {
                                "Your mods"
                            })
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                        );
                        ui.add_space(4.0);
                        for m in ordered
                            .iter()
                            .filter(|m| !any_favorite || favorites.contains(&m.mod_id))
                            .take(HOME_MOD_LIMIT)
                        {
                            let state = if m.player_off { "Off" } else { "On" };
                            if theme::list_row(
                                ui,
                                p,
                                None,
                                &m.name,
                                m.description.as_deref().unwrap_or(""),
                                Some(state),
                                true,
                            )
                            .clicked()
                            {
                                open_mod = Some(m.mod_id.clone());
                            }
                        }
                        ui.add_space(6.0);
                        if ui.button("See all mods").clicked() {
                            see_all = true;
                        }
                    });
            });

        if let Some(mod_id) = open_mod {
            self.active_page = ActivePage::Mods;
            self.select_mod(mod_id, None);
            self.compact_inspector_open = true;
        }
        if see_all {
            self.navigate_to_page(ActivePage::Mods);
        }
    }
}

pub(crate) fn truncate_one_line(raw: &str, max_chars: usize) -> String {
    let first = raw.lines().next().unwrap_or(raw).trim();
    if first.chars().count() <= max_chars {
        return first.to_owned();
    }
    let clipped: String = first.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", clipped.trim_end())
}
