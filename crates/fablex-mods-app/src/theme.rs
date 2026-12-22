//! Unified **Albion Dark (Obsidian & Emerald)** and **Albion Light (Warm Parchment & Forest)**
//! design system plus crisp vector UI primitives for `Fable Mod Manager` / `FableExt Mods`.

use egui::epaint::Shadow;
use egui::{
    pos2, vec2, Align2, Color32, Context, CornerRadius, FontFamily, FontId, Margin, Mesh, Painter,
    Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, TextStyle, Theme, Ui, Vec2,
    WidgetInfo,
};

use crate::mod_formats::ModFormatTag;

/// Selectable list row density for the mod library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewDensity {
    /// Rich 2-row cards with emblem avatars, format pills, and metadata (default).
    #[default]
    Comfortable,
    /// Dense MO2/Gale single-line rows optimized for 50–200+ mod lists.
    Compact,
}

impl ViewDensity {
    /// Toggles between [`ViewDensity::Comfortable`] and [`ViewDensity::Compact`].
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Comfortable => Self::Compact,
            Self::Compact => Self::Comfortable,
        }
    }

    /// Canonical lowercase storage key (`"comfortable"` or `"compact"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }

    /// Parses `"comfortable"` or `"compact"` (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "comfortable" => Some(Self::Comfortable),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }
}

/// Selectable visual theme for `Fable Mod Manager`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeMode {
    /// Deep obsidian-teal and luminous emerald (default).
    #[default]
    Dark,
    /// Warm Albion parchment and deep forest emerald.
    Light,
}

impl ThemeMode {
    /// Toggles between [`ThemeMode::Dark`] and [`ThemeMode::Light`].
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    /// Canonical lowercase storage key (`"dark"` or `"light"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    /// Parses `"dark"` or `"light"` (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

/// Selectable UI zoom/scale preset for 4K displays, ultrawides, and Windows handhelds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UiScale {
    /// 90% compact zoom.
    Compact90,
    /// 100% native scale (default).
    #[default]
    Default100,
    /// 110% comfortable zoom.
    Comfort110,
    /// 125% large zoom for HiDPI / handhelds.
    Large125,
}

impl UiScale {
    /// All scale presets in ascending order.
    pub const ALL: [Self; 4] = [
        Self::Compact90,
        Self::Default100,
        Self::Comfort110,
        Self::Large125,
    ];

    /// Human-friendly label (`"90%"`, `"100%"`, `"110%"`, `"125%"`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact90 => "90%",
            Self::Default100 => "100%",
            Self::Comfort110 => "110%",
            Self::Large125 => "125%",
        }
    }

    /// Canonical storage key.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compact90 => "90",
            Self::Default100 => "100",
            Self::Comfort110 => "110",
            Self::Large125 => "125",
        }
    }

    /// Parses a persisted scale key.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().trim_end_matches('%') {
            "90" => Some(Self::Compact90),
            "100" => Some(Self::Default100),
            "110" => Some(Self::Comfort110),
            "125" => Some(Self::Large125),
            _ => None,
        }
    }

    /// Multiplicative zoom factor passed to `egui::Context::set_zoom_factor`.
    #[must_use]
    pub const fn factor(self) -> f32 {
        match self {
            Self::Compact90 => 0.9,
            Self::Default100 => 1.0,
            Self::Comfort110 => 1.1,
            Self::Large125 => 1.25,
        }
    }
}

/// Curated macOS / Material You-style accent colors for `Fable Mod Manager`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AccentColor {
    /// Albion botanical emerald (default).
    #[default]
    Emerald,
    /// Guild Master warm gold.
    Gold,
    /// Bowerstone Spire sapphire blue.
    Sapphire,
    /// Will-user amethyst violet.
    Amethyst,
    /// Albion crimson rose.
    Rose,
}

impl AccentColor {
    /// All available accent presets in display order.
    pub const ALL: [Self; 5] = [
        Self::Emerald,
        Self::Gold,
        Self::Sapphire,
        Self::Amethyst,
        Self::Rose,
    ];

    /// Human-friendly display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Emerald => "Albion Emerald",
            Self::Gold => "Guild Gold",
            Self::Sapphire => "Spire Sapphire",
            Self::Amethyst => "Will Amethyst",
            Self::Rose => "Crimson Rose",
        }
    }

    /// Canonical lowercase storage key.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Emerald => "emerald",
            Self::Gold => "gold",
            Self::Sapphire => "sapphire",
            Self::Amethyst => "amethyst",
            Self::Rose => "rose",
        }
    }

    /// Parses a persisted accent color key (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "emerald" => Some(Self::Emerald),
            "gold" => Some(Self::Gold),
            "sapphire" => Some(Self::Sapphire),
            "amethyst" => Some(Self::Amethyst),
            "rose" => Some(Self::Rose),
            _ => None,
        }
    }

    /// Representative swatch color for visual color pickers.
    #[must_use]
    pub const fn swatch(self) -> Color32 {
        match self {
            Self::Emerald => Color32::from_rgb(24, 178, 138),
            Self::Gold => Color32::from_rgb(224, 166, 52),
            Self::Sapphire => Color32::from_rgb(56, 138, 240),
            Self::Amethyst => Color32::from_rgb(154, 108, 238),
            Self::Rose => Color32::from_rgb(226, 86, 114),
        }
    }
}

/// Active color tokens resolved from [`ThemeMode`] and [`AccentColor`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) is_dark: bool,
    pub(crate) bg_deep: Color32,
    pub(crate) bg_panel: Color32,
    pub(crate) bg_card: Color32,
    pub(crate) bg_card_hover: Color32,
    pub(crate) bg_card_selected: Color32,
    pub(crate) bg_input: Color32,
    pub(crate) bg_modal: Color32,
    pub(crate) border_subtle: Color32,
    pub(crate) border_strong: Color32,
    pub(crate) text_primary: Color32,
    pub(crate) text_secondary: Color32,
    pub(crate) text_muted: Color32,
    pub(crate) accent: Color32,
    pub(crate) accent_hover: Color32,
    pub(crate) accent_highlight: Color32,
    pub(crate) accent_soft: Color32,
    pub(crate) gold: Color32,
    pub(crate) gold_soft: Color32,
    pub(crate) coral: Color32,
    pub(crate) coral_soft: Color32,
    pub(crate) blue: Color32,
    pub(crate) blue_soft: Color32,
    pub(crate) purple: Color32,
    pub(crate) purple_soft: Color32,
}

