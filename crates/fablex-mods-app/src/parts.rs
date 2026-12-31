//! The pieces that pages are put together from. Use these before drawing something new: they carry
//! the spacing, the type sizes and what a screen reader hears.

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Rect, Response,
    RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

use crate::icons::{draw_icon, Icon};
use crate::theme::{card_frame, click_sense, Palette, MIN_TEXT_SIZE};

/// Pages are not wider than this, so lines stay short enough to read on a large screen.
pub(crate) const PAGE_WIDTH: f32 = 920.0;

/// Name of the font family for titles and names, see [`Weight`].
pub(crate) const SEMIBOLD: &str = "semibold";

/// The semibold cut of the interface font.
pub(crate) fn semibold_family() -> FontFamily {
    FontFamily::Name(SEMIBOLD.into())
}

/// The one way to stress text. [`RichText::strong`] changes only the colour, and here not even
/// that, because every text already has one.
pub(crate) trait Weight {
    /// Titles, names, and the word that matters in a line.
    #[must_use]
    fn semibold(self) -> Self;
}

impl Weight for RichText {
    fn semibold(self) -> Self {
        self.family(semibold_family())
    }
}

/// The words that matter, on a line of their own or before others.
pub(crate) fn stressed(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).semibold())
}

/// The title of a part of a page.
pub(crate) fn section_title(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.label(RichText::new(text).size(14.0).semibold().color(p.text_primary))
}

/// A quiet title above a [`list_group`].
pub(crate) fn group_title(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.add_space(14.0);
    let title = ui.label(RichText::new(text).size(13.0).semibold().color(p.text_secondary));
    ui.add_space(2.0);
    title
}

/// Rows that belong together, on one card. The rows are [`crate::theme::list_row`]s, which draw
/// the lines between them.
pub(crate) fn list_group<R>(ui: &mut Ui, p: &Palette, rows: impl FnOnce(&mut Ui) -> R) -> R {
    card_frame(p, false, 10)
        .inner_margin(Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            rows(ui)
        })
        .inner
}

/// A row of a settings card: what it is on the left, how to change it on the right. In a narrow
/// window the controls go below the name.
pub(crate) fn setting_row(
    ui: &mut Ui,
    p: &Palette,
    name: &str,
    detail: &str,
    controls: impl FnOnce(&mut Ui),
) {
    const NAME_WIDTH: f32 = 190.0;
    let text = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(name).color(p.text_primary));
        if !detail.is_empty() {
            ui.label(RichText::new(detail).size(12.0).color(p.text_muted));
        }
    };
    if ui.available_width() < 520.0 {
        ui.vertical(text);
        ui.horizontal_wrapped(controls);
    } else {
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            let width = if detail.is_empty() { NAME_WIDTH } else { NAME_WIDTH + 60.0 };
            // In the middle of the row, next to the controls.
            let (place, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
            let lines = if detail.is_empty() { 18.0 } else { 35.0 };
            let place = Rect::from_center_size(place.center(), vec2(width, lines));
            text(&mut ui.new_child(egui::UiBuilder::new().max_rect(place)));
            ui.horizontal_wrapped(controls);
        });
    }
    ui.add_space(4.0);
}

/// A row of a [`list_group`] with its controls at the right edge, the first one outermost. Returns
/// what `controls` returned, and the ID of the name for [`Response::labelled_by`].
pub(crate) fn control_row<R>(
    ui: &mut Ui,
    p: &Palette,
    name: &str,
    detail: &str,
    controls: impl FnOnce(&mut Ui) -> R,
) -> (R, egui::Id) {
    let top = ui.cursor().min;
    let width = ui.available_width();
    // A line above every row but the first.
    if top.y > ui.min_rect().top() + 1.0 {
        let across = (top.x + 10.0)..=(top.x + width - 10.0);
        ui.painter().hline(across, top.y, Stroke::new(1.0, p.border_subtle));
    }
    let least = if detail.is_empty() { 44.0 } else { 52.0 };
    let place = Rect::from_min_size(top, vec2(width, least)).shrink2(vec2(10.0, 0.0));
    let layout = egui::Layout::right_to_left(Align::Center);
    let on_right = egui::UiBuilder::new().id_salt((name, "controls")).max_rect(place).layout(layout);
    let mut right = ui.new_child(on_right);
    let result = controls(&mut right);

    let room = (right.min_rect().left() - 12.0 - place.left()).max(60.0);
    let line = |text: &str, size: f32, color: Color32| {
        let font = FontId::new(size, FontFamily::Proportional);
        ui.painter().layout(text.to_owned(), font, color, room)
    };
    let title = line(name, 13.5, p.text_primary);
    let detail = (!detail.is_empty()).then(|| line(detail, MIN_TEXT_SIZE, p.text_muted));
    let text_height = title.size().y + detail.as_ref().map_or(0.0, |d| d.size().y + 1.0);
    let height = least.max(text_height + 14.0);
    let text = Rect::from_min_size(
        pos2(place.left(), top.y + (height - text_height) * 0.5),
        vec2(room, text_height),
    );
    let mut left = ui.new_child(egui::UiBuilder::new().id_salt((name, "text")).max_rect(text));
    left.spacing_mut().item_spacing.y = 1.0;
    let label = left.label(title);
    if let Some(detail) = detail {
        left.label(detail);
    }
    ui.allocate_rect(Rect::from_min_size(top, vec2(width, height)), Sense::hover());
    (result, label.id)
}

