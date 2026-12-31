//! The icons, drawn as lines on a 24 by 24 grid so that they stay sharp at every size.
//!
//! All of them use the same stroke, which grows with the icon. Add a new one here rather than
//! drawing it where it is used.

use egui::{pos2, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke};

/// Crisp vector icons drawn natively with [`egui::Painter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icon {
    Home,
    Mods,
    Loadouts,
    Logs,
    Bisector,
    Tools,
    Doctor,
    Updates,
    Folder,
    Refresh,
    Gear,
    Play,
    ChevronRight,
    ChevronLeft,
    ChevronDown,
    Trash,
    ArrowUp,
    ArrowDown,
    Sun,
    Moon,
    Star,
    StarFilled,
    Search,
    SidebarToggle,
    DataTree,
    Preferences,
    CompactView,
    CardView,
    /// A lifebuoy, for help with a problem.
    Help,
    Power,
    Save,
    History,
    Shield,
    Gauge,
    Gamepad,
    Document,
    Check,
    Cross,
    More,
}

/// Puts the icon in the middle of `rect`.
struct Pen<'a> {
    painter: &'a Painter,
    origin: Pos2,
    unit: f32,
    stroke: Stroke,
}

impl Pen<'_> {
    fn at(&self, (x, y): (f32, f32)) -> Pos2 {
        pos2(self.origin.x + x * self.unit, self.origin.y + y * self.unit)
    }

    fn line(&self, points: &[(f32, f32)]) {
        let points: Vec<Pos2> = points.iter().map(|&p| self.at(p)).collect();
        // Round ends, as the joins between the lines are.
        for end in [points[0], points[points.len() - 1]] {
            self.painter.circle_filled(end, self.stroke.width * 0.5, self.stroke.color);
        }
        self.painter.add(Shape::line(points, self.stroke));
    }

    fn shape(&self, points: &[(f32, f32)]) {
        let points = points.iter().map(|&p| self.at(p)).collect();
        self.painter.add(Shape::closed_line(points, self.stroke));
    }

    fn circle(&self, centre: (f32, f32), radius: f32) {
        self.painter.circle_stroke(self.at(centre), radius * self.unit, self.stroke);
    }

    fn dot(&self, centre: (f32, f32), radius: f32) {
        self.painter.circle_filled(self.at(centre), radius * self.unit, self.stroke.color);
    }

    fn rect(&self, min: (f32, f32), max: (f32, f32), radius: f32) {
        self.painter.rect_stroke(
            Rect::from_min_max(self.at(min), self.at(max)),
            radius * self.unit,
            self.stroke,
            egui::StrokeKind::Middle,
        );
    }

    /// Angles in degrees, clockwise from the right.
    fn arc(&self, centre: (f32, f32), radius: f32, from: f32, to: f32) {
        let points: Vec<(f32, f32)> = (0..=20)
            .map(|i| {
                let angle = (from + (to - from) * i as f32 / 20.0).to_radians();
                (centre.0 + angle.cos() * radius, centre.1 + angle.sin() * radius)
            })
            .collect();
        self.line(&points);
    }
}

