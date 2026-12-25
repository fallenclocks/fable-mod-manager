//! Right-hand Master-Detail Tabbed Inspector (`Overview`, `Settings`, `Conflicts`, `Files & Logs`)
//! for the currently selected mod in [`crate::app::ModsApp`].

use egui::{vec2, Color32, CornerRadius, Margin, RichText, ScrollArea, Sense, Stroke, Ui};
use fablex_install::{
    enable_with_dependencies, LoadOrderPin, LoadOrderRule,
    ModListEntry,
};

use crate::app::{primary_format_tag, render_program_files, render_state_line, render_trust_badge, ModsApp};
use crate::config_editor::{self, ConfigValue};
use crate::conflicts;
use crate::diff_view;
use crate::history::{self, HistoryKind};
use crate::log_viewer::LogLevel;
use crate::mod_insights::format_bytes;
use crate::theme::{self, Icon, Palette};
use crate::wording::{self, count};
use fablex_sdk::SettingKind;

/// Active tab inside the right-hand Master-Detail Mod Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InspectorTab {
    Overview,
    Settings,
    Conflicts,
    FilesLogs,
}

impl ModsApp {
    pub(crate) fn select_mod(&mut self, mod_id: String, tab: Option<InspectorTab>) {
        let changed = self.selected_mod_id.as_deref() != Some(mod_id.as_str());
        self.selected_mod_id = Some(mod_id);
        if let Some(t) = tab {
            self.inspector_tab = t;
        }
        if changed {
            self.config_search_query.clear();
            self.reload_selected_mod_config();
        }
    }

    /// Forgets every settings change that was not saved.
    pub(crate) fn discard_unsaved_configs(&mut self) {
        self.selected_mod_config = None;
        self.config_dirty = false;
        self.unsaved_configs.clear();
        self.unsaved_settings_changed();
    }

    pub(crate) fn has_unsaved_config(&self, mod_id: &str) -> bool {
        self.unsaved_configs.contains_key(mod_id)
            || (self.config_dirty
                && self
                    .selected_mod_config
                    .as_ref()
                    .is_some_and(|doc| doc.mod_id == mod_id))
    }

    /// Reads the settings of the selected mod. Changes made to another mod's settings wait in
    /// `unsaved_configs` until that mod is chosen again.
    pub(crate) fn reload_selected_mod_config(&mut self) {
        let previous = self.selected_mod_config.take();
        let was_dirty = std::mem::take(&mut self.config_dirty);
        if let Some(doc) = previous.filter(|doc| {
            was_dirty && self.selected_mod_id.as_ref() != Some(&doc.mod_id)
        }) {
            self.unsaved_configs.insert(doc.mod_id.clone(), doc);
        }
        if let Some(doc) = self
            .selected_mod_id
            .as_ref()
            .and_then(|id| self.unsaved_configs.remove(id))
        {
            self.selected_mod_config = Some(doc);
            self.config_dirty = true;
            return;
        }
        let (Some(mods_dir), Some(mod_id)) =
            (self.mods_dir.as_deref(), self.selected_mod_id.as_deref())
        else {
            return;
        };
        let Some(entry) = self
            .report
            .as_ref()
            .and_then(|r| r.mods.iter().find(|m| m.mod_id == mod_id))
        else {
            return;
        };
        if let Ok(Some(doc)) = config_editor::load_mod_config(mods_dir, mod_id, &entry.path) {
            self.selected_mod_config = Some(doc);
        }
    }

    pub(crate) fn render_inspector_panel(&mut self, ui: &mut Ui, p: &Palette) {
        // In a low window the name and the tabs scroll away, so there is room for the rest.
        if ui.available_height() < 440.0 {
            ScrollArea::vertical()
                .id_salt(("whole_inspector", &self.selected_mod_id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // One scroll bar, not a second one inside it.
                    ui.set_max_height(100_000.0);
                    self.inspector_contents(ui, p);
                });
        } else {
            self.inspector_contents(ui, p);
        }
    }

