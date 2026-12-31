//! A controller whose buttons can be clicked, to choose which ones to press together. Drawn as
//! lines, so that it is sharp at every size.

use egui::epaint::{CubicBezierShape, Mesh};
use egui::{
    pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2,
};

use crate::game_menu::PAD_BUTTONS;
use crate::theme::{self, Palette};

/// Size of the drawing. Everything below is in its units.
const SIZE: Vec2 = Vec2::new(600.0, 384.0);
/// Points per unit at most, so that a window of the usual height shows all of it.
const LARGEST: f32 = 0.94;
/// Buttons can be hit in at least this many points, however small the picture is.
const SMALLEST: f32 = 24.0;

/// A curve that starts where the one before it ended: two control points and its end.
type Curve = [(f32, f32); 3];

/// The left half of the body, from the middle of the top to the middle of the bottom.
const BODY_START: (f32, f32) = (300.0, 92.0);
const BODY: [Curve; 7] = [
    [(276.0, 92.0), (250.0, 92.0), (226.0, 90.0)],
    [(196.0, 76.0), (152.0, 78.0), (126.0, 100.0)],
    [(96.0, 126.0), (70.0, 200.0), (54.0, 268.0)],
    [(40.0, 328.0), (54.0, 374.0), (86.0, 376.0)],
    [(122.0, 378.0), (148.0, 330.0), (176.0, 302.0)],
    [(192.0, 287.0), (210.0, 283.0), (232.0, 283.0)],
    [(254.0, 283.0), (278.0, 283.0), (300.0, 283.0)],
];

/// The left shoulder button.
const SHOULDER_START: (f32, f32) = (222.0, 80.0);
const SHOULDER: [Curve; 4] = [
    [(190.0, 66.0), (150.0, 68.0), (120.0, 92.0)],
    [(110.0, 98.0), (110.0, 88.0), (116.0, 80.0)],
    [(134.0, 56.0), (162.0, 46.0), (188.0, 48.0)],
    [(210.0, 50.0), (224.0, 62.0), (222.0, 80.0)],
];

/// The left trigger, which can't be part of a combination.
const TRIGGER_START: (f32, f32) = (136.0, 54.0);
const TRIGGER: [Curve; 2] = [
    [(136.0, 26.0), (152.0, 8.0), (174.0, 8.0)],
    [(194.0, 8.0), (202.0, 24.0), (204.0, 42.0)],
];