/// Returns the complete Apple HIG / Material 3 [`Palette`] for `mode` and `accent`.
#[must_use]
pub(crate) fn palette(mode: ThemeMode, accent: AccentColor) -> Palette {
    match mode {
        ThemeMode::Dark => {
            let (acc, acc_hov, acc_hi, acc_soft, card_sel) = match accent {
                AccentColor::Emerald => (
                    Color32::from_rgb(22, 168, 132),
                    Color32::from_rgb(32, 190, 150),
                    Color32::from_rgb(94, 234, 194),
                    Color32::from_rgba_unmultiplied(22, 168, 132, 36),
                    Color32::from_rgb(22, 37, 39),
                ),
                AccentColor::Gold => (
                    Color32::from_rgb(206, 152, 42),
                    Color32::from_rgb(224, 170, 56),
                    Color32::from_rgb(246, 206, 114),
                    Color32::from_rgba_unmultiplied(214, 160, 48, 38),
                    Color32::from_rgb(38, 34, 26),
                ),
                AccentColor::Sapphire => (
                    Color32::from_rgb(48, 128, 232),
                    Color32::from_rgb(68, 146, 246),
                    Color32::from_rgb(132, 194, 255),
                    Color32::from_rgba_unmultiplied(56, 138, 240, 40),
                    Color32::from_rgb(24, 33, 46),
                ),
                AccentColor::Amethyst => (
                    Color32::from_rgb(138, 92, 224),
                    Color32::from_rgb(156, 112, 238),
                    Color32::from_rgb(198, 168, 252),
                    Color32::from_rgba_unmultiplied(146, 100, 232, 40),
                    Color32::from_rgb(32, 28, 44),
                ),
                AccentColor::Rose => (
                    Color32::from_rgb(214, 72, 102),
                    Color32::from_rgb(232, 92, 120),
                    Color32::from_rgb(252, 152, 172),
                    Color32::from_rgba_unmultiplied(220, 78, 108, 40),
                    Color32::from_rgb(41, 27, 33),
                ),
            };
            Palette {
                is_dark: true,
                bg_deep: Color32::from_rgb(13, 16, 21),
                bg_panel: Color32::from_rgb(18, 22, 29),
                bg_card: Color32::from_rgb(24, 29, 38),
                bg_card_hover: Color32::from_rgb(31, 37, 48),
                bg_card_selected: card_sel,
                bg_input: Color32::from_rgb(15, 19, 25),
                bg_modal: Color32::from_rgb(22, 27, 36),
                border_subtle: Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                border_strong: Color32::from_rgba_unmultiplied(255, 255, 255, 38),
                text_primary: Color32::from_rgb(241, 245, 249),
                text_secondary: Color32::from_rgb(154, 166, 182),
                text_muted: Color32::from_rgb(104, 117, 134),
                accent: acc,
                accent_hover: acc_hov,
                accent_highlight: acc_hi,
                accent_soft: acc_soft,
                gold: Color32::from_rgb(242, 196, 102),
                gold_soft: Color32::from_rgb(46, 37, 22),
                coral: Color32::from_rgb(246, 126, 132),
                coral_soft: Color32::from_rgb(52, 26, 30),
                blue: Color32::from_rgb(122, 188, 250),
                blue_soft: Color32::from_rgb(24, 38, 56),
                purple: Color32::from_rgb(192, 158, 250),
                purple_soft: Color32::from_rgb(38, 30, 56),
            }
        }
        ThemeMode::Light => {
            let (acc, acc_hov, acc_hi, acc_soft, card_sel) = match accent {
                AccentColor::Emerald => (
                    Color32::from_rgb(14, 142, 110),
                    Color32::from_rgb(11, 122, 94),
                    Color32::from_rgb(10, 118, 90),
                    Color32::from_rgb(224, 245, 238),
                    Color32::from_rgb(238, 249, 245),
                ),
                AccentColor::Gold => (
                    Color32::from_rgb(176, 116, 14),
                    Color32::from_rgb(154, 98, 10),
                    Color32::from_rgb(148, 94, 10),
                    Color32::from_rgb(252, 241, 214),
                    Color32::from_rgb(254, 248, 234),
                ),
                AccentColor::Sapphire => (
                    Color32::from_rgb(28, 106, 218),
                    Color32::from_rgb(20, 88, 192),
                    Color32::from_rgb(22, 92, 198),
                    Color32::from_rgb(226, 239, 254),
                    Color32::from_rgb(239, 246, 255),
                ),
                AccentColor::Amethyst => (
                    Color32::from_rgb(116, 68, 202),
                    Color32::from_rgb(98, 54, 178),
                    Color32::from_rgb(102, 56, 184),
                    Color32::from_rgb(238, 230, 253),
                    Color32::from_rgb(246, 242, 254),
                ),
                AccentColor::Rose => (
                    Color32::from_rgb(198, 46, 82),
                    Color32::from_rgb(176, 36, 68),
                    Color32::from_rgb(178, 38, 70),
                    Color32::from_rgb(253, 229, 235),
                    Color32::from_rgb(255, 242, 245),
                ),
            };
            Palette {
                is_dark: false,
                bg_deep: Color32::from_rgb(244, 244, 246),
                bg_panel: Color32::from_rgb(251, 251, 252),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_card_hover: Color32::from_rgb(248, 249, 251),
                bg_card_selected: card_sel,
                bg_input: Color32::from_rgb(236, 238, 242),
                bg_modal: Color32::from_rgb(255, 255, 255),
                border_subtle: Color32::from_rgba_unmultiplied(15, 23, 42, 18),
                border_strong: Color32::from_rgba_unmultiplied(15, 23, 42, 38),
                text_primary: Color32::from_rgb(21, 26, 35),
                text_secondary: Color32::from_rgb(82, 93, 108),
                text_muted: Color32::from_rgb(131, 141, 155),
                accent: acc,
                accent_hover: acc_hov,
                accent_highlight: acc_hi,
                accent_soft: acc_soft,
                gold: Color32::from_rgb(166, 104, 10),
                gold_soft: Color32::from_rgb(253, 242, 214),
                coral: Color32::from_rgb(196, 48, 56),
                coral_soft: Color32::from_rgb(253, 231, 233),
                blue: Color32::from_rgb(28, 104, 184),
                blue_soft: Color32::from_rgb(226, 240, 254),
                purple: Color32::from_rgb(112, 66, 188),
                purple_soft: Color32::from_rgb(239, 230, 254),
            }
        }
    }
}

/// Crisp vector icons drawn natively with `egui::Painter`.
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
    ChangeFolder,
    Refresh,
    Gear,
    Play,
    ChevronRight,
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
}

/// Applies the selected [`ThemeMode`], [`AccentColor`], and Apple/Google typography scale onto `ctx`.
pub(crate) fn apply_albion_theme(ctx: &Context, mode: ThemeMode, accent: AccentColor) {
    let p = palette(mode, accent);
    let egui_theme = if p.is_dark { Theme::Dark } else { Theme::Light };
    ctx.set_theme(egui_theme);
    ctx.style_mut_of(egui_theme, |style| {
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(19.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Body,
            FontId::new(13.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.2, FontFamily::Monospace),
        );

        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(11.0, 5.5);
        style.spacing.window_margin = Margin::same(18);
        style.spacing.menu_margin = Margin::same(10);
        style.spacing.interact_size = vec2(30.0, 27.0);
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 5.0;
        style.spacing.scroll.bar_outer_margin = 2.0;

        let mut v = if p.is_dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.override_text_color = Some(p.text_primary);
        v.panel_fill = p.bg_deep;
        v.window_fill = p.bg_modal;
        v.window_corner_radius = CornerRadius::same(14);
        v.window_stroke = Stroke::new(1.0, p.border_strong);
        v.window_shadow = Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 2,
            color: Color32::from_black_alpha(if p.is_dark { 155 } else { 34 }),
        };
        v.popup_shadow = Shadow {
            offset: [0, 8],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(if p.is_dark { 130 } else { 26 }),
        };
        v.extreme_bg_color = p.bg_input;
        v.faint_bg_color = p.bg_card;
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, p.accent_highlight);
        v.hyperlink_color = p.accent_highlight;
        v.warn_fg_color = p.gold;
        v.error_fg_color = p.coral;

        v.widgets.noninteractive.bg_fill = p.bg_panel;
        v.widgets.noninteractive.weak_bg_fill = p.bg_card;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(8);

        v.widgets.inactive.bg_fill = p.bg_card;
        v.widgets.inactive.weak_bg_fill = if p.is_dark {
            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
        } else {
            Color32::from_rgba_unmultiplied(15, 23, 42, 10)
        };
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
        v.widgets.inactive.corner_radius = CornerRadius::same(8);

        v.widgets.hovered.bg_fill = p.bg_card_hover;
        v.widgets.hovered.weak_bg_fill = p.bg_card_hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
        v.widgets.hovered.fg_stroke = Stroke::new(1.2, p.text_primary);
        v.widgets.hovered.corner_radius = CornerRadius::same(8);
        v.widgets.hovered.expansion = 0.0;

        v.widgets.active.bg_fill = p.accent;
        v.widgets.active.weak_bg_fill = p.accent;
        v.widgets.active.bg_stroke = Stroke::NONE;
        v.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        v.widgets.active.corner_radius = CornerRadius::same(8);
        v.widgets.active.expansion = 0.0;

        v.widgets.open.bg_fill = p.bg_card_selected;
        v.widgets.open.weak_bg_fill = p.bg_card_selected;
        v.widgets.open.bg_stroke = Stroke::new(1.0, p.accent.linear_multiply(0.6));
        v.widgets.open.fg_stroke = Stroke::new(1.0, p.text_primary);
        v.widgets.open.corner_radius = CornerRadius::same(8);

        style.visuals = v;
    });
}

