//! The bar along the bottom of the window. It is always there and always equally high, so whatever
//! it says can come and go without moving anything else.

use crate::theme::Weight as _;
use super::downloads::DownloadNotice;
use super::*;
use crate::theme::ToastAction;

/// Height of the bar with its margins.
pub(super) const STATUS_BAR_HEIGHT: f32 = 40.0;

/// What a button in the bar does.
#[derive(Clone)]
enum BarAction {
    Attention(AttentionAction),
    Toast(ToastAction),
    AllowUpdateChecks(bool),
    ShowSaves,
    InstallDownload(u64),
    DismissDownload(u64),
    ReadAll,
}

/// The mark in front of the text.
enum Mark {
    Word(&'static str, Color32),
    Working,
}

/// What the bar says now.
struct BarNotice {
    /// Tells notices apart, so a click never begins on one and ends on another.
    id: egui::Id,
    mark: Mark,
    text: String,
    /// Says the most important part where the whole text has no room.
    short: Option<String>,
    color: Color32,
    fill: Color32,
    /// From left to right.
    buttons: Vec<(String, BarAction)>,
}

impl ModsApp {
    /// The most important thing to say, or `None` when all is well.
    fn bar_notice(&self, p: &Palette, frame: &FrameFacts) -> Option<BarNotice> {
        if let Some(toast) = self.toasts.last() {
            let mut buttons = vec![("Dismiss".to_owned(), BarAction::Toast(ToastAction::Dismiss(toast.id)))];
            if toast.can_undo {
                buttons.insert(0, ("Undo".to_owned(), BarAction::Toast(ToastAction::Undo(toast.id))));
            }
            return Some(BarNotice {
                id: egui::Id::unique(("toast", toast.id)),
                mark: if toast.is_error {
                    Mark::Word("Problem", p.coral)
                } else {
                    Mark::Word("Done", p.accent_highlight)
                },
                text: toast.message.clone(),
                short: None,
                color: p.text_primary,
                fill: p.bg_panel,
                buttons,
            });
        }
        if let Some((is_error, text)) = self.tools.save_backups.recovered_summary() {
            return Some(BarNotice {
                id: egui::Id::unique("recovered_saves"),
                mark: Mark::Word("Your saves", if is_error { p.coral } else { p.accent_highlight }),
                text,
                short: None,
                color: p.text_primary,
                fill: p.bg_panel,
                buttons: vec![("Details…".to_owned(), BarAction::ShowSaves)],
            });
        }
        let backup = LibraryRead::SetupBackup;
        let work = match self.folder_opening.dir() {
            Some(dir) => Some(format!("Opening {}…", compact_path_label(dir))),
            None => self.is_reading(&backup).then(|| backup.label().to_owned()),
        };
        if let Some(text) = work {
            return Some(BarNotice {
                id: egui::Id::unique("working"),
                mark: Mark::Working,
                text,
                short: None,
                color: p.text_primary,
                fill: p.bg_panel,
                buttons: Vec::new(),
            });
        }

        let on_home = self.active_page == ActivePage::Home;
        let items: Vec<&AttentionItem> = frame
            .attention
            .iter()
            .filter(|i| !(on_home && i.setup) && !self.fix_page_lists(i))
            .collect();
        let finder_first = items.first().is_some_and(|i| i.is_crash_finder());
        let downloads = BarAction::Attention(AttentionAction::OpenTool(ToolsTab::Downloads));
        let download = self.download_notice().filter(|_| !finder_first);
        if let Some(DownloadNotice::Ready { id, title, others }) = &download {
            let more = if *others == 0 { String::new() } else { format!(" {others} more are too.") };
            return Some(BarNotice {
                id: egui::Id::unique(("downloaded", id)),
                mark: Mark::Word("Downloaded", p.accent_highlight),
                text: format!("{title} is ready to install.{more}"),
                short: Some(title.clone()),
                color: p.text_primary,
                fill: p.bg_panel,
                buttons: vec![
                    ("Install…".to_owned(), BarAction::InstallDownload(*id)),
                    ("Later".to_owned(), BarAction::DismissDownload(*id)),
                ],
            });
        }
        if let Some(DownloadNotice::Asks { title }) = &download {
            return Some(BarNotice {
                id: egui::Id::unique("download_asks"),
                mark: Mark::Word("?", p.accent_highlight),
                text: format!("A link asks to download {title}."),
                short: Some("A link asks for a download".to_owned()),
                color: p.text_primary,
                fill: p.bg_panel,
                buttons: vec![("Show".to_owned(), downloads)],
            });
        }
        if !finder_first && self.auto_check_updates.is_none() && self.update_backend.is_some() {
            return Some(BarNotice {
                id: egui::Id::unique("update_question"),
                mark: Mark::Word("?", p.accent_highlight),
                text: "Check for app updates each time you start? This contacts GitHub.".to_owned(),
                short: Some("Check GitHub for updates?".to_owned()),
                color: p.text_primary,
                fill: p.bg_panel,
                buttons: vec![
                    ("Yes, check".to_owned(), BarAction::AllowUpdateChecks(true)),
                    ("No thanks".to_owned(), BarAction::AllowUpdateChecks(false)),
                ],
            });
        }
        // The least important, so it never hides a problem.
        if let (true, Some(DownloadNotice::Running { text })) = (items.is_empty(), download) {
            return Some(BarNotice {
                id: egui::Id::unique("downloading"),
                mark: Mark::Working,
                text,
                short: None,
                color: p.text_primary,
                fill: p.bg_panel,
                buttons: vec![("Show".to_owned(), downloads)],
            });
        }
        let first = items.first()?;
        let see_all = BarAction::Attention(AttentionAction::Open(ActivePage::FixProblem));
        let mut buttons = match first.actions.as_slice() {
            [] => Vec::new(),
            [(label, action)] => vec![((*label).to_owned(), BarAction::Attention(*action))],
            _ => vec![("See options".to_owned(), see_all.clone())],
        };
        if items.len() > 1 {
            buttons.push((format!("{} more", items.len() - 1), see_all));
        }
        Some(BarNotice {
            id: egui::Id::unique(("attention", first.actions.first().map(|(label, _)| *label))),
            mark: Mark::Word("!", p.gold),
            text: first.text.clone(),
            short: first.short.clone(),
            color: p.gold,
            fill: p.gold_soft,
            buttons,
        })
    }