pub(crate) fn draw_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let unit = side / 24.0;
    let pen = Pen {
        painter,
        origin: rect.center() - egui::Vec2::splat(side * 0.5),
        unit,
        stroke: Stroke::new((unit * 2.0).clamp(1.3, 2.4), color),
    };
    match icon {
        Icon::Home => {
            pen.line(&[(2.5, 11.0), (12.0, 3.0), (21.5, 11.0)]);
            pen.line(&[(5.0, 9.5), (5.0, 21.0), (19.0, 21.0), (19.0, 9.5)]);
            pen.line(&[(9.5, 21.0), (9.5, 14.5), (14.5, 14.5), (14.5, 21.0)]);
        }
        Icon::Mods => {
            pen.shape(&[(12.0, 2.0), (21.0, 7.0), (21.0, 17.0), (12.0, 22.0), (3.0, 17.0), (3.0, 7.0)]);
            pen.line(&[(3.0, 7.0), (12.0, 12.0), (21.0, 7.0)]);
            pen.line(&[(12.0, 12.0), (12.0, 22.0)]);
        }
        Icon::Loadouts => {
            pen.shape(&[(12.0, 2.5), (22.0, 7.5), (12.0, 12.5), (2.0, 7.5)]);
            pen.line(&[(2.0, 12.3), (12.0, 17.3), (22.0, 12.3)]);
            pen.line(&[(2.0, 16.9), (12.0, 21.9), (22.0, 16.9)]);
        }
        Icon::Logs => {
            pen.rect((3.0, 3.0), (21.0, 21.0), 3.0);
            pen.line(&[(7.0, 8.5), (10.0, 11.5), (7.0, 14.5)]);
            pen.line(&[(12.5, 15.5), (17.0, 15.5)]);
        }
        Icon::Bisector => {
            pen.circle((11.0, 11.0), 8.0);
            pen.line(&[(17.0, 17.0), (21.5, 21.5)]);
            pen.line(&[(11.0, 7.0), (11.0, 11.5)]);
            pen.dot((11.0, 14.8), 1.3);
        }
        Icon::Tools => {
            for (x, y) in [(3.0, 3.0), (14.0, 3.0), (3.0, 14.0), (14.0, 14.0)] {
                pen.rect((x, y), (x + 7.0, y + 7.0), 1.5);
            }
        }
        Icon::Doctor => {
            pen.circle((12.0, 12.0), 9.5);
            pen.line(&[(7.7, 12.3), (10.8, 15.4), (16.3, 9.2)]);
        }
        Icon::Updates => {
            pen.line(&[(12.0, 3.0), (12.0, 15.0)]);
            pen.line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            pen.line(&[(3.0, 16.0), (3.0, 21.0), (21.0, 21.0), (21.0, 16.0)]);
        }
        Icon::Folder => pen.shape(&[
            (2.5, 5.0),
            (9.0, 5.0),
            (11.5, 8.0),
            (21.5, 8.0),
            (21.5, 20.0),
            (2.5, 20.0),
        ]),
        Icon::Refresh => {
            pen.arc((12.0, 12.0), 9.0, 0.0, 318.0);
            pen.line(&[(19.3, 1.8), (19.3, 6.6), (14.5, 6.6)]);
        }
        Icon::Gear | Icon::Preferences => {
            for (y, knob) in [(5.0, 8.5), (12.0, 16.0), (19.0, 10.5)] {
                pen.line(&[(2.5, y), (knob - 2.7, y)]);
                pen.line(&[(knob + 2.7, y), (21.5, y)]);
                pen.circle((knob, y), 2.5);
            }
        }
        Icon::Play => {
            let points = [(6.5, 3.0), (20.5, 12.0), (6.5, 21.0)].map(|p| pen.at(p));
            // The line around it rounds the corners.
            painter.add(Shape::convex_polygon(points.to_vec(), color, Stroke::new(unit * 1.6, color)));
        }
        Icon::ChevronRight => pen.line(&[(9.0, 5.0), (16.0, 12.0), (9.0, 19.0)]),
        Icon::ChevronLeft => pen.line(&[(15.0, 5.0), (8.0, 12.0), (15.0, 19.0)]),
        Icon::ChevronDown => pen.line(&[(5.0, 9.0), (12.0, 16.0), (19.0, 9.0)]),
        Icon::Trash => {
            pen.line(&[(3.0, 6.0), (21.0, 6.0)]);
            pen.line(&[(8.5, 6.0), (8.5, 2.5), (15.5, 2.5), (15.5, 6.0)]);
            pen.line(&[(5.0, 6.0), (6.2, 21.5), (17.8, 21.5), (19.0, 6.0)]);
            pen.line(&[(10.0, 11.0), (10.0, 17.0)]);
            pen.line(&[(14.0, 11.0), (14.0, 17.0)]);
        }
        Icon::ArrowUp => {
            pen.line(&[(12.0, 20.0), (12.0, 4.0)]);
            pen.line(&[(5.0, 11.0), (12.0, 4.0), (19.0, 11.0)]);
        }
        Icon::ArrowDown => {
            pen.line(&[(12.0, 4.0), (12.0, 20.0)]);
            pen.line(&[(5.0, 13.0), (12.0, 20.0), (19.0, 13.0)]);
        }
        Icon::Sun => {
            pen.circle((12.0, 12.0), 4.5);
            for i in 0..8 {
                let (sin, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                pen.line(&[
                    (12.0 + cos * 8.3, 12.0 + sin * 8.3),
                    (12.0 + cos * 10.8, 12.0 + sin * 10.8),
                ]);
            }
        }
        Icon::Moon => {
            // A crescent: a circle with an equal circle cut from its upper right.
            let half = 1.16_f32.to_degrees();
            pen.arc((12.0, 12.0), 9.5, -45.0 + half, 315.0 - half);
            let shift = 9.5 * 0.8 * std::f32::consts::FRAC_1_SQRT_2;
            pen.arc((12.0 + shift, 12.0 - shift), 9.5, 135.0 - half, 135.0 + half);
        }
        Icon::Star | Icon::StarFilled => {
            let points: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::PI / 5.0);
                    let radius = if i % 2 == 0 { 10.5 } else { 4.9 };
                    (12.0 + angle.cos() * radius, 12.8 + angle.sin() * radius)
                })
                .collect();
            if icon == Icon::StarFilled {
                // Triangles from the middle, because a star is not convex.
                let mut mesh = Mesh::default();
                mesh.colored_vertex(pen.at((12.0, 12.8)), color);
                for &point in &points {
                    mesh.colored_vertex(pen.at(point), color);
                }
                for i in 0..10u32 {
                    mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % 10));
                }
                painter.add(Shape::mesh(mesh));
            }
            pen.shape(&points);
        }
        Icon::Search => {
            pen.circle((10.5, 10.5), 7.5);
            pen.line(&[(16.0, 16.0), (21.5, 21.5)]);
        }
        Icon::SidebarToggle => {
            pen.rect((3.0, 3.5), (21.0, 20.5), 3.0);
            pen.line(&[(9.0, 3.5), (9.0, 20.5)]);
        }
        Icon::DataTree => {
            pen.rect((8.0, 8.0), (21.5, 21.5), 2.5);
            pen.line(&[(4.5, 16.0), (2.5, 16.0), (2.5, 2.5), (16.0, 2.5), (16.0, 4.5)]);
        }
        Icon::CompactView => {
            for y in [6.0, 12.0, 18.0] {
                pen.line(&[(3.0, y), (21.0, y)]);
            }
        }
        Icon::CardView => {
            pen.rect((3.0, 3.5), (21.0, 10.0), 2.0);
            pen.rect((3.0, 14.0), (21.0, 20.5), 2.0);
        }
        Icon::Help => {
            pen.circle((12.0, 12.0), 9.8);
            pen.circle((12.0, 12.0), 3.9);
            for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                pen.line(&[(12.0 + x * 2.8, 12.0 + y * 2.8), (12.0 + x * 6.9, 12.0 + y * 6.9)]);
            }
        }
        Icon::Power => {
            pen.arc((12.0, 13.0), 8.5, -50.0, 230.0);
            pen.line(&[(12.0, 2.5), (12.0, 12.0)]);
        }
        Icon::Save => {
            pen.shape(&[(3.0, 3.0), (16.5, 3.0), (21.0, 7.5), (21.0, 21.0), (3.0, 21.0)]);
            pen.line(&[(7.5, 3.0), (7.5, 8.5), (14.5, 8.5)]);
            pen.line(&[(7.0, 21.0), (7.0, 13.5), (17.0, 13.5), (17.0, 21.0)]);
        }
        Icon::History => {
            pen.arc((12.5, 12.0), 9.0, -150.0, 150.0);
            pen.line(&[(3.2, 2.8), (3.2, 7.8), (8.2, 7.8)]);
            pen.line(&[(12.5, 7.0), (12.5, 12.3), (16.0, 14.3)]);
        }
        Icon::Shield => {
            pen.shape(&[
                (12.0, 2.0),
                (20.5, 5.2),
                (20.0, 13.5),
                (17.0, 18.4),
                (12.0, 22.0),
                (7.0, 18.4),
                (4.0, 13.5),
                (3.5, 5.2),
            ]);
            pen.line(&[(8.5, 12.0), (11.2, 14.7), (15.8, 9.3)]);
        }
        Icon::Gauge => {
            pen.arc((12.0, 14.5), 9.8, 160.0, 380.0);
            pen.line(&[(12.0, 14.5), (16.0, 9.3)]);
            pen.dot((12.0, 14.5), 1.8);
        }
        Icon::Gamepad => {
            pen.rect((2.0, 6.0), (22.0, 18.5), 6.0);
            pen.line(&[(6.0, 12.2), (10.4, 12.2)]);
            pen.line(&[(8.2, 10.0), (8.2, 14.4)]);
            pen.dot((15.0, 13.7), 1.4);
            pen.dot((18.0, 10.7), 1.4);
        }
        Icon::Document => {
            pen.shape(&[(4.5, 2.0), (14.0, 2.0), (19.5, 7.5), (19.5, 22.0), (4.5, 22.0)]);
            pen.line(&[(14.0, 2.0), (14.0, 7.5), (19.5, 7.5)]);
            pen.line(&[(8.5, 13.0), (15.5, 13.0)]);
            pen.line(&[(8.5, 17.0), (13.5, 17.0)]);
        }
        Icon::Check => pen.line(&[(4.5, 12.8), (9.7, 18.0), (19.5, 6.8)]),
        Icon::Cross => {
            pen.line(&[(6.0, 6.0), (18.0, 18.0)]);
            pen.line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::More => {
            for x in [5.0, 12.0, 19.0] {
                pen.dot((x, 12.0), 1.9);
            }
        }
    }
}
