//! Fix a problem: what needs attention now, then every tool that helps to find a cause.

use super::*;
use crate::app::{AttentionAction, AttentionItem, FrameFacts};

/// Where a line on this page leads.
#[derive(Clone, Copy)]
enum FixLink {
    Page(ActivePage),
    Tool(ToolsTab),
    /// How the mods fit the game's files.
    GameFit,
    LastSession,
}

/// Title, short description and target of one row.
type FixEntry<'a> = (&'a str, &'a str, FixLink);

impl ModsApp {
    /// Whether **Fix a problem** is on screen and has `item` in its list.
    pub(crate) fn fix_page_lists(&self, item: &AttentionItem) -> bool {
        self.active_page == ActivePage::FixProblem
            && self.fix_items.as_ref().is_none_or(|all| all.iter().any(|i| i.text == item.text))
    }

    pub(crate) fn render_fix_page(&mut self, ui: &mut Ui, p: &Palette, frame: &FrameFacts) {
        let ready = self.has_ready_mods_dir();
        let conflicts = self.conflict_report.all_conflicts.len();
        let shared = self.shared_changes().problems();
        let conflicts_text = if conflicts == 0 && shared > 0 {
            let what = crate::wording::count(shared, "value or key is", "values or keys are");
            format!("{what} used by more than one mod. Often this is fine.")
        } else if conflicts == 0 {
            "No two active mods change the same thing.".to_owned()
        } else if conflicts == 1 {
            "1 file is changed by more than one mod. Often this is fine.".to_owned()
        } else {
            format!("{conflicts} files are changed by more than one mod. Often this is fine.")
        };
        // The list stays as it was when the page was opened, so the tools below it keep their place.
        // The status bar tells what is new, and what is over is crossed out.
        let items = self.fix_items.get_or_insert_with(|| frame.attention.clone()).clone();
        let mut run: Option<AttentionAction> = None;
        let mut open: Option<FixLink> = None;

        ScrollArea::vertical()
            .id_salt("fix_page_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::page_header(
                    ui,
                    p,
                    "Fix a problem",
                    if items.is_empty() {
                        "Nothing needs your attention right now."
                    } else {
                        "Start with what needs your attention."
                    },
                    None,
                );
                for item in &items {
                    let over = !frame.attention.iter().any(|i| i.text == item.text);
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if over {
                                let text = RichText::new(&item.text).strikethrough();
                                let label = ui.label(text.color(p.text_secondary));
                                label.widget_info(|| {
                                    let text = format!("Solved: {}", item.text);
                                    egui::WidgetInfo::labeled(egui::Role::Label, true, text)
                                });
                                label.on_hover_text("Solved");
                                ui.disable();
                            } else {
                                ui.label(RichText::new(&item.text).color(p.gold));
                            }
                            if !item.actions.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    for (label, action) in &item.actions {
                                        if ui.button(*label).clicked() {
                                            run = Some(*action);
                                        }
                                    }
                                });
                            }
                        });
                    ui.add_space(4.0);
                }

                let groups: [(&str, Vec<FixEntry<'_>>); 3] = [
                    (
                        "Find the cause",
                        vec![
                            (
                                "Check my setup",
                                "Looks at the game, FableExt and every mod, and explains what is wrong.",
                                FixLink::Page(ActivePage::Doctor),
                            ),
                            (
                                "Check mods after a game update",
                                "Finds mods with changes that no longer fit the game's files.",
                                FixLink::GameFit,
                            ),
                            (
                                "Find a crashing mod",
                                "Switches mods off in turns until the one that crashes is left.",
                                FixLink::Page(ActivePage::Bisector),
                            ),
                            (
                                "Last time you played",
                                if self.last_session.is_some() {
                                    "Which mods loaded, and why others did not."
                                } else {
                                    "Shows which mods loaded, once you have played with mods."
                                },
                                FixLink::LastSession,
                            ),
                            (
                                "Game logs",
                                "Errors and warnings from the last time you played.",
                                FixLink::Page(ActivePage::Logs),
                            ),
                            (
                                "File conflicts",
                                &conflicts_text,
                                FixLink::Page(ActivePage::DataConflicts),
                            ),
                        ],
                    ),
                    (
                        "Undo and protect",
                        [ToolsTab::CleanVanilla, ToolsTab::SaveGuard, ToolsTab::History]
                            .map(|t| (t.title(), t.summary(), FixLink::Tool(t)))
                            .to_vec(),
                    ),
                    (
                        "More tools",
                        [
                            ToolsTab::SupportBundle,
                            ToolsTab::Security,
                            ToolsTab::Benchmark,
                            ToolsTab::RuntimeF10,
                        ]
                        .map(|t| (t.title(), t.summary(), FixLink::Tool(t)))
                        .to_vec(),
                    ),
                ];
                for (title, links) in groups {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(title)
                            .size(15.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    for (name, detail, link) in links {
                        let enabled = match link {
                            FixLink::Page(ActivePage::Doctor) => true,
                            FixLink::LastSession => self.last_session.is_some(),
                            _ => ready,
                        };
                        if theme::list_row(ui, p, None, name, detail, None, enabled).clicked() {
                            open = Some(link);
                        }
                    }
                }
            });

        if let Some(action) = run {
            self.fix_items = None;
            self.run_attention_action(action);
        }
        match open {
            Some(FixLink::Page(page)) => self.navigate_to_page(page),
            Some(FixLink::Tool(tab)) => self.open_tool(tab),
            Some(FixLink::GameFit) => self.open_game_fit(),
            Some(FixLink::LastSession) => self.last_session_open = true,
            None => {}
        }
    }
}
