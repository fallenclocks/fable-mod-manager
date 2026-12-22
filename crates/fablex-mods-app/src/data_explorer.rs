//! Full-page MO2-style **Data & Conflicts Explorer** (`ActivePage::DataConflicts`):
//! - **Global Conflicts Matrix:** inspect every overlapping file across all enabled mods and
//!   promote any participant to winner or hide individual files in one click.
//! - **Virtual Data Tree:** browse the merged virtual filesystem (`assets/`, `character/`,
//!   `world/`, `patches/`, `scripts/`, etc.) with winning mod attribution and file sizes.

use std::collections::BTreeMap;

use egui::{Color32, CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui};

use crate::app::{ActivePage, ModsApp};
use crate::conflicts;
use crate::inspector::InspectorTab;
use crate::mod_insights::format_bytes;
use crate::theme::{self, Palette};

/// Active sub-tab inside the Data & Conflicts Explorer workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DataExplorerTab {
    #[default]
    GlobalConflicts,
    VirtualDataTree,
}

/// Persistent UI state for the Data & Conflicts Explorer page.
#[derive(Debug, Default)]
pub(crate) struct DataExplorerState {
    pub(crate) tab: DataExplorerTab,
    pub(crate) search: String,
    pub(crate) folder_filter: Option<String>,
}

struct VirtualFileRow {
    rel_path: String,
    top_folder: String,
    winner_mod_id: String,
    size_bytes: u64,
    provider_count: usize,
}

impl ModsApp {
    pub(crate) fn render_data_explorer_page(&mut self, ui: &mut Ui, p: &Palette) {
        let close = theme::page_header(
            ui,
            p,
            "Data & Conflicts Explorer",
            "Inspect overlapping files across your entire load order or browse the merged virtual filesystem (MO2 Data view).",
            "Close explorer",
        );

        let total_conflicts = self.conflict_report.all_conflicts.len();
        let game_running = self.is_game_running();

        // Apple-style Segmented Tab Switcher + Search row
        ui.horizontal_wrapped(|ui| {
            egui::Frame::new()
                .fill(p.bg_input)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let conf_lbl = if total_conflicts > 0 {
                            format!("Global Conflicts ({total_conflicts})")
                        } else {
                            "Global Conflicts".to_owned()
                        };
                        for (tab, label) in [
                            (DataExplorerTab::GlobalConflicts, conf_lbl),
                            (DataExplorerTab::VirtualDataTree, "Virtual Data Tree".to_owned()),
                        ] {
                            let active = self.data_explorer.tab == tab;
                            let btn = egui::Button::new(
                                RichText::new(label).size(12.5).strong().color(if active {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                }),
                            )
                            .fill(if active {
                                if p.is_dark {
                                    p.bg_card_hover
                                } else {
                                    p.bg_card
                                }
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if active {
                                Stroke::new(1.0, p.border_subtle)
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(CornerRadius::same(7));
                            if ui.add(btn).clicked() {
                                self.data_explorer.tab = tab;
                            }
                        }
                    });
                });

            let lbl = ui.label(RichText::new("Filter paths").color(p.text_muted));
            ui.add(
                egui::TextEdit::singleline(&mut self.data_explorer.search)
                    .desired_width(210.0)
                    .hint_text("Search file path or mod ID…"),
            )
            .labelled_by(lbl.id);
            if !self.data_explorer.search.is_empty() && ui.small_button("Clear filter").clicked() {
                self.data_explorer.search.clear();
            }
        });
        ui.add_space(8.0);

        let mut promote_winner: Option<(String, String)> = None;
        let mut hide_file_req: Option<(String, String)> = None;
        let mut compare_req: Option<(String, String, String)> = None;
        let mut jump_to_mod: Option<(String, InspectorTab)> = None;

        let needle = self.data_explorer.search.trim().to_ascii_lowercase();

