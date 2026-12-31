//! A controller whose buttons can be clicked, to choose which ones to press together.

use egui::{pos2, vec2, Align2, CornerRadius, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

use crate::game_menu::PAD_BUTTONS;
use crate::theme::{self, Palette};

/// Size of the drawing. Everything below is in its units.
const SIZE: Vec2 = Vec2::new(360.0, 200.0);
/// It does not get larger than this, in points per unit.
const LARGEST: f32 = 1.05;

#[derive(Clone, Copy)]
enum Look {
    Round(&'static str),
    Shoulder(&'static str),
    /// An arm of the D-pad, with the way its arrow points.
    Arm(Vec2),
    /// Two windows on top of each other.
    View,
    /// Three lines.
    Menu,
}

/// Middle, size and look of each of [`PAD_BUTTONS`], in the same order.
const PLACES: [(f32, f32, f32, f32, Look); PAD_BUTTONS.len()] = [
    (92.0, 17.0, 88.0, 26.0, Look::Shoulder("LB")),
    (268.0, 17.0, 88.0, 26.0, Look::Shoulder("RB")),
    (157.0, 74.0, 26.0, 26.0, Look::View),
    (203.0, 74.0, 26.0, 26.0, Look::Menu),
    (92.0, 80.0, 46.0, 46.0, Look::Round("L")),
    (222.0, 126.0, 46.0, 46.0, Look::Round("R")),
    (138.0, 102.0, 24.0, 24.0, Look::Arm(Vec2::UP)),
    (138.0, 150.0, 24.0, 24.0, Look::Arm(Vec2::DOWN)),
    (114.0, 126.0, 24.0, 24.0, Look::Arm(Vec2::LEFT)),
    (162.0, 126.0, 24.0, 24.0, Look::Arm(Vec2::RIGHT)),
    (268.0, 104.0, 27.0, 27.0, Look::Round("A")),
    (292.0, 80.0, 27.0, 27.0, Look::Round("B")),
    (244.0, 80.0, 27.0, 27.0, Look::Round("X")),
    (268.0, 56.0, 27.0, 27.0, Look::Round("Y")),
];

/// Draws it in the middle. `pressed` has one bit for each of [`PAD_BUTTONS`].
pub(crate) fn show(ui: &mut Ui, p: &Palette, pressed: &mut u16) {
    let scale = (ui.available_width() / SIZE.x).min(LARGEST);
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), SIZE.y * scale), Sense::hover());
    let origin = pos2(area.center().x - SIZE.x * scale * 0.5, area.top());
    let at = |x: f32, y: f32| origin + vec2(x, y) * scale;
    let radius = |r: f32| CornerRadius::same((r * scale) as u8);

    // The body is one colour, so its parts melt into one shape.
    let body = Rect::from_min_max(at(44.0, 36.0), at(316.0, 150.0));
    ui.painter().rect_filled(body, radius(52.0), p.bg_input);
    // The grips get narrower towards their ends.
    for side in [-1.0, 1.0] {
        for step in 0..=16 {
            let t = step as f32 / 16.0;
            let middle = at(180.0 + side * egui::lerp(84.0..=122.0, t), egui::lerp(92.0..=170.0, t));
            ui.painter().circle_filled(middle, egui::lerp(54.0..=28.0, t) * scale, p.bg_input);
        }
    }

    for (bit, ((_, name), (x, y, w, h, look))) in PAD_BUTTONS.iter().zip(PLACES).enumerate() {
        let on = *pressed & (1 << bit) != 0;
        let place = Rect::from_center_size(at(x, y), vec2(w, h) * scale);
        let id = ui.scope_id().with(("pad", bit));
        let button = ui.interact(place, id, Sense::click());
        button.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, *name)
        });
        if button.clicked() {
            *pressed ^= 1 << bit;
        }
        let (fill, edge, ink) = match (on, button.hovered()) {
            (true, false) => (p.accent, p.accent, p.on_accent),
            (true, true) => (p.accent_hover, p.accent_hover, p.on_accent),
            (false, hovered) => {
                let edge = if hovered { p.text_secondary } else { p.border_strong };
                (p.bg_raised, edge, p.text_primary)
            }
        };
        let corners = match look {
            Look::Shoulder(_) => radius(10.0),
            Look::Arm(_) => radius(5.0),
            _ => CornerRadius::same((place.width() * 0.5).ceil() as u8),
        };
        let painter = ui.painter();
        painter.rect(place, corners, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        let line = Stroke::new(1.4, ink);
        let middle = place.center();
        match look {
            Look::Round(text) | Look::Shoulder(text) => {
                let font = FontId::new(12.5, theme::semibold_family());
                painter.text(middle, Align2::CENTER_CENTER, text, font, ink);
            }
            Look::Arm(way) => {
                let (tip, side) = (way * 3.0 * scale, way.rot90() * 4.0 * scale);
                let arrow = vec![middle - tip * 0.5 + side, middle + tip, middle - tip * 0.5 - side];
                painter.add(Shape::line(arrow, line));
            }
            Look::View => {
                for offset in [-1.8, 1.8] {
                    let window =
                        Rect::from_center_size(middle + Vec2::splat(offset * scale), Vec2::splat(7.5 * scale));
                    painter.rect(window, 1, fill, line, StrokeKind::Middle);
                }
            }
            Look::Menu => {
                for dy in [-3.6, 0.0, 3.6] {
                    let across = (middle.x - 4.5 * scale)..=(middle.x + 4.5 * scale);
                    painter.hline(across, middle.y + dy * scale, line);
                }
            }
        }
        button.on_hover_text(*name);
    }
}