/// Returns an elevated Apple/Material tonal card [`egui::Frame`] (diffused shadow in Light mode,
/// crisp hairline elevation in Dark mode).
pub(crate) fn card_frame(p: &Palette, selected: bool, radius: u8) -> egui::Frame {
    let mut f = egui::Frame::new()
        .fill(if selected {
            p.bg_card_selected
        } else {
            p.bg_card
        })
        .stroke(if selected {
            Stroke::new(1.4, p.accent.linear_multiply(0.8))
        } else {
            Stroke::new(1.0, p.border_subtle)
        })
        .corner_radius(CornerRadius::same(radius));
    if !p.is_dark {
        f = f.shadow(Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: Color32::from_black_alpha(if selected { 18 } else { 11 }),
        });
    }
    f
}

/// Renders a macOS System Settings-style colorful segmented horizontal storage bar with legend.
pub(crate) fn paint_storage_bar(
    ui: &mut Ui,
    p: &Palette,
    segments: &[(&str, u64, Color32)],
    total_label: &str,
) {
    let total: u64 = segments.iter().map(|(_, b, _)| *b).sum();
    let w = ui.available_width().max(120.0);
    let (bar_rect, _) = ui.allocate_exact_size(vec2(w, 12.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(bar_rect, CornerRadius::same(6), p.bg_input);

    if total > 0 {
        let mut x = bar_rect.left();
        let usable = bar_rect.width();
        let active_segs: Vec<&(&str, u64, Color32)> =
            segments.iter().filter(|(_, b, _)| *b > 0).collect();
        for (idx, (_, bytes, col)) in active_segs.iter().enumerate() {
            let frac = (*bytes as f64 / total as f64) as f32;
            let seg_w = if idx + 1 == active_segs.len() {
                (bar_rect.right() - x).max(0.0)
            } else {
                (usable * frac).max(6.0).min((bar_rect.right() - x).max(0.0))
            };
            if seg_w >= 2.0 {
                let seg_rect = Rect::from_min_size(
                    pos2(x, bar_rect.top()),
                    vec2((seg_w - 1.5).max(2.0), bar_rect.height()),
                );
                let cr = CornerRadius {
                    nw: if idx == 0 { 6 } else { 2 },
                    sw: if idx == 0 { 6 } else { 2 },
                    ne: if idx + 1 == active_segs.len() { 6 } else { 2 },
                    se: if idx + 1 == active_segs.len() { 6 } else { 2 },
                };
                painter.rect_filled(seg_rect, cr, *col);
                x += seg_w;
            }
        }
    }

    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for (name, bytes, col) in segments {
            if *bytes == 0 {
                continue;
            }
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.8, *col);
            ui.label(
                egui::RichText::new(format!("{name} ({})", crate::mod_insights::format_bytes(*bytes)))
                    .size(11.5)
                    .color(p.text_secondary),
            );
            ui.add_space(6.0);
        }
        if !total_label.is_empty() {
            ui.label(
                egui::RichText::new(format!("Total: {total_label}"))
                    .size(11.5)
                    .strong()
                    .color(p.text_primary),
            );
        }
    });
}

/// Floating bottom-right toast item displayed above the workspace without shifting layout.
#[derive(Debug, Clone)]
pub(crate) struct ToastItem {
    pub(crate) id: u64,
    pub(crate) is_error: bool,
    pub(crate) message: String,
    pub(crate) can_undo: bool,
}

/// User interaction returned from [`paint_toast_stack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastAction {
    None,
    Dismiss(u64),
    Undo(u64),
}

/// Paints a sleek floating bottom-right toast notification stack (never causes layout shifts!).
pub(crate) fn paint_toast_stack(
    ctx: &Context,
    p: &Palette,
    toasts: &[ToastItem],
) -> ToastAction {
    if toasts.is_empty() {
        return ToastAction::None;
    }
    let mut action = ToastAction::None;
    egui::Area::new(egui::Id::unique("fmm_toast_stack"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -38.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(370.0);
            for toast in toasts.iter().rev().take(3) {
                let (stripe_col, bg_col, text_col) = if toast.is_error {
                    (p.coral, p.bg_modal, p.coral)
                } else {
                    (p.accent_highlight, p.bg_modal, p.text_primary)
                };
                let frame_resp = egui::Frame::new()
                    .fill(bg_col)
                    .stroke(Stroke::new(1.0, stripe_col.linear_multiply(0.55)))
                    .corner_radius(CornerRadius::same(9))
                    .shadow(Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 1,
                        color: Color32::from_black_alpha(if p.is_dark { 145 } else { 36 }),
                    })
                    .inner_margin(Margin {
                        left: 14,
                        right: 10,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(&toast.message)
                                    .size(12.5)
                                    .color(text_col),
                            );
                            if toast.can_undo
                                && ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("Undo")
                                                .size(11.5)
                                                .strong()
                                                .color(p.accent_highlight),
                                        )
                                        .fill(p.accent_soft)
                                        .stroke(Stroke::new(1.0, p.accent)),
                                    )
                                    .clicked()
                            {
                                action = ToastAction::Undo(toast.id);
                            }
                            if ui.small_button("Dismiss").clicked() {
                                action = ToastAction::Dismiss(toast.id);
                            }
                        });
                    })
                    .response;
                let r = frame_resp.rect;
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(r.left() + 2.0, r.top() + 6.0), pos2(r.left() + 5.0, r.bottom() - 6.0)),
                    CornerRadius::same(2),
                    stripe_col,
                );
                ui.add_space(5.0);
            }
        });
    action
}

/// Curated Albion category header accent color presets.
pub(crate) const CATEGORY_COLOR_KEYS: [&str; 6] =
    ["emerald", "gold", "blue", "purple", "coral", "slate"];

/// Resolves a category color key (`"emerald"`, `"gold"`, `"blue"`, `"purple"`, `"coral"`, `"slate"`)
/// into the active [`Palette`]'s foreground & subtle background tint.
#[must_use]
pub(crate) fn category_colors(p: &Palette, key: Option<&str>) -> (Color32, Color32) {
    match key {
        Some(k) if k.eq_ignore_ascii_case("gold") => (p.gold, p.gold_soft),
        Some(k) if k.eq_ignore_ascii_case("blue") => (p.blue, p.blue_soft),
        Some(k) if k.eq_ignore_ascii_case("purple") => (p.purple, p.purple_soft),
        Some(k) if k.eq_ignore_ascii_case("coral") => (p.coral, p.coral_soft),
        Some(k) if k.eq_ignore_ascii_case("slate") => (p.text_secondary, p.bg_card),
        _ => (p.accent_highlight, p.accent_soft),
    }
}

