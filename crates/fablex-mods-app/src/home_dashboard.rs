//! The Home page: the setup checklist until it is done, then a short overview of the mods.

use crate::theme::Weight as _;
use egui::{vec2, RichText, ScrollArea, Sense, Ui};

use crate::app::{ActivePage, ModsApp};
use crate::mod_insights::format_bytes;
use crate::theme::{self, Icon, Palette};

/// Mods listed on Home before "See all mods".
const HOME_MOD_LIMIT: usize = 5;

impl ModsApp {
    /// The title of Home over a view of Albion. In a low window the view is left out.
    fn home_banner(&self, ui: &mut Ui, p: &Palette, title: &str, summary: &str, note: &str) {
        if ui.available_height() < 420.0 || ui.available_width() < 480.0 {
            theme::page_header(ui, p, title, summary, None);
            if !note.is_empty() {
                ui.label(RichText::new(note).color(p.text_secondary));
                ui.add_space(8.0);
            }
            return;
        }
        let (banner, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 148.0), Sense::hover());
        theme::paint_banner(ui, p, banner, self.theme_mode());
        let builder = egui::UiBuilder::new()
            .scope_id(egui::Id::unique("home_banner"))
            .max_rect(banner.shrink2(vec2(22.0, 16.0)))
            .layout(egui::Layout::bottom_up(egui::Align::Min));
        let mut text = ui.new_child(builder);
        text.spacing_mut().item_spacing.y = 2.0;
        if !note.is_empty() {
            text.label(RichText::new(note).size(13.0).color(p.text_secondary));
        }
        text.label(RichText::new(summary).size(13.0).color(p.text_primary));
        text.label(RichText::new(title).size(26.0).semibold().color(p.text_primary));
        ui.add_space(14.0);
    }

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
                let title = if self.in_sample_mode {
                    "Practice library"
                } else {
                    "Your game"
                };
                let note = if self.in_sample_mode {
                    "Try anything here. It is separate from your real game, and nothing is launched."
                } else {
                    ""
                };
                self.home_banner(ui, p, title, &summary, note);
                if !self.setup_complete() {
                    self.render_setup_checklist(ui, p);
                    ui.add_space(12.0);
                }
                if ordered.is_empty() {
                    return;
                }

                let favorites = &self.mod_layout.favorites;
                let any_favorite = ordered.iter().any(|m| favorites.contains(&m.mod_id));
                let shown = if any_favorite { "Favorite mods" } else { "Your mods" };
                ui.horizontal(|ui| {
                    theme::section_title(ui, p, shown);
                    theme::push_right(ui, "see_all_mods", |ui| {
                        see_all = ui.button("See all mods").clicked();
                    });
                });
                ui.add_space(2.0);
                theme::list_group(ui, p, |ui| {
                    for m in ordered
                        .iter()
                        .filter(|m| !any_favorite || favorites.contains(&m.mod_id))
                        .take(HOME_MOD_LIMIT)
                    {
                        let state = if m.player_off { "Off" } else { "On" };
                        let detail = m.description.as_deref().unwrap_or("");
                        let row = theme::list_row(ui, p, Some(Icon::Mods), &m.name, detail, Some(state), true);
                        if row.clicked() {
                            open_mod = Some(m.mod_id.clone());
                        }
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