    fn inspector_contents(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(selected_id) = self.selected_mod_id.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(
                        "Choose a mod to see its details.",
                    )
                    .color(p.text_muted),
                );
            });
            return;
        };
        let Some(entry) = self
            .report
            .as_ref()
            .and_then(|r| r.mods.iter().find(|m| m.mod_id == selected_id))
            .cloned()
        else {
            ui.weak("Selected mod is no longer installed.");
            return;
        };

        let conflict_count = self
            .conflict_report
            .per_mod
            .get(&selected_id)
            .map_or(0, |s| s.conflicts.len());
        let is_fav = self.mod_layout.favorites.contains(&selected_id);
        let tags_owned = self
            .mod_formats
            .get(&selected_id)
            .cloned()
            .unwrap_or_default();
        let primary_tag = primary_format_tag(&tags_owned);
        let mut fav_clicked = false;
        let mut toggle_enabled_clicked = false;

        // Elevated Apple HIG Inspector Hero Header
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (emblem_rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            theme::draw_mod_emblem(
                ui.painter(),
                emblem_rect,
                p,
                primary_tag,
                !entry.player_off,
            );
            ui.add_space(4.0);
            ui.vertical(|ui| {
                // The star goes first, so that a long name wraps beside it.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if theme::quiet_icon_button(
                            ui,
                            p,
                            if is_fav { Icon::StarFilled } else { Icon::Star },
                            28.0,
                            "Favorite",
                            if is_fav {
                                "Remove from favorites"
                            } else {
                                "Add to favorites"
                            },
                            is_fav,
                            false,
                            true,
                            true,
                        )
                        .clicked()
                        {
                            fav_clicked = true;
                        }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&entry.name)
                                    .size(17.5)
                                    .strong()
                                    .color(p.text_primary),
                            )
                            .wrap(),
                        );
                    });
                });
                let mut meta_parts: Vec<String> = Vec::new();
                if let Some(ref author) = entry.author {
                    if !author.trim().is_empty() {
                        meta_parts.push(author.clone());
                    }
                }
                if !entry.version.is_empty() {
                    meta_parts.push(format!("v{}", entry.version));
                }
                meta_parts.push(entry.mod_id.clone());
                ui.label(
                    RichText::new(meta_parts.join("  ·  "))
                        .size(12.0)
                        .color(p.text_muted),
                );
            });
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let (status_lbl, status_fg, status_bg) = if entry.player_off {
                ("○ Off", p.text_secondary, p.bg_input)
            } else {
                ("● On", p.accent_highlight, p.accent_soft)
            };
            if ui
                .add(
                    egui::Button::new(RichText::new(status_lbl).size(12.0).strong().color(status_fg))
                        .fill(status_bg)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(11)),
                )
                .on_hover_text("Click to switch this mod on or off")
                .clicked()
            {
                toggle_enabled_clicked = true;
            }
            render_trust_badge(ui, p, entry.trust_level);
        });

        if fav_clicked {
            self.toggle_favorite(&selected_id);
        }
        if toggle_enabled_clicked {
            self.request_mod_toggle(selected_id.clone(), entry.player_off);
        }
        ui.add_space(8.0);

        // macOS-style Segmented Control Tab Bar
        egui::Frame::new()
            .fill(p.bg_input)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::same(3))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.spacing_mut().button_padding = egui::vec2(7.0, 4.0);
                ui.horizontal(|ui| {
                    let tabs: [(InspectorTab, String); 4] = [
                        (InspectorTab::Overview, "Overview".to_owned()),
                        (InspectorTab::Settings, "Mod settings".to_owned()),
                        (
                            InspectorTab::Conflicts,
                            if conflict_count > 0 {
                                format!("Conflicts ({conflict_count})")
                            } else {
                                "Conflicts".to_owned()
                            },
                        ),
                        (InspectorTab::FilesLogs, "Files and logs".to_owned()),
                    ];
                    for (tab, label) in tabs {
                        let active = self.inspector_tab == tab;
                        let fill = if active {
                            if p.is_dark {
                                p.bg_card_hover
                            } else {
                                p.bg_card
                            }
                        } else {
                            Color32::TRANSPARENT
                        };
                        let stroke = if active {
                            Stroke::new(1.0, p.border_subtle)
                        } else {
                            Stroke::NONE
                        };
                        let text_col = if active {
                            p.text_primary
                        } else {
                            p.text_secondary
                        };
                        let btn = egui::Button::new(
                            RichText::new(label).size(12.0).strong().color(text_col),
                        )
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(7));
                        if ui.add(btn).clicked() {
                            self.inspector_tab = tab;
                            if tab == InspectorTab::Settings
                                && self
                                    .selected_mod_config
                                    .as_ref()
                                    .is_none_or(|c| c.mod_id != selected_id)
                            {
                                self.reload_selected_mod_config();
                            } else if tab == InspectorTab::FilesLogs {
                                self.refresh_logs();
                            }
                        }
                    }
                });
            });

        ui.add_space(8.0);

        match self.inspector_tab {
            InspectorTab::Overview => self.render_inspector_overview(ui, p, &entry),
            InspectorTab::Settings => self.render_inspector_settings(ui, p, &entry),
            InspectorTab::Conflicts => self.render_inspector_conflicts(ui, p, &entry),
            InspectorTab::FilesLogs => self.render_inspector_files_logs(ui, p, &entry),
        }
    }

    fn render_inspector_overview(&mut self, ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
        let mut enable_deps_clicked = false;
        let mut open_folder_clicked = false;
        let mut jump_to_logs = false;
        let mut jump_to_mod: Option<String> = None;
        let mut auto_sort_clicked = false;
        let mut category_change: Option<Option<String>> = None;
        let mut note_updated: Option<String> = None;
        let mut pin_change: Option<Option<LoadOrderPin>> = None;
        let mut add_after_rule: Option<String> = None;
        let mut remove_after_rule: Option<String> = None;
        let mut link_action = None;

        let deps = self.dependency_status(&entry.mod_id);
        let requires_list = self
            .dependency_graph
            .requires
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();
        let required_by_list = self
            .dependency_graph
            .required_by
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();
        let late_deps = self
            .out_of_order_mods
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();
        let disk_bytes = self
            .storage_summary
            .per_mod_bytes
            .get(&entry.mod_id)
            .copied();
        let installed_ids: std::collections::BTreeSet<String> = self
            .report
            .as_ref()
            .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
            .unwrap_or_default();

        let format_summary: Option<String> = self
            .mod_formats
            .get(&entry.mod_id)
            .filter(|tags| !tags.is_empty())
            .map(|tags| {
                tags.iter()
                    .map(|t| t.label())
                    .collect::<Vec<_>>()
                    .join(" · ")
            });
        let mut note_text = self
            .mod_layout
            .notes
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();

        tab_scroll(ui, ("inspector_overview", entry.mod_id.as_str()), 0.0, |ui| {
                // Status & metadata card
                theme::card_frame(p, false, 11)
                    .inner_margin(Margin::same(13))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if entry.state != fablex_install::ModLoadState::On {
                            render_state_line(ui, p, entry);
                            if entry.description.is_some() {
                                ui.add_space(6.0);
                            }
                        }
                        if let Some(ref desc) = entry.description {
                            ui.label(RichText::new(desc).color(p.text_primary));
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                        }
                        if let Some(ref author) = entry.author {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Author").size(12.0).color(p.text_muted));
                                ui.label(
                                    RichText::new(author).size(12.5).color(p.text_secondary),
                                );
                            });
                        }
                        if let Some(ref fmt_line) = format_summary {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Format").size(12.0).color(p.text_muted));
                                ui.label(
                                    RichText::new(fmt_line)
                                        .size(12.0)
                                        .strong()
                                        .color(p.accent_highlight),
                                );
                            });
                        }
                        render_program_files(ui, p, &entry.program_files);
                        if let Some(bytes) = disk_bytes {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Size").size(12.0).color(p.text_muted));
                                ui.label(
                                    RichText::new(format_bytes(bytes))
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                            });
                        }
                        if let Some(ref marker) = entry.install_marker {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Source").size(12.0).color(p.text_muted));
                                ui.label(
                                    RichText::new(&marker.archive_name)
                                        .size(12.5)
                                        .color(p.text_secondary),
                                );
                            });
                        } else {
                            ui.add_space(2.0);
                            egui::Frame::new()
                                .fill(p.gold_soft)
                                .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.35)))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(
                                            "Installed outside this app. You can switch it on or off here. To remove it, use the program or folder it came from.",
                                        )
                                        .size(12.0)
                                        .color(p.gold),
                                    );
                                });
                        }
                    });

                link_action = self.source_links.render_inspector_card(ui, p, entry);

                // Out-of-order dependency warning (BG3MM / LOOT style)
                if !late_deps.is_empty() {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.colored_label(
                                p.gold,
                                RichText::new(format!(
                                    "Wrong order: this loads before {}, which it needs",
                                    late_deps.join(", ")
                                ))
                                .strong(),
                            );
                            ui.add_space(4.0);
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Fix load order")
                                            .strong()
                                            .color(p.on_accent),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                auto_sort_clicked = true;
                            }
                        });
                }

                // Dependency relationships card (Requires / Required by with clickable jump chips)
                if !requires_list.is_empty() || !required_by_list.is_empty() {
                    ui.add_space(8.0);
                    theme::card_frame(p, false, 11)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Needed mods")
                                    .size(12.0)
                                    .strong()
                                    .color(p.text_secondary),
                            );
                            if !requires_list.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("Needs:").size(12.0).color(p.text_muted),
                                    );
                                    for dep_id in &requires_list {
                                        let installed = installed_ids.contains(dep_id);
                                        if installed {
                                            if ui
                                                .button(dep_id)
                                                .on_hover_text("Show this mod")
                                                .clicked()
                                            {
                                                jump_to_mod = Some(dep_id.clone());
                                            }
                                        } else {
                                            theme::badge_pill(
                                                ui,
                                                &format!("{dep_id} (missing)"),
                                                p.coral,
                                                p.coral_soft,
                                            );
                                        }
                                    }
                                });
                            }
                            if !required_by_list.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("Needed by:")
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    for child_id in &required_by_list {
                                        if ui
                                            .button(child_id)
                                            .on_hover_text("Show this mod")
                                            .clicked()
                                        {
                                            jump_to_mod = Some(child_id.clone());
                                        }
                                    }
                                });
                            }
                        });
                }

                // Personal Notes card (persisted in fmm_layout.json)
                ui.add_space(8.0);
                theme::card_frame(p, false, 11)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let lbl = ui.label(
                            RichText::new("Mod notes")
                                .size(12.0)
                                .strong()
                                .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                        let resp = ui
                            .add(
                                egui::TextEdit::multiline(&mut note_text)
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Your own notes"),
                            )
                            .labelled_by(lbl.id);
                        if resp.changed() {
                            note_updated = Some(note_text.clone());
                        }
                    });

                // Load-Order Pinning & Custom Ordering Rules card (honored by Auto-Sort)
                let cur_pin = self.mod_layout.pinned_positions.get(&entry.mod_id).copied();
                let my_rules: Vec<String> = self
                    .mod_layout
                    .after_rules
                    .iter()
                    .filter(|r| r.mod_id == entry.mod_id)
                    .map(|r| r.after_mod_id.clone())
                    .collect();
                let other_mods: Vec<String> = installed_ids
                    .iter()
                    .filter(|id| *id != &entry.mod_id && !my_rules.contains(*id))
                    .cloned()
                    .collect();
                ui.add_space(8.0);
                theme::card_frame(p, false, 11)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Load order rules")
                                .size(12.0)
                                .strong()
                                .color(p.text_secondary),
                        );
                        ui.add_space(5.0);
                        ui.horizontal_wrapped(|ui| {
                            for (pin_opt, label) in [
                                (Some(LoadOrderPin::Top), "Always first"),
                                (Some(LoadOrderPin::Bottom), "Always last"),
                                (None, "Automatic"),
                            ] {
                                let active = cur_pin == pin_opt;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label)
                                                .size(12.0)
                                                .strong()
                                                .color(if active {
                                                    p.accent_highlight
                                                } else {
                                                    p.text_secondary
                                                }),
                                        )
                                        .fill(if active {
                                            p.accent_soft
                                        } else {
                                            p.bg_input
                                        })
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                                {
                                    pin_change = Some(pin_opt);
                                }
                            }
                        });
                        if !other_mods.is_empty() {
                            ui.add_space(5.0);
                            ui.menu_button("Load after… ▾", |ui| {
                                for target in &other_mods {
                                    if ui.button(format!("Load after {target}")).clicked() {
                                        add_after_rule = Some(target.clone());
                                        ui.close();
                                    }
                                }
                            });
                        }
                        if !my_rules.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for after_id in &my_rules {
                                    if ui
                                        .button(format!("After {after_id} ×"))
                                        .on_hover_text("Remove this rule")
                                        .clicked()
                                    {
                                        remove_after_rule = Some(after_id.clone());
                                    }
                                }
                            });
                        }
                    });

                // Category assignment dropdown when separators are configured
                if !self.mod_layout.separators.is_empty() {
                    ui.add_space(8.0);
                    let current_cat = self.mod_layout.mod_categories.get(&entry.mod_id).cloned();
                    let current_title = current_cat
                        .as_deref()
                        .and_then(|id| {
                            self.mod_layout
                                .separators
                                .iter()
                                .find(|s| s.id == id)
                                .map(|s| s.title.as_str())
                        })
                        .unwrap_or("No category");

                    egui::ComboBox::from_label("Category")
                        .selected_text(current_title)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(current_cat.is_none(), "No category")
                                .clicked()
                            {
                                category_change = Some(None);
                            }
                            for sep in &self.mod_layout.separators {
                                if ui
                                    .selectable_label(
                                        current_cat.as_deref() == Some(sep.id.as_str()),
                                        &sep.title,
                                    )
                                    .clicked()
                                {
                                    category_change = Some(Some(sep.id.clone()));
                                }
                            }
                        });
                }

                // Dependencies card with one-click resolution
                if !deps.is_satisfied() {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.5)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Needed mods")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(4.0);
                            if !deps.disabled_deps.is_empty() {
                                ui.colored_label(
                                    p.gold,
                                    format!("Switched off: {}", deps.disabled_deps.join(", ")),
                                );
                                ui.add_space(4.0);
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!(
                                                "Switch on needed mods ({})",
                                                deps.disabled_deps.len()
                                            ))
                                            .strong()
                                            .color(p.on_accent),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    enable_deps_clicked = true;
                                }
                            }
                            if !deps.missing_deps.is_empty() {
                                ui.colored_label(
                                    p.coral,
                                    format!("Not installed: {}", deps.missing_deps.join(", ")),
                                );
                            }
                        });
                }

                // Diagnostics
                if !entry.diagnostics.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Problems")
                            .size(12.5)
                            .strong()
                            .color(p.text_secondary),
                    );
                    ui.add_space(4.0);
                    for d in &entry.diagnostics {
                        let said =
                            wording::problem(&d.code, &d.summary, &d.detail, &|id| self.mod_name(id));
                        let color = match d.severity.as_str() {
                            "error" => p.coral,
                            "warning" => p.gold,
                            _ => p.accent_highlight,
                        };
                        egui::Frame::new()
                            .fill(p.bg_card)
                            .stroke(Stroke::new(1.0, color.linear_multiply(0.45)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.colored_label(
                                    color,
                                    RichText::new(&said.text).strong(),
                                );
                                if !said.fix.is_empty() {
                                    ui.label(&said.fix);
                                }
                                // The check's own words, which a mod author can search for.
                                egui::CollapsingHeader::new("For the mod's author")
                                    .id_salt((&d.code, &d.summary))
                                    .show(ui, |ui| {
                                        for line in [&d.code, &d.summary, &d.how_to_fix] {
                                            ui.label(
                                                RichText::new(line).size(12.0).color(p.text_muted),
                                            );
                                        }
                                    });
                            });
                        ui.add_space(4.0);
                    }
                }

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Open mod folder").clicked() {
                        open_folder_clicked = true;
                    }
                    if ui.button("Show logs of this mod").clicked() {
                        jump_to_logs = true;
                    }
                });
            });

        if let Some(action) = link_action {
            self.apply_inspector_link_action(ui.ctx(), entry, action);
        }
        if auto_sort_clicked {
            self.auto_sort_load_order();
        }
        if let Some(target_id) = jump_to_mod {
            self.select_mod(target_id, Some(InspectorTab::Overview));
        }

        if let Some(updated) = note_updated {
            if updated.trim().is_empty() {
                self.mod_layout.notes.remove(&entry.mod_id);
            } else {
                self.mod_layout.notes.insert(entry.mod_id.clone(), updated);
            }
            self.save_mod_layout();
        }

        if let Some(new_cat) = category_change {
            match new_cat {
                Some(cat_id) => {
                    self.mod_layout
                        .mod_categories
                        .insert(entry.mod_id.clone(), cat_id);
                }
                None => {
                    self.mod_layout.mod_categories.remove(&entry.mod_id);
                }
            }
            self.save_mod_layout();
        }

        if let Some(new_pin) = pin_change {
            match new_pin {
                Some(pin) => {
                    self.mod_layout
                        .pinned_positions
                        .insert(entry.mod_id.clone(), pin);
                }
                None => {
                    self.mod_layout.pinned_positions.remove(&entry.mod_id);
                }
            }
            self.save_mod_layout();
        }
        if let Some(after_id) = add_after_rule {
            let exists = self
                .mod_layout
                .after_rules
                .iter()
                .any(|r| r.mod_id == entry.mod_id && r.after_mod_id == after_id);
            if !exists {
                self.mod_layout.after_rules.push(LoadOrderRule {
                    mod_id: entry.mod_id.clone(),
                    after_mod_id: after_id,
                });
                self.save_mod_layout();
            }
        }
        if let Some(after_id) = remove_after_rule {
            self.mod_layout
                .after_rules
                .retain(|r| !(r.mod_id == entry.mod_id && r.after_mod_id == after_id));
            self.save_mod_layout();
        }

        if enable_deps_clicked {
            if let Some(ref mods_dir) = self.mods_dir {
                match enable_with_dependencies(mods_dir, &entry.mod_id) {
                    Ok(enabled) => {
                        self.push_toast(
                            false,
                            format!(
                                "Switched on: {}. Applies the next time you start the game.",
                                enabled.join(", ")
                            ),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Err(err) => {
                        self.push_toast(true, err.to_string(), None);
                    }
                }
            }
        }

        if open_folder_clicked {
            if let Err(err) = self.platform.open_local_path(&entry.path) {
                self.push_toast(true, err, None);
            }
        }

        if jump_to_logs {
            self.inspector_tab = InspectorTab::FilesLogs;
            self.refresh_logs();
        }
    }

    fn render_inspector_settings(&mut self, ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
        if self
            .selected_mod_config
            .as_ref()
            .is_none_or(|c| c.mod_id != entry.mod_id)
        {
            self.reload_selected_mod_config();
        }

        let Some(ref mut doc) = self.selected_mod_config else {
            theme::card_frame(p, false, 11)
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("No settings")
                            .strong()
                            .color(p.text_secondary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "This mod has no settings to change here.",
                        )
                        .size(12.5)
                        .color(p.text_muted),
                    );
                });
            return;
        };

        let mut do_save = false;
        let mut do_reset_all = false;
        let mut do_discard = false;
        let mut open_override = false;
        let mut any_changed = false;

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Changes apply the next time you start the game.")
                    .size(12.0)
                    .color(p.text_muted),
            );
            if self.config_dirty {
                theme::next_row_unless_room(ui, "Unsaved changes");
                theme::badge_pill(ui, "Unsaved changes", p.gold, p.gold_soft);
            }
        });

        let show_search = doc.fields.len() >= 5;
        if show_search {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.config_search_query)
                        .desired_width((ui.available_width() - 48.0).max(120.0))
                        .hint_text("Filter settings…"),
                );
                if !self.config_search_query.is_empty() && ui.button("Clear").clicked() {
                    self.config_search_query.clear();
                }
            });
        }
        ui.add_space(6.0);

        let needle = self.config_search_query.trim().to_ascii_lowercase();
        let total_fields = doc.fields.len();
        // The buttons below take two rows in the narrow panel.
        let buttons_height = if ui.available_width() < 460.0 { 90.0 } else { 48.0 };

        // Partition indices into contiguous section groups for Apple Settings-style grouped lists
        let mut groups: Vec<(Option<String>, Vec<usize>)> = Vec::new();
        for (idx, field) in doc.fields.iter().enumerate() {
            if !needle.is_empty() {
                let qk = format!("{} {}", field.qualified_key(), field.display_label())
                    .to_ascii_lowercase();
                let desc_match = field
                    .description
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(&needle));
                if !qk.contains(&needle) && !desc_match {
                    continue;
                }
            }
            if let Some(last) = groups.last_mut() {
                if last.0 == field.section {
                    last.1.push(idx);
                    continue;
                }
            }
            groups.push((field.section.clone(), vec![idx]));
        }

        tab_scroll(ui, ("inspector_settings", entry.mod_id.as_str()), buttons_height, |ui| {
                if groups.is_empty() && total_fields > 0 {
                    ui.label(
                        RichText::new("No settings match your filter.")
                            .size(12.5)
                            .color(p.text_muted),
                    );
                }
                for (sec_opt, indices) in groups {
                    if let Some(ref sec) = sec_opt {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(config_editor::readable_key(sec))
                                .strong()
                                .color(p.text_secondary),
                        );
                        ui.add_space(4.0);
                    }

                    theme::card_frame(p, false, 11)
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (row_pos, field_idx) in indices.iter().enumerate() {
                                if row_pos > 0 {
                                    ui.add_space(5.0);
                                    let (div_r, _) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 1.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(div_r, 0.0, p.border_subtle);
                                    ui.add_space(5.0);
                                }
                                let field = &mut doc.fields[*field_idx];
                                let overridden = field.is_overridden();
                                let label = field.display_label();
                                // The name in the settings file, for guides that mention it.
                                let raw = format!("Called {} in the settings file", field.qualified_key());
                                let kind = field.kind.clone();
                                ui.horizontal_wrapped(|ui| {
                                    if overridden {
                                        let (dot, _) =
                                            ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                                        ui.painter().circle_filled(dot.center(), 3.0, p.accent);
                                    }
                                    match &mut field.current_value {
                                        ConfigValue::Bool(b) => {
                                            if theme::labeled_pill_toggle(ui, p, b, &label)
                                                .on_hover_text(&raw)
                                                .changed()
                                            {
                                                any_changed = true;
                                            }
                                        }
                                        ConfigValue::Int(n) => {
                                            let lbl = ui.label(RichText::new(&label).strong()).on_hover_text(&raw);
                                            let (range, step) = match kind {
                                                Some(SettingKind::Int { min, max, step }) => {
                                                    (min..=max, step.max(1))
                                                }
                                                _ => (i64::MIN..=i64::MAX, 1),
                                            };
                                            if number_box(ui, p, n, range, step, 0.1, &label, lbl.id) {
                                                any_changed = true;
                                            }
                                        }
                                        ConfigValue::Float(f) => {
                                            let lbl = ui.label(RichText::new(&label).strong()).on_hover_text(&raw);
                                            let (range, step) = match kind {
                                                Some(SettingKind::Float { min, max, step }) => {
                                                    (min..=max, step.filter(|s| *s > 0.0))
                                                }
                                                _ => (f64::MIN..=f64::MAX, None),
                                            };
                                            let step = step.unwrap_or(0.1);
                                            if number_box(ui, p, f, range, step, step / 5.0, &label, lbl.id) {
                                                any_changed = true;
                                            }
                                        }
                                        ConfigValue::Text(s) => {
                                            let lbl = ui.label(RichText::new(&label).strong()).on_hover_text(&raw);
                                            if let Some(SettingKind::Enum { options }) = &kind {
                                                let shown = options
                                                    .iter()
                                                    .find(|o| o.value == *s)
                                                    .map_or(s.as_str(), |o| o.label.as_str())
                                                    .to_owned();
                                                let picker = egui::ComboBox::from_id_salt(&raw)
                                                    .selected_text(shown)
                                                    .show_ui(ui, |ui| {
                                                        for o in options {
                                                            any_changed |= ui
                                                                .selectable_value(
                                                                    s,
                                                                    o.value.clone(),
                                                                    &o.label,
                                                                )
                                                                .changed();
                                                        }
                                                    });
                                                picker.response.labelled_by(lbl.id);
                                            } else if ui
                                                .add(
                                                    egui::TextEdit::singleline(s)
                                                        .desired_width(155.0),
                                                )
                                                .labelled_by(lbl.id)
                                                .changed()
                                            {
                                                any_changed = true;
                                            }
                                        }
                                    }
                                    let default = match &field.default_value {
                                        ConfigValue::Bool(true) => "on".to_owned(),
                                        ConfigValue::Bool(false) => "off".to_owned(),
                                        ConfigValue::Int(n) => n.to_string(),
                                        ConfigValue::Float(f) => f.to_string(),
                                        ConfigValue::Text(text) => format!("\"{text}\""),
                                    };
                                    let reset = overridden.then(|| {
                                        let button = ui.button("Reset");
                                        let name = format!("Reset {label}");
                                        button.widget_info(|| {
                                            egui::WidgetInfo::labeled(egui::Role::Button, true, &name)
                                        });
                                        button.on_hover_text(format!("The mod comes with {default}"))
                                    });
                                    if reset.is_some_and(|r| r.clicked()) {
                                        field.current_value = field.default_value.clone();
                                        any_changed = true;
                                    }
                                });
                                if let Some(ref desc) = field.description {
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(desc).size(12.0).color(p.text_muted));
                                }
                            }
                        });
                    ui.add_space(8.0);
                }
            });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("Save settings").strong().color(p.on_accent))
                        .fill(p.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                )
                .clicked()
            {
                do_save = true;
            }
            if self.config_dirty && ui.button("Discard changes").clicked() {
                do_discard = true;
            }
            if ui
                .add_enabled(
                    doc.has_overrides(),
                    egui::Button::new("Reset all to defaults"),
                )
                .clicked()
            {
                do_reset_all = true;
            }
            if doc.override_path.is_file() && ui
                    .button("Open settings file")
                    .on_hover_text(format!("_config/{}.toml", doc.mod_id))
                    .clicked() {
                open_override = true;
            }
        });

        if any_changed {
            self.config_dirty = true;
            self.unsaved_settings_changed();
        }
        if do_discard {
            self.config_dirty = false;
            self.settle_unsaved_settings(&entry.mod_id);
            self.reload_selected_mod_config();
        }
        if do_reset_all {
            if let Some(ref mut doc) = self.selected_mod_config {
                doc.reset_all_to_defaults();
                self.config_dirty = true;
                self.unsaved_settings_changed();
            }
        }
        if do_save {
            if let Some(ref mut doc) = self.selected_mod_config {
                match config_editor::save_mod_config(doc) {
                    Ok(()) => {
                        doc.mark_saved();
                        self.config_dirty = false;
                        if let Some(ref mods_dir) = self.mods_dir {
                            history::record_event(
                                mods_dir,
                                HistoryKind::ConfigSave,
                                format!("Saved settings for {}", entry.name),
                            );
                        }
                        let msg = format!(
                            "Settings for {} saved. They apply the next time you start the game.",
                            entry.name
                        );
                        let saved_id = doc.mod_id.clone();
                        self.push_toast(false, msg, None);
                        self.settle_unsaved_settings(&saved_id);
                        self.refresh_mod_settings(&saved_id);
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not save settings: {err}"), None);
                    }
                }
            }
        }
        if open_override {
            if let Some(ref doc) = self.selected_mod_config {
                if let Err(err) = self.platform.open_local_path(&doc.override_path) {
                    self.push_toast(true, err, None);
                }
            }
        }
    }

    fn render_inspector_conflicts(&mut self, ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
        let summary = self
            .conflict_report
            .per_mod
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();

        let game_running = self.is_game_running();
        let mut hide_rel: Option<String> = None;
        let mut restore_rel: Option<String> = None;
        let mut move_after_winner: Option<String> = None;
        let mut compare_req: Option<(String, String, String)> = None;

        tab_scroll(ui, ("inspector_conflicts", entry.mod_id.as_str()), 0.0, |ui| {
                if summary.conflicts.is_empty() {
                    theme::card_frame(p, false, 11)
                        .inner_margin(Margin::same(13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.colored_label(
                                p.accent_highlight,
                                "No other active mod changes the same files.",
                            );
                        });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if !summary.overrides_mods.is_empty() {
                            theme::badge_pill(
                                ui,
                                &format!("Overrides {}", count(summary.overrides_mods.len(), "mod", "mods")),
                                p.accent_highlight,
                                p.accent_soft,
                            );
                        }
                        if !summary.overridden_by_mods.is_empty() {
                            theme::badge_pill(
                                ui,
                                &format!(
                                    "Overridden by {}",
                                    count(summary.overridden_by_mods.len(), "mod", "mods")
                                ),
                                p.gold,
                                p.gold_soft,
                            );
                        }
                    });
                    ui.add_space(6.0);

                    for c in &summary.conflicts {
                        let is_winner = c.winner == entry.mod_id;
                        theme::card_frame(p, false, 11)
                            .stroke(Stroke::new(
                                1.0,
                                if is_winner {
                                    p.accent.linear_multiply(0.5)
                                } else {
                                    p.gold.linear_multiply(0.5)
                                },
                            ))
                            .inner_margin(Margin::same(11))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(&c.rel_path)
                                        .monospace()
                                        .color(p.text_primary),
                                );
                                if is_winner {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!("In use: {} (this mod)", c.winner),
                                    );
                                } else {
                                    ui.colored_label(
                                        p.gold,
                                        format!("Replaced by {}", c.winner),
                                    );
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "Load order: {}",
                                        c.participants.join(" -> ")
                                    ))
                                    .size(12.0)
                                    .color(p.text_muted),
                                );
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .add_enabled(
                                            !game_running,
                                            egui::Button::new(format!("Ignore {}", c.rel_path)),
                                        )
                                        .on_hover_text(
                                            "Renames the file so the game skips it. Nothing is deleted.",
                                        )
                                        .clicked()
                                    {
                                        hide_rel = Some(c.rel_path.clone());
                                    }
                                    if !is_winner
                                        && ui
                                            .add(
                                                egui::Button::new(format!(
                                                    "Use this mod instead of {}",
                                                    c.winner
                                                )),
                                            )
                                            .on_hover_text(
                                                "Moves this mod later in the load order",
                                            )
                                            .clicked()
                                    {
                                        move_after_winner = Some(c.winner.clone());
                                    }
                                    if let Some(other_id) =
                                        c.participants.iter().find(|id| **id != entry.mod_id)
                                    {
                                        let (left_id, right_id) = if is_winner {
                                            (other_id.clone(), entry.mod_id.clone())
                                        } else {
                                            (entry.mod_id.clone(), c.winner.clone())
                                        };
                                        if ui
                                            .button(format!("Compare {}", c.rel_path))
                                            .on_hover_text("See the two files line by line")
                                            .clicked()
                                        {
                                            compare_req =
                                                Some((c.rel_path.clone(), left_id, right_id));
                                        }
                                    }
                                });
                            });
                        ui.add_space(5.0);
                    }
                }

                let hidden_files: Vec<_> = summary.files.iter().filter(|f| f.hidden).collect();
                if !hidden_files.is_empty() {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("Ignored files ({})", hidden_files.len()))
                            .strong()
                            .color(p.text_secondary),
                    );
                    for f in hidden_files {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&f.rel_path).monospace().color(p.text_muted));
                            if ui
                                .add_enabled(
                                    !game_running,
                                    egui::Button::new(format!("Restore {}", f.rel_path)),
                                )
                                .clicked()
                            {
                                restore_rel = Some(f.rel_path.clone());
                            }
                        });
                    }
                }
            });

        if let Some(rel) = hide_rel {
            match conflicts::hide_mod_file(&entry.path, &rel) {
                Ok(_) => {
                    self.push_toast(
                        false,
                        format!("The file '{rel}' in {} is now ignored.", entry.mod_id),
                        None,
                    );
                    self.refresh_mod_files(&entry.mod_id);
                }
                Err(err) => {
                    self.push_toast(true, format!("Could not ignore the file: {err}"), None);
                }
            }
        }
        if let Some(rel) = restore_rel {
            match conflicts::restore_mod_file(&entry.path, &rel) {
                Ok(_) => {
                    self.push_toast(
                        false,
                        format!("Restored '{rel}' in {}.", entry.mod_id),
                        None,
                    );
                    self.refresh_mod_files(&entry.mod_id);
                }
                Err(err) => {
                    self.push_toast(true, format!("Could not restore file: {err}"), None);
                }
            }
        }
        if let Some(winner) = move_after_winner {
            self.move_mod_after(&entry.mod_id, &winner);
        }
        if let Some((rel_path, left_id, right_id)) = compare_req {
            self.open_conflict_diff(&rel_path, &left_id, &right_id);
        }
    }

    fn render_inspector_files_logs(&mut self, ui: &mut Ui, p: &Palette, entry: &ModListEntry) {
        let files = self
            .conflict_report
            .per_mod
            .get(&entry.mod_id)
            .map(|s| s.files.clone())
            .unwrap_or_default();

        let mod_logs: Vec<_> = self
            .log_entries
            .iter()
            .filter(|e| e.mod_id.as_deref() == Some(entry.mod_id.as_str()))
            .cloned()
            .collect();

        let mut do_refresh_logs = false;
        let mut preview_rel: Option<String> = None;
        tab_scroll(ui, ("inspector_files_logs", entry.mod_id.as_str()), 0.0, |ui| {
                theme::card_frame(p, false, 11)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("Mod files ({})", files.len()))
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(4.0);
                        if files.is_empty() {
                            ui.label(
                                RichText::new("This mod has no other files.")
                                    .color(p.text_muted),
                            );
                        } else {
                            for f in files.iter().take(60) {
                                ui.horizontal_wrapped(|ui| {
                                    let tag = if f.hidden { " [hidden]" } else { "" };
                                    ui.label(
                                        RichText::new(format!("{}{tag}", f.rel_path))
                                            .size(12.0)
                                            .monospace()
                                            .color(if f.hidden {
                                                p.text_muted
                                            } else {
                                                p.text_primary
                                            }),
                                    );
                                    ui.label(
                                        RichText::new(format_bytes(f.size_bytes))
                                            .size(12.0)
                                            .color(p.text_muted),
                                    );
                                    if !f.hidden
                                        && diff_view::is_previewable_text_ext(&f.rel_path)
                                        && ui
                                            .button(format!("Preview {}", f.rel_path))
                                            .on_hover_text("Open read-only file preview")
                                            .clicked()
                                    {
                                        preview_rel = Some(f.rel_path.clone());
                                    }
                                });
                            }
                            if files.len() > 60 {
                                ui.label(
                                    RichText::new(format!(
                                        "… and {}",
                                        count(files.len() - 60, "more file", "more files")
                                    ))
                                    .color(p.text_muted),
                                );
                            }
                        }
                    });

                ui.add_space(8.0);
                theme::card_frame(p, false, 11)
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("Recent logs ({})", mod_logs.len()))
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if ui.button("Refresh mod logs").clicked() {
                                do_refresh_logs = true;
                            }
                        });
                        ui.add_space(4.0);
                        if mod_logs.is_empty() {
                            ui.label(
                                RichText::new(
                                    "The game log does not mention this mod.",
                                )
                                .size(12.0)
                                .color(p.text_muted),
                            );
                        } else {
                            for log in mod_logs.iter().rev().take(25) {
                                let color = match log.level {
                                    LogLevel::Error => p.coral,
                                    LogLevel::Warn => p.gold,
                                    LogLevel::Info => p.accent_highlight,
                                    LogLevel::Debug => p.text_muted,
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        color,
                                        RichText::new(format!("[{}]", log.level.label()))
                                            .size(12.0)
                                            .monospace(),
                                    );
                                    ui.label(RichText::new(&log.message).size(12.5));
                                });
                            }
                        }
                    });
            });
        if do_refresh_logs {
            self.refresh_logs();
        }
        if let Some(rel) = preview_rel {
            let full = entry.path.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            match diff_view::read_text_preview(&entry.mod_id, &rel, &full) {
                Ok(prev) => self.active_file_preview = Some(prev),
                Err(err) => self.push_toast(true, err, None),
            }
        }
    }
}