/// Paints a crisp rounded visual avatar tile representing a mod's primary format/authoring tier.
pub(crate) fn draw_mod_emblem(
    painter: &Painter,
    rect: Rect,
    p: &Palette,
    primary_tag: Option<ModFormatTag>,
    enabled: bool,
) {
    let (fg_base, bg_base) = match primary_tag {
        Some(ModFormatTag::NativeDll) => (p.coral, p.coral_soft),
        Some(ModFormatTag::Assets) => (p.gold, p.gold_soft),
        Some(ModFormatTag::Patch) => (p.purple, p.purple_soft),
        Some(ModFormatTag::Lua) => (p.blue, p.blue_soft),
        Some(ModFormatTag::Configurable) | None => (p.accent_highlight, p.accent_soft),
    };
    let (fg, bg, stroke_col) = if enabled {
        (fg_base, bg_base, fg_base.linear_multiply(0.45))
    } else {
        (p.text_muted, p.bg_deep, p.border_subtle)
    };
    painter.rect(
        rect,
        CornerRadius::same(7),
        bg,
        Stroke::new(1.0, stroke_col),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(rect.width() * 0.24);
    let s = Stroke::new(1.5, fg);
    let c = inner.center();
    let w = inner.width();
    let h = inner.height();
    match primary_tag {
        Some(ModFormatTag::Lua) => {
            // Crisp `< >` script glyph
            painter.line_segment(
                [pos2(c.x - w * 0.14, inner.top() + h * 0.15), pos2(inner.left(), c.y)],
                s,
            );
            painter.line_segment(
                [pos2(inner.left(), c.y), pos2(c.x - w * 0.14, inner.bottom() - h * 0.15)],
                s,
            );
            painter.line_segment(
                [pos2(c.x + w * 0.14, inner.top() + h * 0.15), pos2(inner.right(), c.y)],
                s,
            );
            painter.line_segment(
                [pos2(inner.right(), c.y), pos2(c.x + w * 0.14, inner.bottom() - h * 0.15)],
                s,
            );
        }
        Some(ModFormatTag::Assets) => {
            // Faceted crystal diamond glyph
            let pts = vec![
                pos2(c.x, inner.top()),
                pos2(inner.right(), c.y),
                pos2(c.x, inner.bottom()),
                pos2(inner.left(), c.y),
            ];
            painter.add(Shape::closed_line(pts, s));
            painter.line_segment([pos2(inner.left(), c.y), pos2(inner.right(), c.y)], Stroke::new(1.0, fg.linear_multiply(0.65)));
        }
        Some(ModFormatTag::Patch) => {
            // Layered patch bars (`+` / `~`)
            painter.line_segment([pos2(c.x, inner.top() + h * 0.1), pos2(c.x, c.y + h * 0.05)], s);
            painter.line_segment([pos2(c.x - w * 0.25, inner.top() + h * 0.32), pos2(c.x + w * 0.25, inner.top() + h * 0.32)], s);
            painter.line_segment([pos2(inner.left() + w * 0.15, inner.bottom() - h * 0.16), pos2(inner.right() - w * 0.15, inner.bottom() - h * 0.16)], s);
        }
        Some(ModFormatTag::NativeDll) => {
            // Micro-chip square with pins
            let chip = inner.shrink(w * 0.16);
            painter.rect_stroke(chip, CornerRadius::same(2), s, StrokeKind::Inside);
            painter.circle_filled(c, 1.8, fg);
        }
        Some(ModFormatTag::Configurable) | None => {
            draw_icon(painter, inner, Icon::Mods, fg);
        }
    }
}

/// Paints a tactile macOS/Linear-style luminous insertion line with end-cap dots while dragging
/// a mod card to reorder.
pub(crate) fn paint_drop_insertion_line(painter: &Painter, card_rect: Rect, p: &Palette) {
    let y = card_rect.top() - 3.0;
    let left = card_rect.left() + 8.0;
    let right = card_rect.right() - 8.0;
    painter.line_segment(
        [pos2(left, y), pos2(right, y)],
        Stroke::new(2.5, p.accent_highlight),
    );
    painter.circle_filled(pos2(left, y), 4.0, p.accent_highlight);
    painter.circle_filled(pos2(right, y), 4.0, p.accent_highlight);
}

/// Paints a smooth dark scrim behind any open modal dialog.
pub(crate) fn paint_modal_scrim(ctx: &Context, p: &Palette) {
    let rect = ctx.content_rect();
    let alpha = if p.is_dark { 165 } else { 95 };
    egui::Area::new(egui::Id::unique("fmm_modal_scrim"))
        .fixed_pos(rect.min)
        .order(egui::Order::Middle)
        .interactable(false)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(6, 12, 15, alpha));
        });
}

/// Paints a live emerald drag-and-drop overlay whenever files are hovered over the window.
pub(crate) fn paint_drop_overlay(ctx: &Context, p: &Palette, count: usize) {
    let rect = ctx.content_rect();
    egui::Area::new(egui::Id::unique("fmm_drop_overlay"))
        .fixed_pos(rect.min)
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                0.0,
                Color32::from_rgba_unmultiplied(10, 26, 28, if p.is_dark { 205 } else { 180 }),
            );
            let inner = rect.shrink(28.0);
            painter.rect(
                inner,
                CornerRadius::same(16),
                Color32::from_rgba_unmultiplied(34, 152, 128, 36),
                Stroke::new(2.0, Color32::from_rgb(144, 228, 198)),
                StrokeKind::Inside,
            );
            let title = if count == 1 {
                "Drop 1 item to stage & preview".to_owned()
            } else {
                format!("Drop {count} items to stage & preview")
            };
            painter.text(
                pos2(inner.center().x, inner.center().y - 12.0),
                Align2::CENTER_CENTER,
                title,
                FontId::new(20.0, FontFamily::Proportional),
                Color32::WHITE,
            );
            painter.text(
                pos2(inner.center().x, inner.center().y + 18.0),
                Align2::CENTER_CENTER,
                "Supports mod .zip archives, unpacked folders, and fablex-ids.json tables",
                FontId::new(13.5, FontFamily::Proportional),
                Color32::from_rgb(190, 238, 222),
            );
        });
}

/// Renders a sleek borderless Material 3 / Apple HIG tonal pill badge.
pub(crate) fn badge_pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(11.0).strong().color(fg));
        });
}

/// Renders an animated pill toggle switch (`34×18`) with full AccessKit `CheckBox` semantics.
pub(crate) fn pill_toggle(
    ui: &mut Ui,
    p: &Palette,
    on: &mut bool,
    accessible_label: &str,
) -> Response {
    let desired = vec2(34.0, 18.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, accessible_label)
    });

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let radius = rect.height() * 0.5;
        let off_track = if p.is_dark {
            Color32::from_rgb(33, 50, 60)
        } else {
            Color32::from_rgb(202, 196, 184)
        };
        let track_fill = lerp_color(
            off_track,
            if response.hovered() {
                p.accent_hover
            } else {
                p.accent
            },
            how_on,
        );
        let border_col = lerp_color(
            if response.hovered() {
                p.border_strong
            } else {
                p.border_subtle
            },
            p.accent_highlight,
            how_on * 0.65,
        );
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(radius as u8),
            track_fill,
            Stroke::new(1.0, border_col),
            StrokeKind::Inside,
        );
        let knob_r = radius - 3.0;
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let knob_col = if p.is_dark {
            lerp_color(p.text_secondary, Color32::WHITE, how_on)
        } else {
            Color32::WHITE
        };
        painter.circle_filled(pos2(knob_x, rect.center().y), knob_r, knob_col);
    }

    response
}

/// Renders an animated pill toggle paired with its visible text label as one accessible `CheckBox`.
pub(crate) fn labeled_pill_toggle(
    ui: &mut Ui,
    p: &Palette,
    on: &mut bool,
    label: &str,
) -> Response {
    let font_id = TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_id, p.text_primary);
    let pill_w: f32 = 34.0;
    let pill_h: f32 = 18.0;
    let gap: f32 = 8.0;
    let total_w = pill_w + gap + galley.size().x;
    let total_h = pill_h.max(galley.size().y).max(22.0);

    let (rect, mut response) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, label));

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let pill_rect = Rect::from_min_size(
            pos2(rect.left(), rect.center().y - pill_h * 0.5),
            vec2(pill_w, pill_h),
        );
        let radius = pill_h * 0.5;
        let off_track = if p.is_dark {
            Color32::from_rgb(33, 50, 60)
        } else {
            Color32::from_rgb(202, 196, 184)
        };
        let track_fill = lerp_color(
            off_track,
            if response.hovered() {
                p.accent_hover
            } else {
                p.accent
            },
            how_on,
        );
        let border_col = lerp_color(
            if response.hovered() {
                p.border_strong
            } else {
                p.border_subtle
            },
            p.accent_highlight,
            how_on * 0.65,
        );
        let painter = ui.painter();
        painter.rect(
            pill_rect,
            CornerRadius::same(radius as u8),
            track_fill,
            Stroke::new(1.0, border_col),
            StrokeKind::Inside,
        );
        let knob_r = radius - 3.0;
        let knob_x = egui::lerp(
            (pill_rect.left() + radius)..=(pill_rect.right() - radius),
            how_on,
        );
        let knob_col = if p.is_dark {
            lerp_color(p.text_secondary, Color32::WHITE, how_on)
        } else {
            Color32::WHITE
        };
        painter.circle_filled(pos2(knob_x, pill_rect.center().y), knob_r, knob_col);

        let text_pos = pos2(
            pill_rect.right() + gap,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, p.text_primary);
    }

    response
}