    /// Draws the bar and does what was clicked in it.
    pub(super) fn render_status_bar(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts) {
        let notice = self.bar_notice(&p, frame);
        let usable = !self.any_modal_open();
        let calm = self.report.as_ref().filter(|r| !r.mods.is_empty()).map(|r| {
            let on = r.mods.iter().filter(|m| !m.player_off).count();
            format!("{on} of {} mods on", r.mods.len())
        });
        let mut clicked = None;
        egui::Panel::bottom("status_bar")
            .exact_size(STATUS_BAR_HEIGHT)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(p.bg_panel)
                    .inner_margin(Margin::symmetric(16, 5)),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                let area = ui.available_rect_before_wrap();
                ui.allocate_rect(area, Sense::hover());
                if let Some(fill) = notice.as_ref().map(|n| n.fill).filter(|f| *f != p.bg_panel) {
                    let around = area.expand2(vec2(8.0, 1.0));
                    ui.painter().rect_filled(around, CornerRadius::same(8), fill);
                }
                let id = notice.as_ref().map_or(egui::Id::unique("calm"), |n| n.id);
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .scope_id(id)
                        .max_rect(area)
                        .layout(egui::Layout::left_to_right(Align::Center)),
                );
                if !usable {
                    row.disable();
                }
                match &notice {
                    Some(notice) => clicked = draw_notice(&mut row, &p, notice),
                    None => {
                        if let Some(text) = calm {
                            row.label(RichText::new(text).size(12.0).color(p.text_muted));
                        }
                    }
                }
            });
        match clicked {
            None => {}
            Some(BarAction::Attention(action)) => self.run_attention_action(action),
            Some(BarAction::Toast(ToastAction::Dismiss(id))) => self.toasts.retain(|t| t.id != id),
            Some(BarAction::Toast(ToastAction::Undo(id))) => {
                self.toasts.retain(|t| t.id != id);
                self.execute_undo();
            }
            Some(BarAction::AllowUpdateChecks(allowed)) => self.choose_auto_update_check(allowed),
            Some(BarAction::ShowSaves) => self.tools.save_backups.recovered_open = true,
            Some(BarAction::InstallDownload(id)) => self.install_download(id),
            Some(BarAction::DismissDownload(id)) => self.dismiss_download(id),
            Some(BarAction::ReadAll) => self.full_message = notice.map(|n| n.text),
        }
    }

    /// The whole of a message that was too long for the bar.
    pub(super) fn render_full_message(&mut self, ctx: &egui::Context) {
        let Some(text) = &self.full_message else {
            return;
        };
        let mut close = false;
        theme::dialog("Message", 460.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                ui.add(egui::Label::new(text).wrap());
            });
            theme::dialog_footer(ui, |ui| close = ui.button("Close").clicked());
        });
        if close {
            self.full_message = None;
        }
    }
}

/// How wide a button with this text is.
fn button_width(ui: &Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    text.size().x + 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x
}

fn draw_notice(ui: &mut Ui, p: &Palette, notice: &BarNotice) -> Option<BarAction> {
    const READ_ALL: &str = "Read all";
    match notice.mark {
        Mark::Word(word, color) => {
            ui.label(RichText::new(word).size(13.0).semibold().color(color));
        }
        Mark::Working => {
            ui.add(egui::Spinner::new().size(16.0).color(p.accent_highlight));
        }
    }
    let width_of = |text: &str| {
        // A line break in the message would make the row higher than the bar.
        let font = egui::FontId::proportional(13.0);
        ui.painter().layout_no_wrap(text.to_owned(), font, notice.color).size().x
    };
    let one_line = notice.text.replace(['\r', '\n'], " ");
    let buttons: f32 = notice.buttons.iter().map(|(label, _)| button_width(ui, label)).sum();
    let mut room = ui.available_width() - buttons - ui.spacing().item_spacing.x;
    let fits = width_of(&one_line) <= room;
    let short = notice.short.as_deref().filter(|_| !fits);
    // The short text says what matters, and its buttons lead to the rest. So does "Details…".
    let details = notice.buttons.iter().any(|(_, action)| matches!(action, BarAction::ShowSaves));
    let read_all = !fits && short.is_none() && !details;
    if read_all {
        room -= button_width(ui, READ_ALL);
    }
    let room = room.max(0.0);

    let shown = RichText::new(short.unwrap_or(&one_line)).size(13.0).color(notice.color);
    let (place, _) = ui.allocate_exact_size(vec2(room, ui.available_height()), Sense::hover());
    let mut inside = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(place)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    let label = inside.add(egui::Label::new(shown).truncate());
    // Screen readers always get the whole text, as soon as it appears.
    label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &notice.text));
    ui.ctx().accesskit_node_builder(label.id, |node| {
        node.set_live(egui::accesskit::Live::Polite);
    });
    if !fits {
        label.on_hover_text(&notice.text);
    }

    let mut clicked = None;
    if read_all && ui.button(READ_ALL).clicked() {
        clicked = Some(BarAction::ReadAll);
    }
    for (label, action) in &notice.buttons {
        if ui.button(label).clicked() {
            clicked = Some(action.clone());
        }
    }
    clicked
}
