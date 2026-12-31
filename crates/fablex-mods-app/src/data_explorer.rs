//! The **File conflicts** page (`ActivePage::DataConflicts`):
//! - **Global Conflicts Matrix:** inspect every overlapping file across all enabled mods and
//!   promote any participant to winner or hide individual files in one click.
//! - **Values and keys:** see [`crate::shared_changes`].
//! - **Virtual Data Tree:** browse the merged virtual filesystem (`assets/`, `character/`,
//!   `world/`, `patches/`, `scripts/`, etc.) with winning mod attribution and file sizes.

use std::collections::BTreeMap;

use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Ui};

use crate::app::{ActivePage, ModsApp, Section};
use crate::conflicts;
use crate::inspector::InspectorTab;
use crate::mod_insights::format_bytes;
use crate::shared_changes::{self, SharedAction, SharedChanges};
use crate::theme::{self, Palette};

/// Active sub-tab inside the Data & Conflicts Explorer workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DataExplorerTab {
    #[default]
    GlobalConflicts,
    ValuesAndKeys,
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
            "File conflicts",
            "When two mods change the same thing, the one lower in the load order wins.",
            Some(Section::Fix.label()),
        );

        let total_conflicts = self.conflict_report.all_conflicts.len();
        let game_running = self.is_game_running();
        let shared = self.shared_changes();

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
                            format!("Conflicts ({total_conflicts})")
                        } else {
                            "Conflicts".to_owned()
                        };
                        let shared_lbl = match shared.problems() {
                            0 => "Values and keys".to_owned(),
                            n => format!("Values and keys ({n})"),
                        };
                        for (tab, label) in [
                            (DataExplorerTab::GlobalConflicts, conf_lbl),
                            (DataExplorerTab::ValuesAndKeys, shared_lbl),
                            (DataExplorerTab::VirtualDataTree, "All mod files".to_owned()),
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

            let lbl = ui.label(RichText::new("Search files").color(p.text_muted));
            ui.add(
                egui::TextEdit::singleline(&mut self.data_explorer.search)
                    .desired_width(210.0)
                    .hint_text("File or mod"),
            )
            .labelled_by(lbl.id);
            if !self.data_explorer.search.is_empty() && ui.button("Clear").clicked() {
                self.data_explorer.search.clear();
            }
        });
        ui.add_space(8.0);

        let mut promote_winner: Option<(String, String)> = None;
        let mut hide_file_req: Option<(String, String)> = None;
        let mut compare_req: Option<(String, String, String)> = None;
        let mut jump_to_mod: Option<(String, InspectorTab)> = None;

        let needle = self.data_explorer.search.trim().to_ascii_lowercase();
        let names = self.mod_names();

        match self.data_explorer.tab {
            DataExplorerTab::GlobalConflicts => {
                let matching: Vec<_> = self
                    .conflict_report
                    .all_conflicts
                    .iter()
                    .filter(|c| {
                        needle.is_empty()
                            || c.rel_path.to_ascii_lowercase().contains(&needle)
                            || c.participants.iter().any(|m| names.matches(m, &needle))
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
                                    "No file conflicts between your active mods.",
                                )
                                .strong(),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "All mod files lists every file your active mods add or change.",
                                )
                                .color(p.text_secondary),
                            );
                        });
                } else if matching.is_empty() {
                    ui.label(
                        RichText::new("No conflicts match your search.")
                            .color(p.text_muted),
                    );
                } else {
                    theme::page_scroll(ui, "global_conflicts_scroll", 0.0, |ui| {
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
                                                &format!("In use: {}", names.of(&c.winner)),
                                                p.accent_highlight,
                                                p.accent_soft,
                                            );
                                        });
                                        ui.add_space(3.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "Load order: {}",
                                                c.participants
                                                    .iter()
                                                    .map(|id| names.of(id))
                                                    .collect::<Vec<_>>()
                                                    .join(" → ")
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
                                                            egui::Button::new(format!(
                                                                "Use the file from {}",
                                                                names.of(participant)
                                                            )),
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
                                                        "Ignore the file in {}",
                                                        names.of(&c.winner)
                                                    )),
                                                )
                                                .on_hover_text(
                                                    "Renames that file, so the next mod in line is used. You can undo this in the mod's details.",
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
                                                    .button(format!("Compare {}", c.rel_path))
                                                    .on_hover_text(
                                                        "See the two files line by line",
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
            DataExplorerTab::ValuesAndKeys => {
                let matching = shared.matching(&needle, &names);
                if matching == SharedChanges::default() {
                    let text = if needle.is_empty() {
                        "No two active mods change the same value or use the same key."
                    } else {
                        "No values or keys match your search."
                    };
                    ui.label(RichText::new(text).color(p.text_muted));
                } else {
                    theme::page_scroll(ui, "shared_changes_scroll", 0.0, |ui| {
                        match shared_changes::render(ui, p, &matching, &names, None, !game_running) {
                            Some(SharedAction::Prefer(id, winner)) => promote_winner = Some((id, winner)),
                            Some(SharedAction::Show(id, tab)) => jump_to_mod = Some((id, tab)),
                            None => {}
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
                            || names.matches(&r.winner_mod_id, &needle)
                    })
                    .collect();

                if rows.is_empty() {
                    theme::card_frame(p, false, 11)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("No files match your search.")
                                    .color(p.text_muted),
                            );
                        });
                } else {
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            theme::page_scroll(ui, "virtual_data_tree_scroll", 0.0, |ui| {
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
                                                        RichText::new(names.of(&row.winner_mod_id))
                                                            .size(12.0)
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
                                                .on_hover_text("Show this mod")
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
                                                    &format!("In {} mods", row.provider_count),
                                                    p.gold,
                                                    p.gold_soft,
                                                );
                                            }
                                            ui.label(
                                                RichText::new(format_bytes(row.size_bytes))
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                        });
                                        ui.add_space(2.0);
                                    }
                                    if rows.len() > 250 {
                                        ui.label(
                                            RichText::new(format!(
                                                "Showing the first 250 of {} files. Search to see others.",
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
                            format!(
                                "The file '{rel_path}' in {} is now ignored.",
                                names.of(&mod_id)
                            ),
                            None,
                        );
                        self.refresh_mod_files(&mod_id);
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not ignore the file: {err}"), None);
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
            self.navigate_to_page(Section::Fix.page());
        }
    }
}