/// Renders a whisper-quiet vector icon button that gently fades in on hover or `emphasize`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn quiet_icon_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    size: f32,
    accessible_label: &str,
    tooltip: &str,
    active: bool,
    danger_hover: bool,
    enabled: bool,
    emphasize: bool,
) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, accessible_label));

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let (fill, fg) = if !enabled {
                (Color32::TRANSPARENT, p.text_muted.linear_multiply(0.22))
            } else if active {
                (p.accent_soft, p.accent_highlight)
            } else if hovered && danger_hover {
                (p.coral_soft, p.coral)
            } else if hovered {
                (p.bg_card_hover, p.text_primary)
            } else if emphasize {
                (Color32::TRANSPARENT, p.text_secondary)
            } else {
                (Color32::TRANSPARENT, p.text_muted.linear_multiply(0.45))
            };

            let painter = ui.painter();
            if fill != Color32::TRANSPARENT {
                painter.rect_filled(rect, CornerRadius::same(7), fill);
            }
            let icon_rect = rect.shrink(size * 0.25);
            draw_icon(painter, icon_rect, icon, fg);
        }

        if enabled {
            response.on_hover_text(tooltip)
        } else {
            response.on_disabled_hover_text(tooltip)
        }
    })
    .inner
}

/// Renders a crisp vector icon button with exact AccessKit label and hover highlight.
#[allow(clippy::too_many_arguments)]
pub(crate) fn icon_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    size: f32,
    accessible_label: &str,
    tooltip: &str,
    active: bool,
    danger_hover: bool,
    enabled: bool,
) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, accessible_label));

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let (fill, stroke_col, fg) = if !enabled {
                (
                    Color32::TRANSPARENT,
                    Color32::TRANSPARENT,
                    p.text_muted.linear_multiply(0.45),
                )
            } else if active {
                (p.accent_soft, p.accent, p.accent_highlight)
            } else if hovered && danger_hover {
                (p.coral_soft, p.coral.linear_multiply(0.75), p.coral)
            } else if hovered {
                (p.bg_card_hover, p.border_strong, p.text_primary)
            } else {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, p.text_secondary)
            };

            let painter = ui.painter();
            painter.rect(
                rect,
                CornerRadius::same(7),
                fill,
                Stroke::new(1.0, stroke_col),
                StrokeKind::Inside,
            );

            if active && size >= 30.0 {
                let bar = Rect::from_min_max(
                    pos2(rect.left() - 4.0, rect.top() + 6.0),
                    pos2(rect.left() - 1.0, rect.bottom() - 6.0),
                );
                painter.rect_filled(bar, CornerRadius::same(2), p.accent_highlight);
            }

            let icon_rect = rect.shrink(size * 0.25);
            draw_icon(painter, icon_rect, icon, fg);
        }

        if enabled {
            response.on_hover_text(tooltip)
        } else {
            response.on_disabled_hover_text(tooltip)
        }
    })
    .inner
}

/// Renders a sidebar navigation item: full labeled pill when `expanded`, or compact vector icon
/// button when collapsed. Preserves the exact AccessKit label `label` in both states.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sidebar_nav_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    tooltip: &str,
    expanded: bool,
    active: bool,
    badge: Option<&str>,
    enabled: bool,
) -> Response {
    if !expanded {
        let sz = if ui.ctx().content_rect().height() < 460.0 {
            21.0
        } else {
            32.0
        };
        return icon_button(ui, p, icon, sz, label, tooltip, active, false, enabled);
    }

    ui.add_enabled_ui(enabled, |ui| {
        let width = ui.available_width().max(120.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 29.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let (fill, fg) = if !enabled {
                (Color32::TRANSPARENT, p.text_muted.linear_multiply(0.45))
            } else if active {
                (p.accent_soft, p.accent_highlight)
            } else if hovered {
                (p.bg_card_hover, p.text_primary)
            } else {
                (Color32::TRANSPARENT, p.text_secondary)
            };

            let painter = ui.painter();
            if fill != Color32::TRANSPARENT {
                painter.rect_filled(rect, CornerRadius::same(8), fill);
            }

            let icon_rect = Rect::from_min_size(
                pos2(rect.left() + 10.0, rect.center().y - 7.5),
                Vec2::splat(15.0),
            );
            draw_icon(painter, icon_rect, icon, fg);

            painter.text(
                pos2(icon_rect.right() + 9.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::new(13.0, FontFamily::Proportional),
                if active { p.text_primary } else { fg },
            );

            if let Some(badge_text) = badge {
                let galley = painter.layout_no_wrap(
                    badge_text.to_owned(),
                    FontId::new(10.5, FontFamily::Proportional),
                    if active {
                        p.accent_highlight
                    } else {
                        p.text_muted
                    },
                );
                let bw = (galley.size().x + 10.0).max(20.0);
                let pill_rect = Rect::from_min_size(
                    pos2(rect.right() - bw - 6.0, rect.center().y - 8.5),
                    vec2(bw, 17.0),
                );
                painter.rect_filled(
                    pill_rect,
                    CornerRadius::same(8),
                    if active { p.bg_panel } else { p.bg_input },
                );
                painter.galley(
                    pos2(
                        pill_rect.center().x - galley.size().x * 0.5,
                        pill_rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    p.text_secondary,
                );
            }
        }

        if enabled {
            response.on_hover_text(tooltip)
        } else {
            response.on_disabled_hover_text(tooltip)
        }
    })
    .inner
}

/// Renders a crisp primary accent button with an optional vector icon and exact AccessKit label.
pub(crate) fn primary_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    disabled_hint: &str,
) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let font_id = TextStyle::Button.resolve(ui.style());
        let text_col = if enabled { Color32::WHITE } else { p.text_muted };
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font_id, text_col);
        let icon_w = if icon.is_some() { 14.0 } else { 0.0 };
        let icon_gap = if icon.is_some() { 6.0 } else { 0.0 };
        let pad_x = 12.0;
        let desired = vec2(pad_x * 2.0 + icon_w + icon_gap + galley.size().x, 29.0);
        let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let fill = if !enabled {
                p.bg_card
            } else if hovered {
                p.accent_hover
            } else {
                p.accent
            };
            let stroke_col = if enabled {
                p.accent_highlight.linear_multiply(if hovered { 0.8 } else { 0.55 })
            } else {
                p.border_subtle
            };
            let painter = ui.painter();
            painter.rect(
                rect,
                CornerRadius::same(7),
                fill,
                Stroke::new(1.0, stroke_col),
                StrokeKind::Inside,
            );

            let mut x = rect.left() + pad_x;
            if let Some(ic) = icon {
                let icon_rect =
                    Rect::from_min_size(pos2(x, rect.center().y - 6.0), Vec2::splat(12.0));
                draw_icon(painter, icon_rect, ic, text_col);
                x += icon_w + icon_gap;
            }
            painter.galley(
                pos2(x, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        }

        if !enabled && !disabled_hint.is_empty() {
            response.on_disabled_hover_text(disabled_hint)
        } else {
            response
        }
    })
    .inner
}