#[derive(Clone, Copy)]
enum Look {
    /// A round button with its letter.
    Letter(&'static str),
    Stick,
    /// `true` for the right one.
    Shoulder(&'static str, bool),
    /// An arm of the D-pad, with the way it points.
    Arm(Vec2),
    /// Two windows on top of each other.
    View,
    /// Three lines.
    Menu,
}

/// Middle, size and look of each of [`PAD_BUTTONS`], in the same order.
const PLACES: [(f32, f32, f32, f32, Look); PAD_BUTTONS.len()] = [
    (168.0, 70.0, 112.0, 46.0, Look::Shoulder("LB", false)),
    (432.0, 70.0, 112.0, 46.0, Look::Shoulder("RB", true)),
    (256.0, 158.0, 28.0, 28.0, Look::View),
    (344.0, 158.0, 28.0, 28.0, Look::Menu),
    (156.0, 160.0, 76.0, 76.0, Look::Stick),
    (372.0, 232.0, 76.0, 76.0, Look::Stick),
    (228.0, 206.0, 28.0, 32.0, Look::Arm(Vec2::UP)),
    (228.0, 258.0, 28.0, 32.0, Look::Arm(Vec2::DOWN)),
    (202.0, 232.0, 32.0, 28.0, Look::Arm(Vec2::LEFT)),
    (254.0, 232.0, 32.0, 28.0, Look::Arm(Vec2::RIGHT)),
    (444.0, 195.0, 38.0, 38.0, Look::Letter("A")),
    (479.0, 160.0, 38.0, 38.0, Look::Letter("B")),
    (409.0, 160.0, 38.0, 38.0, Look::Letter("X")),
    (444.0, 125.0, 38.0, 38.0, Look::Letter("Y")),
];

/// Where the drawing is on the screen.
#[derive(Clone, Copy)]
struct Place {
    origin: Pos2,
    scale: f32,
}

impl Place {
    fn at(self, (x, y): (f32, f32)) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    /// The points along the curves, or along their mirror image.
    fn path(self, start: (f32, f32), curves: &[Curve], mirrored: bool) -> Vec<Pos2> {
        let at = |(x, y): (f32, f32)| self.at((if mirrored { SIZE.x - x } else { x }, y));
        let mut points = vec![at(start)];
        for [a, b, end] in curves {
            let from = *points.last().expect("starts with a point");
            let curve = CubicBezierShape::from_points_stroke(
                [from, at(*a), at(*b), at(*end)],
                false,
                Color32::TRANSPARENT,
                Stroke::NONE,
            );
            points.extend((1..=14).map(|i| curve.sample(i as f32 / 14.0)));
        }
        points
    }
}

/// Fills any outline, also one with hollows, which egui can't. The steps at the edge are hidden by
/// the line around it.
fn fill(painter: &Painter, outline: &[Pos2], color: Color32) {
    const STEP: f32 = 0.75;
    let bounds = Rect::from_points(outline);
    let mut mesh = Mesh::default();
    let mut top = bounds.top();
    while top < bounds.bottom() {
        let y = top + STEP * 0.5;
        let next = outline.iter().cycle().skip(1);
        let mut crossed: Vec<f32> = outline
            .iter()
            .zip(next)
            .filter(|(a, b)| (a.y <= y) != (b.y <= y))
            .map(|(a, b)| egui::remap(y, a.y..=b.y, a.x..=b.x))
            .collect();
        crossed.sort_by(f32::total_cmp);
        for [left, right] in crossed.as_chunks().0 {
            let strip = Rect::from_min_max(pos2(*left, top), pos2(*right, top + STEP));
            mesh.add_colored_rect(strip, color);
        }
        top += STEP;
    }
    painter.add(mesh);
}

/// Draws it in the middle. `pressed` has one bit for each of [`PAD_BUTTONS`].
pub(crate) fn show(ui: &mut Ui, p: &Palette, pressed: &mut u16) {
    let scale = (ui.available_width() / SIZE.x).min(LARGEST);
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), SIZE.y * scale), Sense::hover());
    let place = Place { origin: pos2(area.center().x - SIZE.x * scale * 0.5, area.top()), scale };
    // Thinner lines in a small picture, but never too thin to see.
    let width = (1.8 * scale).max(1.2);
    let quiet = Stroke::new(width, p.border_strong);
    let line = Stroke::new(width, p.text_secondary);

    let painter = ui.painter();
    for mirrored in [false, true] {
        painter.add(Shape::line(place.path(TRIGGER_START, &TRIGGER, mirrored), quiet));
    }
    let mut body = place.path(BODY_START, &BODY, false);
    // The other half goes back up. The points in the middle belong to both.
    let right = place.path(BODY_START, &BODY, true);
    body.extend(right.iter().rev().skip(1).take(right.len() - 2));
    fill(painter, &body, p.bg_input);
    painter.add(Shape::closed_line(body, line));
    // Not for choosing: the button that belongs to the console, and the one for pictures.
    painter.circle_stroke(place.at((300.0, 124.0)), 17.0 * scale, quiet);
    painter.circle_stroke(place.at((300.0, 124.0)), 11.0 * scale, quiet);
    let share = Rect::from_center_size(place.at((300.0, 184.0)), vec2(22.0, 11.0) * scale);
    painter.rect_stroke(share, 5.5 * scale, quiet, egui::StrokeKind::Middle);
    painter.circle_stroke(place.at((228.0, 232.0)), 47.0 * scale, quiet);

    for (bit, ((_, name), (x, y, w, h, look))) in PAD_BUTTONS.iter().zip(PLACES).enumerate() {
        let on = *pressed & (1 << bit) != 0;
        let spot = Rect::from_center_size(place.at((x, y)), vec2(w, h) * scale);
        let target = Rect::from_center_size(spot.center(), spot.size().max(Vec2::splat(SMALLEST)));
        let id = ui.scope_id().with(("pad", bit));
        let button = ui.interact(target, id, Sense::click());
        button.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, *name)
        });
        if button.clicked() {
            *pressed ^= 1 << bit;
        }
        let colors = match (on, button.hovered()) {
            (true, false) => (p.accent, p.accent_highlight, p.on_accent),
            (true, true) => (p.accent_hover, p.accent_highlight, p.on_accent),
            (false, true) => (p.bg_raised, p.text_primary, p.text_primary),
            (false, false) => (p.bg_card, p.text_secondary, p.text_primary),
        };
        paint_button(ui.painter(), place, spot, look, width, colors);
        button.on_hover_text(*name);
    }
}