/// One line of a form: the name on the left, the field right of it, lined up with the others.
pub(crate) fn text_row(ui: &mut Ui, p: &Palette, name: &str, hint: &str, text: &mut String) {
    const NAME_WIDTH: f32 = 110.0;
    ui.horizontal(|ui| {
        let place = vec2(NAME_WIDTH, 30.0);
        let layout = egui::Layout::left_to_right(Align::Center);
        let label = ui.allocate_ui_with_layout(place, layout, |ui| {
            ui.set_min_size(place);
            ui.label(RichText::new(name).color(p.text_primary))
        });
        let width = ui.available_width().min(380.0);
        ui.add(egui::TextEdit::singleline(text).desired_width(width).hint_text(hint))
            .labelled_by(label.inner.id);
    });
    ui.add_space(3.0);
}

/// One line of facts: the names line up on the left, the values on the right of them.
pub(crate) fn fact_row(ui: &mut Ui, p: &Palette, name: &str, value: &str) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(64.0, 18.0), egui::Layout::left_to_right(Align::Min), |ui| {
            ui.set_width(64.0);
            ui.label(RichText::new(name).size(12.5).color(p.text_muted));
        });
        ui.add(egui::Label::new(RichText::new(value).size(12.5).color(p.text_primary)).wrap());
    });
}

/// Choices of which exactly one is active, next to each other in one control. Returns the one that
/// was clicked.
pub(crate) fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &Palette,
    choices: &[(T, &str)],
    current: T,
) -> Option<T> {
    const EDGE: f32 = 2.0;
    let font = FontId::new(12.5, FontFamily::Proportional);
    let galleys: Vec<_> = choices
        .iter()
        .map(|(value, label)| {
            let color = if *value == current { p.text_primary } else { p.text_secondary };
            ui.painter().layout_no_wrap((*label).to_owned(), font.clone(), color)
        })
        .collect();
    let text: f32 = galleys.iter().map(|g| g.size().x).sum();
    // Closer together where there is little room, such as with large text in a small window.
    let sides = 2.0 * galleys.len() as f32;
    let pad = ((ui.available_width() - 2.0 * EDGE - text) / sides).clamp(5.0, 10.0);
    let width = text + sides * pad + 2.0 * EDGE;
    let (area, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    ui.painter().rect(
        area,
        CornerRadius::same(8),
        p.bg_input,
        Stroke::new(1.0, p.border_subtle),
        StrokeKind::Inside,
    );
    let mut picked = None;
    let mut x = area.left() + EDGE;
    for ((value, label), galley) in choices.iter().zip(galleys) {
        let on = *value == current;
        let place = Rect::from_min_size(
            pos2(x, area.top()),
            vec2(galley.size().x + 2.0 * pad, area.height()),
        );
        x = place.right();
        let id = ui.scope_id().with(("segment", label));
        let segment = ui.interact(place, id, Sense::click());
        segment.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, *label));
        let inside = place.shrink2(vec2(0.0, EDGE));
        if on {
            ui.painter().rect(
                inside,
                CornerRadius::same(6),
                p.bg_raised,
                Stroke::new(1.0, p.border_subtle),
                StrokeKind::Inside,
            );
        } else if segment.hovered() {
            ui.painter().rect_filled(inside, CornerRadius::same(6), p.hover);
        }
        let at = place.center() - galley.size() * 0.5;
        ui.painter().galley(at, galley, p.text_primary);
        if segment.clicked() {
            picked = Some(*value);
        }
    }
    picked
}