/// Embedded `128×128` RGBA pixels for the official Fable Mod Manager `FM` brand emblem.
const BRAND_LOGO_SIZE: usize = 128;
const BRAND_LOGO_RGBA: &[u8] = include_bytes!("assets/fm_logo_128.rgba");

/// Returns the official Fable Mod Manager `FM` window & taskbar icon for
/// `eframe::egui::ViewportBuilder`.
#[must_use]
pub fn app_window_icon() -> egui::IconData {
    egui::IconData {
        rgba: BRAND_LOGO_RGBA.to_vec(),
        width: BRAND_LOGO_SIZE as u32,
        height: BRAND_LOGO_SIZE as u32,
    }
}

/// Paints the official Fable Mod Manager `FM` brand emblem inside `rect`, caching the GPU
/// texture per [`egui::Context`].
pub(crate) fn draw_brand_logo(ui: &mut Ui, rect: Rect) {
    let tex_id = egui::Id::unique("fmm_fm_brand_logo_texture");
    let ctx = ui.ctx().clone();
    let handle: egui::TextureHandle =
        if let Some(existing) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(tex_id)) {
            existing
        } else {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [BRAND_LOGO_SIZE, BRAND_LOGO_SIZE],
                BRAND_LOGO_RGBA,
            );
            let loaded = ctx.load_texture("fmm_fm_brand_logo", image, egui::TextureOptions::LINEAR);
            ctx.data_mut(|data| data.insert_temp(tex_id, loaded.clone()));
            loaded
        };
    ui.painter().image(
        handle.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// Paints an atmospheric Albion landscape backdrop matching [`ThemeMode`] (twilight dusk in Dark,
/// warm morning parchment hills in Light).
pub(crate) fn paint_albion_backdrop(painter: &Painter, rect: Rect, mode: ThemeMode) {
    let (top_col, mid_col, horizon_col, glow_rgb, far_hill, spire_col, mid_hill, near_hill) =
        match mode {
            ThemeMode::Dark => (
                Color32::from_rgb(10, 20, 26),
                Color32::from_rgb(20, 44, 52),
                Color32::from_rgb(32, 66, 66),
                (236, 192, 102),
                Color32::from_rgb(19, 41, 48),
                Color32::from_rgb(13, 28, 34),
                Color32::from_rgb(14, 29, 36),
                Color32::from_rgb(10, 18, 22),
            ),
            ThemeMode::Light => (
                Color32::from_rgb(236, 231, 219),
                Color32::from_rgb(225, 224, 211),
                Color32::from_rgb(201, 218, 210),
                (234, 184, 92),
                Color32::from_rgb(184, 204, 196),
                Color32::from_rgb(142, 166, 158),
                Color32::from_rgb(166, 188, 179),
                Color32::from_rgb(228, 223, 212),
            ),
        };

    let mut mesh = Mesh::default();
    let horizon_y = rect.top() + rect.height() * 0.66;
    let i0 = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top_col);
    mesh.colored_vertex(rect.right_top(), top_col);
    mesh.colored_vertex(pos2(rect.right(), horizon_y), mid_col);
    mesh.colored_vertex(pos2(rect.left(), horizon_y), mid_col);
    mesh.add_triangle(i0, i0 + 1, i0 + 2);
    mesh.add_triangle(i0, i0 + 2, i0 + 3);

    let i1 = mesh.vertices.len() as u32;
    mesh.colored_vertex(pos2(rect.left(), horizon_y), mid_col);
    mesh.colored_vertex(pos2(rect.right(), horizon_y), mid_col);
    mesh.colored_vertex(rect.right_bottom(), horizon_col);
    mesh.colored_vertex(rect.left_bottom(), horizon_col);
    mesh.add_triangle(i1, i1 + 1, i1 + 2);
    mesh.add_triangle(i1, i1 + 2, i1 + 3);
    painter.add(Shape::mesh(mesh));

    let glow_center = pos2(rect.center().x, rect.top() + rect.height() * 0.60);
    for (radius_mul, alpha) in [(0.48, 14u8), (0.32, 22), (0.18, 30)] {
        let r = rect.width().min(rect.height()) * radius_mul;
        painter.circle_filled(
            glow_center,
            r,
            Color32::from_rgba_unmultiplied(glow_rgb.0, glow_rgb.1, glow_rgb.2, alpha),
        );
    }

    paint_hill_ridge(painter, rect, 0.66, 0.06, 0.0, far_hill);

    let spire_x = rect.left() + rect.width() * 0.84;
    let spire_base_y = rect.top() + rect.height() * 0.70;
    let tower_w = (rect.width() * 0.018).clamp(10.0, 20.0);
    let tower_h = (rect.height() * 0.13).clamp(44.0, 96.0);
    painter.rect_filled(
        Rect::from_min_max(
            pos2(spire_x - tower_w * 0.5, spire_base_y - tower_h),
            pos2(spire_x + tower_w * 0.5, spire_base_y + 18.0),
        ),
        CornerRadius::ZERO,
        spire_col,
    );
    painter.add(Shape::convex_polygon(
        vec![
            pos2(spire_x, spire_base_y - tower_h - tower_w * 1.6),
            pos2(spire_x + tower_w * 0.7, spire_base_y - tower_h + 2.0),
            pos2(spire_x - tower_w * 0.7, spire_base_y - tower_h + 2.0),
        ],
        spire_col,
        Stroke::NONE,
    ));
    painter.circle_filled(
        pos2(spire_x, spire_base_y - tower_h * 0.65),
        2.0,
        Color32::from_rgba_unmultiplied(244, 204, 114, 210),
    );

    paint_hill_ridge(painter, rect, 0.75, 0.06, 2.1, mid_hill);
    paint_hill_ridge(painter, rect, 0.85, 0.045, 4.3, near_hill);

    let p = palette(mode, AccentColor::Emerald);
    let motes: [(f32, f32, f32, Color32); 8] = [
        (0.12, 0.22, 1.8, p.gold),
        (0.24, 0.74, 2.0, p.accent_highlight),
        (0.68, 0.24, 1.6, p.gold),
        (0.84, 0.34, 2.0, p.accent_highlight),
        (0.16, 0.58, 2.0, p.gold),
        (0.88, 0.68, 2.2, p.gold),
        (0.48, 0.84, 1.8, p.accent_highlight),
        (0.08, 0.80, 1.6, p.accent_highlight),
    ];
    for (fx, fy, rad, col) in motes {
        let pt = pos2(
            rect.left() + rect.width() * fx,
            rect.top() + rect.height() * fy,
        );
        painter.circle_filled(
            pt,
            rad * 2.5,
            Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 24),
        );
        painter.circle_filled(
            pt,
            rad,
            Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 140),
        );
    }
}

/// Renders a clean page title bar with a Back/Close button for full-page sidebar workspaces.
pub(crate) fn page_header(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    subtitle: &str,
    close_label: &str,
) -> bool {
    let mut closed = false;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .size(22.0)
                .strong()
                .color(p.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(close_label).clicked() {
                closed = true;
            }
        });
    });
    if !subtitle.is_empty() {
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(subtitle)
                .size(12.5)
                .color(p.text_secondary),
        );
    }
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(8.0);
    closed
}

fn paint_hill_ridge(
    painter: &Painter,
    rect: Rect,
    base_frac: f32,
    amp_frac: f32,
    phase: f32,
    color: Color32,
) {
    let steps = 28usize;
    let base_y = rect.top() + rect.height() * base_frac;
    let amp = rect.height() * amp_frac;
    let mut mesh = Mesh::default();
    let mut prev_top: Option<Pos2> = None;
    let mut prev_bot: Option<Pos2> = None;

    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = rect.left() + rect.width() * t;
        let wave = (t * std::f32::consts::TAU + phase).sin() * 0.65
            + (t * std::f32::consts::TAU * 2.0 + phase * 1.7).cos() * 0.35;
        let top = pos2(x, base_y - wave * amp);
        let bot = pos2(x, rect.bottom());
        if let (Some(pt), Some(pb)) = (prev_top, prev_bot) {
            let idx = mesh.vertices.len() as u32;
            mesh.colored_vertex(pt, color);
            mesh.colored_vertex(top, color);
            mesh.colored_vertex(bot, color);
            mesh.colored_vertex(pb, color);
            mesh.add_triangle(idx, idx + 1, idx + 2);
            mesh.add_triangle(idx, idx + 2, idx + 3);
        }
        prev_top = Some(top);
        prev_bot = Some(bot);
    }
    painter.add(Shape::mesh(mesh));
}