/// A number to type in, with buttons for one step less or more. Returns whether it changed.
/// A value outside the mod's own limits is kept until the player changes it.
#[allow(clippy::too_many_arguments)]
fn number_box<N: egui::emath::Numeric>(
    ui: &mut Ui,
    p: &Palette,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    step: N,
    drag_speed: f64,
    label: &str,
    label_id: egui::Id,
) -> bool {
    let before = value.to_f64();
    let (min, max) = (range.start().to_f64(), range.end().to_f64());
    let limited = min > i64::MIN as f64 && max < i64::MAX as f64;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let mut stepped = None;
        let mut step_button = |ui: &mut Ui, sign: &str, name: &str, by: f64| {
            let next = (before + by).clamp(min, max);
            // Whole steps, so 0.1 + 0.2 does not become 0.30000000000000004.
            let next = (next * 1e6).round() / 1e6;
            let useful = if by < 0.0 { before > min } else { before < max };
            let button = ui.add_enabled(useful, egui::Button::new(sign).min_size(vec2(26.0, 0.0)));
            let name = format!("{name} {label}");
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, useful, &name));
            if button.clicked() {
                stepped = Some(if N::INTEGRAL { before + by } else { next });
            }
        };
        step_button(ui, "−", "Less", -step.to_f64());
        ui.scope(|ui| {
            // Looks like the other fields to type in, not like a button.
            let style = ui.visuals_mut();
            for look in [&mut style.widgets.inactive, &mut style.widgets.hovered] {
                look.weak_bg_fill = p.bg_input;
                look.bg_stroke = Stroke::new(1.0, p.border_strong);
            }
            ui.spacing_mut().interact_size.x = 58.0;
            let tip = if limited {
                format!("Click to type a number from {min} to {max}, or drag")
            } else {
                "Click to type a number, or drag".to_owned()
            };
            ui.add(
                egui::DragValue::new(value)
                    .speed(drag_speed)
                    .range(range.clone())
                    .clamp_existing_to_range(false),
            )
            .on_hover_text(tip)
            .labelled_by(label_id);
        });
        step_button(ui, "+", "More", step.to_f64());
        if let Some(next) = stepped {
            *value = N::from_f64(next.clamp(min, max));
        }
    });
    value.to_f64() != before
}

/// Shows a tab in a scroll area that leaves `below` free under it. In a low window the whole
/// panel scrolls instead (see `render_inspector_panel`), and an area inside another one would
/// keep things from being scrolled into view.
fn tab_scroll(ui: &mut Ui, id: (&str, &str), below: f32, content: impl FnOnce(&mut Ui)) {
    if ui.available_height() > 50_000.0 {
        ui.push_id(id, content);
        return;
    }
    ScrollArea::vertical()
        .id_salt(id)
        .max_height((ui.available_height() - below).max(120.0))
        .show(ui, content);
}