/// A key as it looks on a keyboard.
pub(crate) fn keycap(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    egui::Frame::new()
        .fill(p.bg_input)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            let text = RichText::new(text).size(12.0).color(p.text_secondary);
            ui.add(egui::Label::new(text).extend());
        })
        .response
}

/// What a list says while there is nothing in it: a picture, what belongs here, and how to get it.
pub(crate) fn empty_state(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    title: &str,
    text: &str,
    action: impl FnOnce(&mut Ui),
) {
    let roomy = ui.available_height() >= 260.0;
    ui.add_space(if roomy { 36.0 } else { 6.0 });
    ui.vertical_centered(|ui| {
        if roomy {
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            icon_tile(ui, p, tile, icon, p.text_secondary);
            ui.add_space(8.0);
        }
        ui.label(RichText::new(title).size(16.0).semibold().color(p.text_primary));
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(420.0));
            ui.label(RichText::new(text).color(p.text_secondary));
        });
        ui.add_space(8.0);
        action(ui);
    });
}

/// A round mark at the start of a line: a check when all is `good`, or else a gold "!".
fn mark(ui: &mut Ui, p: &Palette, good: bool) {
    let (place, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    let (color, soft) = if good { (p.accent, p.accent_soft) } else { (p.gold, p.gold_soft) };
    let painter = ui.painter();
    painter.circle(place.center(), 9.5, soft, Stroke::new(1.0, color));
    if good {
        draw_icon(painter, place.shrink(5.0), Icon::Check, color);
    } else {
        let font = FontId::new(13.0, semibold_family());
        painter.text(place.center(), Align2::CENTER_CENTER, "!", font, color);
    }
}

/// How something turned out, in one sentence with a mark.
pub(crate) fn outcome(ui: &mut Ui, p: &Palette, good: bool, text: impl Into<String>) {
    ui.horizontal_top(|ui| {
        mark(ui, p, good);
        ui.add(egui::Label::new(RichText::new(text).semibold().color(p.text_primary)).wrap());
    });
}

/// Something that needs the player: what is wrong as the title, and below it why and what to do.
/// Only the mark is gold, so several of these can stand below each other. A solved one keeps its
/// place, crossed out and switched off.
pub(crate) fn attention_card(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    solved: bool,
    content: impl FnOnce(&mut Ui),
) {
    card_frame(p, false, 10).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            mark(ui, p, solved);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let text = RichText::new(title).semibold();
                if solved {
                    let label = ui.label(text.strikethrough().color(p.text_secondary));
                    label.widget_info(|| {
                        WidgetInfo::labeled(Role::Label, true, format!("Solved: {title}"))
                    });
                    label.on_hover_text("Solved");
                    ui.disable();
                } else {
                    ui.label(text.color(p.text_primary));
                }
                content(ui);
            });
        });
    });
    ui.add_space(4.0);
}

/// An icon on a soft square.
pub(crate) fn icon_tile(ui: &Ui, p: &Palette, tile: Rect, icon: Icon, color: Color32) {
    let radius = (tile.width() * 0.25).round() as u8;
    ui.painter().rect(
        tile,
        CornerRadius::same(radius),
        p.hover,
        Stroke::new(1.0, p.border_subtle),
        StrokeKind::Inside,
    );
    draw_icon(ui.painter(), tile.shrink(tile.width() * 0.26), icon, color);
}

/// Opens the search for everything. Looks like the field that it opens.
pub(crate) fn search_opener(ui: &mut Ui, p: &Palette, width: f32, name: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), click_sense(ui));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    let painter = ui.painter();
    let edge = if response.hovered() { p.border_strong } else { p.border_subtle };
    painter.rect(
        rect,
        CornerRadius::same(8),
        if response.hovered() { p.hover } else { p.bg_input },
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let icon = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(14.0));
    draw_icon(painter, icon, Icon::Search, p.text_muted);
    let font = FontId::new(12.5, FontFamily::Proportional);
    painter.text(
        pos2(rect.left() + 31.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Search",
        font,
        p.text_muted,
    );
    painter.text(
        pos2(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        "Ctrl K",
        FontId::new(MIN_TEXT_SIZE, FontFamily::Proportional),
        p.text_muted,
    );
    response
}