/// `colors` are the ones of the surface, its edge, and what is on it.
fn paint_button(
    painter: &Painter,
    place: Place,
    spot: Rect,
    look: Look,
    width: f32,
    (surface, edge, ink): (Color32, Color32, Color32),
) {
    let scale = place.scale;
    let middle = spot.center();
    let radius = spot.width() * 0.5;
    let edge = Stroke::new(width, edge);
    let mark = Stroke::new(width, ink);
    let letter = |at: Pos2, text: &str| {
        let font = FontId::new((16.0 * scale).max(11.0), theme::semibold_family());
        painter.text(at, Align2::CENTER_CENTER, text, font, ink);
    };
    match look {
        Look::Letter(text) => {
            painter.circle(middle, radius, surface, edge);
            letter(middle, text);
        }
        Look::Stick => {
            painter.circle(middle, radius, surface, edge);
            painter.circle_stroke(middle, radius * 0.72, Stroke::new(width, ink.gamma_multiply(0.6)));
            painter.circle_stroke(middle, radius * 0.56, Stroke::new(width, ink.gamma_multiply(0.35)));
        }
        Look::Shoulder(text, mirrored) => {
            let outline = place.path(SHOULDER_START, &SHOULDER, mirrored);
            fill(painter, &outline, surface);
            painter.add(Shape::closed_line(outline, edge));
            let x = if mirrored { SIZE.x - 172.0 } else { 172.0 };
            letter(place.at((x, 61.0)), text);
        }
        Look::Arm(way) => {
            // Flat outside, pointed towards the middle of the pad.
            let side = way.rot90();
            let corner = |out: f32, across: f32| middle + (way * out + side * across) * scale;
            let arm = vec![
                corner(13.0, -13.0),
                corner(16.0, -10.0),
                corner(16.0, 10.0),
                corner(13.0, 13.0),
                corner(-7.0, 13.0),
                corner(-19.0, 0.0),
                corner(-7.0, -13.0),
            ];
            painter.add(Shape::convex_polygon(arm, surface, edge));
            let arrow = vec![corner(2.0, -4.5), corner(7.0, 0.0), corner(2.0, 4.5)];
            painter.add(Shape::line(arrow, mark));
        }
        Look::View => {
            painter.circle(middle, radius, surface, edge);
            for offset in [-1.8, 1.8] {
                let window = Rect::from_center_size(
                    middle + Vec2::splat(offset * scale),
                    Vec2::splat(8.0 * scale),
                );
                painter.rect(window, 1, surface, mark, egui::StrokeKind::Middle);
            }
        }
        Look::Menu => {
            painter.circle(middle, radius, surface, edge);
            for dy in [-4.0, 0.0, 4.0] {
                let across = (middle.x - 5.0 * scale)..=(middle.x + 5.0 * scale);
                painter.hline(across, middle.y + dy * scale, mark);
            }
        }
    }
}