        match self.data_explorer.tab {
            DataExplorerTab::GlobalConflicts => {
                let matching: Vec<_> = self
                    .conflict_report
                    .all_conflicts
                    .iter()
                    .filter(|c| {
                        needle.is_empty()
                            || c.rel_path.to_ascii_lowercase().contains(&needle)
                            || c.winner.to_ascii_lowercase().contains(&needle)
                            || c.participants
                                .iter()
                                .any(|m| m.to_ascii_lowercase().contains(&needle))
                    })
                    .cloned()
                    .collect();

                if self.conflict_report.all_conflicts.is_empty() {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.colored_label(
                                p.accent_highlight,
                                RichText::new(
                                    "All clear — zero file conflicts across your enabled mods.",
                                )
                                .strong(),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "Switch to Virtual Data Tree above to inspect every file provided by active mods.",
                                )
                                .color(p.text_secondary),
                            );
                        });
                } else if matching.is_empty() {
                    ui.label(
                        RichText::new("No conflicting files match the current search.")
                            .color(p.text_muted),
                    );
                } else {
                    ScrollArea::vertical()
                        .id_salt("global_conflicts_scroll")
                        .show(ui, |ui| {
                            for c in &matching {
                                theme::card_frame(p, false, 11)
                                    .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.45)))
                                    .inner_margin(Margin::same(12))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&c.rel_path)
                                                    .monospace()
                                                    .strong()
                                                    .color(p.text_primary),
                                            );
                                            theme::badge_pill(
                                                ui,
                                                &format!("Winner: {}", c.winner),
                                                p.accent_highlight,
                                                p.accent_soft,
                                            );
                                        });
                                        ui.add_space(3.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "Priority chain: {}",
                                                c.participants.join(" → ")
                                            ))
                                            .size(12.0)
                                            .color(p.text_muted),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal_wrapped(|ui| {
                                            for participant in &c.participants {
                                                if participant != &c.winner
                                                    && ui
                                                        .add_enabled(
                                                            !game_running,
                                                            egui::Button::new(
                                                                RichText::new(format!(
                                                                    "Make {participant} win"
                                                                ))
                                                                .size(12.0)
                                                                .color(Color32::WHITE),
                                                            )
                                                            .fill(p.accent),
                                                        )
                                                        .clicked()
                                                {
                                                    promote_winner = Some((
                                                        participant.clone(),
                                                        c.winner.clone(),
                                                    ));
                                                }
                                            }
                                            if ui
                                                .add_enabled(
                                                    !game_running,
                                                    egui::Button::new(format!(
                                                        "Hide in {}",
                                                        c.winner
                                                    )),
                                                )
                                                .on_hover_text(
                                                    "Renames winner's file to .fmm-hidden so the previous mod takes over",
                                                )
                                                .clicked()
                                            {
                                                hide_file_req =
                                                    Some((c.winner.clone(), c.rel_path.clone()));
                                            }
                                            if let Some(loser) =
                                                c.participants.iter().find(|p_id| **p_id != c.winner)
                                            {
                                                if ui
                                                    .button(format!("Compare diff ({})", c.rel_path))
                                                    .on_hover_text(
                                                        "Compare overridden file vs winner line-by-line",
                                                    )
                                                    .clicked()
                                                {
                                                    compare_req = Some((
                                                        c.rel_path.clone(),
                                                        loser.clone(),
                                                        c.winner.clone(),
                                                    ));
                                                }
                                            }
                                        });
                                    });
                                ui.add_space(6.0);
                            }
                        });
                }
            }
            DataExplorerTab::VirtualDataTree => {
                // Build merged VFS view (last enabled mod in priority order wins each file)
                let ordered = self.ordered_mod_entries();
                let mut merged: BTreeMap<String, VirtualFileRow> = BTreeMap::new();
                let mut folder_counts: BTreeMap<String, usize> = BTreeMap::new();

                for entry in &ordered {
                    if entry.player_off {
                        continue;
                    }
                    let Some(summary) = self.conflict_report.per_mod.get(&entry.mod_id) else {
                        continue;
                    };
                    for f in &summary.files {
                        if f.hidden {
                            continue;
                        }
                        let key = f.rel_path.to_ascii_lowercase();
                        let top = f
                            .rel_path
                            .split('/')
                            .next()
                            .filter(|s| f.rel_path.contains('/') && !s.is_empty())
                            .unwrap_or("(root)")
                            .to_owned();
                        merged
                            .entry(key)
                            .and_modify(|row| {
                                row.winner_mod_id = entry.mod_id.clone();
                                row.size_bytes = f.size_bytes;
                                row.provider_count += 1;
                            })
                            .or_insert_with(|| VirtualFileRow {
                                rel_path: f.rel_path.clone(),
                                top_folder: top,
                                winner_mod_id: entry.mod_id.clone(),
                                size_bytes: f.size_bytes,
                                provider_count: 1,
                            });
                    }
                }

                for row in merged.values() {
                    *folder_counts.entry(row.top_folder.clone()).or_insert(0) += 1;
                }

                // Folder chips
                if !folder_counts.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        let all_active = self.data_explorer.folder_filter.is_none();
                        if ui
                            .selectable_label(all_active, format!("All folders ({})", merged.len()))
                            .clicked()
                        {
                            self.data_explorer.folder_filter = None;
                        }
                        for (folder, count) in &folder_counts {
                            let active =
                                self.data_explorer.folder_filter.as_deref() == Some(folder.as_str());
                            if ui
                                .selectable_label(active, format!("{folder}/ ({count})"))
                                .clicked()
                            {
                                self.data_explorer.folder_filter = if active {
                                    None
                                } else {
                                    Some(folder.clone())
                                };
                            }
                        }
                    });
                    ui.add_space(6.0);
                }

                let rows: Vec<&VirtualFileRow> = merged
                    .values()
                    .filter(|r| {
                        self.data_explorer
                            .folder_filter
                            .as_deref()
                            .is_none_or(|want| r.top_folder == want)
                    })
                    .filter(|r| {
                        needle.is_empty()
                            || r.rel_path.to_ascii_lowercase().contains(&needle)
                            || r.winner_mod_id.to_ascii_lowercase().contains(&needle)
                    })
                    .collect();

                if rows.is_empty() {
                    theme::card_frame(p, false, 11)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("No active virtual files match the current filter.")
                                    .color(p.text_muted),
                            );
                        });
                } else {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("virtual_data_tree_scroll")
                                .show(ui, |ui| {
                                    for row in rows.iter().take(250) {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&row.rel_path)
                                                    .size(12.0)
                                                    .monospace()
                                                    .color(p.text_primary),
                                            );
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(&row.winner_mod_id)
                                                            .size(11.0)
                                                            .strong()
                                                            .color(p.accent_highlight),
                                                    )
                                                    .fill(p.accent_soft)
                                                    .stroke(Stroke::new(
                                                        1.0,
                                                        p.accent.linear_multiply(0.55),
                                                    ))
                                                    .corner_radius(CornerRadius::same(10)),
                                                )
                                                .on_hover_text("Inspect winning mod")
                                                .clicked()
                                            {
                                                jump_to_mod = Some((
                                                    row.winner_mod_id.clone(),
                                                    if row.provider_count > 1 {
                                                        InspectorTab::Conflicts
                                                    } else {
                                                        InspectorTab::FilesLogs
                                                    },
                                                ));
                                            }
                                            if row.provider_count > 1 {
                                                theme::badge_pill(
                                                    ui,
                                                    &format!("{} providers", row.provider_count),
                                                    p.gold,
                                                    p.gold_soft,
                                                );
                                            }
                                            ui.label(
                                                RichText::new(format_bytes(row.size_bytes))
                                                    .size(11.0)
                                                    .color(p.text_muted),
                                            );
                                        });
                                        ui.add_space(2.0);
                                    }
                                    if rows.len() > 250 {
                                        ui.label(
                                            RichText::new(format!(
                                                "… showing first 250 of {} files (use Filter paths to narrow).",
                                                rows.len()
                                            ))
                                            .color(p.text_muted),
                                        );
                                    }
                                });
                        });
                }
            }
        }

        if let Some((mod_id, anchor_winner)) = promote_winner {
            self.move_mod_after(&mod_id, &anchor_winner);
        }
        if let Some((rel_path, left_id, right_id)) = compare_req {
            self.open_conflict_diff(&rel_path, &left_id, &right_id);
        }
        if let Some((mod_id, rel_path)) = hide_file_req {
            if let Some(mod_dir) = self
                .report
                .as_ref()
                .and_then(|r| r.mods.iter().find(|m| m.mod_id == mod_id))
                .map(|m| m.path.clone())
            {
                match conflicts::hide_mod_file(&mod_dir, &rel_path) {
                    Ok(_) => {
                        self.push_toast(
                            false,
                            format!("Hidden '{rel_path}' in {mod_id} (.fmm-hidden)."),
                            None,
                        );
                        self.refresh_mod_files(&mod_id);
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not hide file: {err}"), None);
                    }
                }
            }
        }
        if let Some((mod_id, tab)) = jump_to_mod {
            self.active_page = ActivePage::Mods;
            self.select_mod(mod_id, Some(tab));
            self.compact_inspector_open = true;
        }
        if close {
            self.active_page = ActivePage::Mods;
        }
    }
}