pub(crate) fn draw_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = Stroke::new(1.55, color);
    let c = rect.center();
    let w = rect.width();
    let h = rect.height();

    match icon {
        Icon::Home => {
            // Clean Apple-style rounded home silhouette
            let roof_peak = pos2(c.x, rect.top() + h * 0.08);
            let roof_l = pos2(rect.left() + w * 0.06, c.y - h * 0.04);
            let roof_r = pos2(rect.right() - w * 0.06, c.y - h * 0.04);
            painter.line_segment([roof_l, roof_peak], s);
            painter.line_segment([roof_peak, roof_r], s);
            let wall_l = rect.left() + w * 0.20;
            let wall_r = rect.right() - w * 0.20;
            let wall_b = rect.bottom() - h * 0.08;
            painter.line_segment([pos2(wall_l, c.y - h * 0.08), pos2(wall_l, wall_b)], s);
            painter.line_segment([pos2(wall_r, c.y - h * 0.08), pos2(wall_r, wall_b)], s);
            painter.line_segment([pos2(wall_l, wall_b), pos2(wall_r, wall_b)], s);
        }
        Icon::Mods => {
            // 3D mod cube / package icon
            let pts = vec![
                pos2(c.x, rect.top() + h * 0.08),
                pos2(rect.right() - w * 0.08, rect.top() + h * 0.30),
                pos2(rect.right() - w * 0.08, rect.bottom() - h * 0.24),
                pos2(c.x, rect.bottom() - h * 0.06),
                pos2(rect.left() + w * 0.08, rect.bottom() - h * 0.24),
                pos2(rect.left() + w * 0.08, rect.top() + h * 0.30),
            ];
            painter.add(Shape::closed_line(pts, s));
            painter.line_segment(
                [pos2(rect.left() + w * 0.08, rect.top() + h * 0.30), c],
                s,
            );
            painter.line_segment(
                [pos2(rect.right() - w * 0.08, rect.top() + h * 0.30), c],
                s,
            );
            painter.line_segment([c, pos2(c.x, rect.bottom() - h * 0.06)], s);
        }
        Icon::Loadouts => {
            let top = vec![
                pos2(c.x, rect.top() + h * 0.08),
                pos2(rect.right(), c.y - h * 0.14),
                pos2(c.x, c.y + h * 0.08),
                pos2(rect.left(), c.y - h * 0.14),
            ];
            painter.add(Shape::closed_line(top, s));
            painter.line_segment(
                [pos2(rect.left(), c.y + h * 0.12), pos2(c.x, c.y + h * 0.34)],
                s,
            );
            painter.line_segment(
                [pos2(c.x, c.y + h * 0.34), pos2(rect.right(), c.y + h * 0.12)],
                s,
            );
            painter.line_segment(
                [pos2(rect.left(), c.y + h * 0.34), pos2(c.x, rect.bottom())],
                s,
            );
            painter.line_segment(
                [pos2(c.x, rect.bottom()), pos2(rect.right(), c.y + h * 0.34)],
                s,
            );
        }
        Icon::Logs => {
            painter.rect_stroke(rect, CornerRadius::same(3), s, StrokeKind::Inside);
            for (row, width_mul) in [(0.30, 0.56), (0.52, 0.42), (0.74, 0.52)] {
                let y = rect.top() + h * row;
                painter.line_segment(
                    [
                        pos2(rect.left() + w * 0.20, y),
                        pos2(rect.left() + w * (0.20 + width_mul), y),
                    ],
                    s,
                );
            }
        }
        Icon::Bisector => {
            let top = pos2(c.x, rect.top() + h * 0.15);
            let mid = pos2(c.x, c.y);
            let bl = pos2(rect.left() + w * 0.22, rect.bottom() - h * 0.14);
            let br = pos2(rect.right() - w * 0.22, rect.bottom() - h * 0.14);
            painter.line_segment([top, mid], s);
            painter.line_segment([mid, bl], s);
            painter.line_segment([mid, br], s);
            for pt in [top, bl, br] {
                painter.circle_filled(pt, 2.2, color);
            }
        }
        Icon::Tools => {
            let gap = w * 0.14;
            let cell = (w - gap) * 0.5;
            for gx in 0..2 {
                for gy in 0..2 {
                    let min = pos2(
                        rect.left() + gx as f32 * (cell + gap),
                        rect.top() + gy as f32 * (cell + gap),
                    );
                    painter.rect_stroke(
                        Rect::from_min_size(min, Vec2::splat(cell)),
                        CornerRadius::same(2),
                        s,
                        StrokeKind::Inside,
                    );
                }
            }
        }
        Icon::Doctor => {
            painter.rect_stroke(
                rect.shrink(1.0),
                CornerRadius::same(4),
                s,
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    pos2(c.x, rect.top() + h * 0.26),
                    pos2(c.x, rect.bottom() - h * 0.26),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(rect.left() + w * 0.26, c.y),
                    pos2(rect.right() - w * 0.26, c.y),
                ],
                s,
            );
        }
        Icon::Updates => {
            painter.line_segment(
                [pos2(c.x, rect.top() + h * 0.10), pos2(c.x, c.y + h * 0.18)],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x - w * 0.24, c.y - h * 0.04),
                    pos2(c.x, c.y + h * 0.20),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x + w * 0.24, c.y - h * 0.04),
                    pos2(c.x, c.y + h * 0.20),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(rect.left() + w * 0.14, rect.bottom() - h * 0.12),
                    pos2(rect.right() - w * 0.14, rect.bottom() - h * 0.12),
                ],
                s,
            );
        }
        Icon::Folder => {
            let pts = vec![
                pos2(rect.left(), rect.top() + h * 0.18),
                pos2(rect.left() + w * 0.40, rect.top() + h * 0.18),
                pos2(rect.left() + w * 0.52, rect.top() + h * 0.32),
                pos2(rect.right(), rect.top() + h * 0.32),
                pos2(rect.right(), rect.bottom() - h * 0.12),
                pos2(rect.left(), rect.bottom() - h * 0.12),
            ];
            painter.add(Shape::closed_line(pts, s));
        }
        Icon::ChangeFolder => {
            let y1 = rect.top() + h * 0.32;
            let y2 = rect.bottom() - h * 0.32;
            painter.line_segment(
                [
                    pos2(rect.left() + w * 0.12, y1),
                    pos2(rect.right() - w * 0.12, y1),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(rect.right() - w * 0.32, y1 - h * 0.16),
                    pos2(rect.right() - w * 0.12, y1),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(rect.left() + w * 0.12, y2),
                    pos2(rect.right() - w * 0.12, y2),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(rect.left() + w * 0.32, y2 + h * 0.16),
                    pos2(rect.left() + w * 0.12, y2),
                ],
                s,
            );
        }
        Icon::Refresh => {
            let r = w.min(h) * 0.38;
            let segs = 12;
            for i in 0..segs {
                let a0 = -0.6 + (i as f32 / segs as f32) * 4.9;
                let a1 = -0.6 + ((i + 1) as f32 / segs as f32) * 4.9;
                painter.line_segment(
                    [
                        pos2(c.x + a0.cos() * r, c.y + a0.sin() * r),
                        pos2(c.x + a1.cos() * r, c.y + a1.sin() * r),
                    ],
                    s,
                );
            }
            let tip = pos2(c.x + (-0.6_f32).cos() * r, c.y + (-0.6_f32).sin() * r);
            painter.line_segment([tip, pos2(tip.x - 4.0, tip.y - 1.5)], s);
            painter.line_segment([tip, pos2(tip.x + 1.0, tip.y - 4.5)], s);
        }
        Icon::Gear => {
            for (y_mul, knob_mul) in [(0.32, 0.34), (0.68, 0.66)] {
                let y = rect.top() + h * y_mul;
                painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], s);
                painter.circle_filled(pos2(rect.left() + w * knob_mul, y), 2.5, color);
            }
        }
        Icon::Play => {
            let tri = vec![
                pos2(rect.left() + w * 0.24, rect.top() + h * 0.14),
                pos2(rect.right() - w * 0.14, c.y),
                pos2(rect.left() + w * 0.24, rect.bottom() - h * 0.14),
            ];
            painter.add(Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::ChevronRight => {
            painter.line_segment(
                [
                    pos2(c.x - w * 0.16, rect.top() + h * 0.18),
                    pos2(c.x + w * 0.18, c.y),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x + w * 0.18, c.y),
                    pos2(c.x - w * 0.16, rect.bottom() - h * 0.18),
                ],
                s,
            );
        }
        Icon::Trash => {
            let lid_y = rect.top() + h * 0.24;
            painter.line_segment(
                [
                    pos2(rect.left() + w * 0.10, lid_y),
                    pos2(rect.right() - w * 0.10, lid_y),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x - w * 0.18, rect.top() + h * 0.10),
                    pos2(c.x + w * 0.18, rect.top() + h * 0.10),
                ],
                s,
            );
            let body = Rect::from_min_max(
                pos2(rect.left() + w * 0.20, lid_y),
                pos2(rect.right() - w * 0.20, rect.bottom() - h * 0.08),
            );
            painter.rect_stroke(body, CornerRadius::same(2), s, StrokeKind::Inside);
        }
        Icon::ArrowUp => {
            painter.line_segment(
                [
                    pos2(c.x, rect.bottom() - h * 0.14),
                    pos2(c.x, rect.top() + h * 0.16),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x - w * 0.28, c.y - h * 0.02),
                    pos2(c.x, rect.top() + h * 0.16),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x + w * 0.28, c.y - h * 0.02),
                    pos2(c.x, rect.top() + h * 0.16),
                ],
                s,
            );
        }
        Icon::ArrowDown => {
            painter.line_segment(
                [
                    pos2(c.x, rect.top() + h * 0.14),
                    pos2(c.x, rect.bottom() - h * 0.16),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x - w * 0.28, c.y + h * 0.02),
                    pos2(c.x, rect.bottom() - h * 0.16),
                ],
                s,
            );
            painter.line_segment(
                [
                    pos2(c.x + w * 0.28, c.y + h * 0.02),
                    pos2(c.x, rect.bottom() - h * 0.16),
                ],
                s,
            );
        }
        Icon::Sun => {
            let r = w.min(h) * 0.24;
            painter.circle_stroke(c, r, s);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                painter.line_segment(
                    [
                        pos2(c.x + a.cos() * (r + 2.5), c.y + a.sin() * (r + 2.5)),
                        pos2(c.x + a.cos() * (r + 5.0), c.y + a.sin() * (r + 5.0)),
                    ],
                    s,
                );
            }
        }
        Icon::Moon => {
            let r = w.min(h) * 0.36;
            let segs = 12;
            for i in 0..segs {
                let a0 = 0.5 + (i as f32 / segs as f32) * 4.5;
                let a1 = 0.5 + ((i + 1) as f32 / segs as f32) * 4.5;
                painter.line_segment(
                    [
                        pos2(c.x + a0.cos() * r, c.y + a0.sin() * r),
                        pos2(c.x + a1.cos() * r, c.y + a1.sin() * r),
                    ],
                    s,
                );
            }
        }
        Icon::Star | Icon::StarFilled => {
            let r_outer = w.min(h) * 0.46;
            let r_inner = r_outer * 0.44;
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::PI / 5.0);
                let r = if i % 2 == 0 { r_outer } else { r_inner };
                pts.push(pos2(c.x + angle.cos() * r, c.y + angle.sin() * r));
            }
            if icon == Icon::StarFilled {
                // Draw crisp 5 triangles from center so concave star fills cleanly
                let mut mesh = Mesh::default();
                let center_idx = mesh.vertices.len() as u32;
                mesh.colored_vertex(c, color);
                for pt in &pts {
                    mesh.colored_vertex(*pt, color);
                }
                for i in 0..10u32 {
                    mesh.add_triangle(center_idx, 1 + i, 1 + ((i + 1) % 10));
                }
                painter.add(Shape::mesh(mesh));
            } else {
                painter.add(Shape::closed_line(pts, s));
            }
        }
        Icon::Search => {
            let r = w.min(h) * 0.30;
            let cc = pos2(c.x - w * 0.10, c.y - h * 0.10);
            painter.circle_stroke(cc, r, s);
            painter.line_segment(
                [
                    pos2(cc.x + r * 0.72, cc.y + r * 0.72),
                    pos2(rect.right() - w * 0.08, rect.bottom() - h * 0.08),
                ],
                s,
            );
        }
        Icon::SidebarToggle => {
            painter.rect_stroke(rect, CornerRadius::same(3), s, StrokeKind::Inside);
            let split_x = rect.left() + w * 0.36;
            painter.line_segment([pos2(split_x, rect.top()), pos2(split_x, rect.bottom())], s);
        }
        Icon::DataTree => {
            // Virtual file tree branches (MO2 Data tab icon)
            let x_stem = rect.left() + w * 0.22;
            painter.line_segment(
                [pos2(x_stem, rect.top() + h * 0.12), pos2(x_stem, rect.bottom() - h * 0.18)],
                s,
            );
            for y_mul in [0.24, 0.54, 0.82] {
                let y = rect.top() + h * y_mul;
                painter.line_segment([pos2(x_stem, y), pos2(rect.left() + w * 0.50, y)], s);
                painter.rect_stroke(
                    Rect::from_min_size(pos2(rect.left() + w * 0.54, y - h * 0.08), vec2(w * 0.34, h * 0.16)),
                    CornerRadius::same(2),
                    s,
                    StrokeKind::Inside,
                );
            }
        }
        Icon::Preferences => {
            // 3 sleek slider bars
            for (y_mul, knob_mul) in [(0.24, 0.32), (0.52, 0.68), (0.80, 0.44)] {
                let y = rect.top() + h * y_mul;
                painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], s);
                painter.circle_filled(pos2(rect.left() + w * knob_mul, y), 2.3, color);
            }
        }
        Icon::CompactView => {
            for y_mul in [0.22, 0.50, 0.78] {
                let y = rect.top() + h * y_mul;
                painter.line_segment(
                    [pos2(rect.left() + w * 0.08, y), pos2(rect.right() - w * 0.08, y)],
                    s,
                );
            }
        }
        Icon::CardView => {
            let top_card = Rect::from_min_max(
                pos2(rect.left() + w * 0.08, rect.top() + h * 0.10),
                pos2(rect.right() - w * 0.08, c.y - h * 0.08),
            );
            let bot_card = Rect::from_min_max(
                pos2(rect.left() + w * 0.08, c.y + h * 0.08),
                pos2(rect.right() - w * 0.08, rect.bottom() - h * 0.10),
            );
            painter.rect_stroke(top_card, CornerRadius::same(2), s, StrokeKind::Inside);
            painter.rect_stroke(bot_card, CornerRadius::same(2), s, StrokeKind::Inside);
        }
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (f32::from(a.r()) * inv + f32::from(b.r()) * t).round() as u8,
        (f32::from(a.g()) * inv + f32::from(b.g()) * t).round() as u8,
        (f32::from(a.b()) * inv + f32::from(b.b()) * t).round() as u8,
        (f32::from(a.a()) * inv + f32::from(b.a()) * t).round() as u8,
    )
}
