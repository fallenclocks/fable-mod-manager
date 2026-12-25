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
    /// Two-line cards with an emblem, format pills and details.
    Comfortable,
    /// One line per mod (default).
    #[default]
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
    /// 150% for people who need large text.
    Huge150,
}

impl UiScale {
    /// All scale presets in ascending order.
    pub const ALL: [Self; 5] = [
        Self::Compact90,
        Self::Default100,
        Self::Comfort110,
        Self::Large125,
        Self::Huge150,
    ];

    /// Human-friendly label (`"90%"` to `"150%"`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact90 => "90%",
            Self::Default100 => "100%",
            Self::Comfort110 => "110%",
            Self::Large125 => "125%",
            Self::Huge150 => "150%",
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
            Self::Huge150 => "150",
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
            "150" => Some(Self::Huge150),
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
            Self::Huge150 => 1.5,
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
    /// Text and icons drawn on top of `accent` or `accent_hover`.
    pub(crate) on_accent: Color32,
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
                    Color32::from_rgb(148, 104, 232),
                    Color32::from_rgb(162, 120, 240),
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
                text_secondary: Color32::from_rgb(176, 187, 202),
                text_muted: Color32::from_rgb(152, 163, 178),
                accent: acc,
                accent_hover: acc_hov,
                on_accent: Color32::from_rgb(8, 12, 18),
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
                    Color32::from_rgb(11, 126, 98),
                    Color32::from_rgb(9, 108, 84),
                    Color32::from_rgb(10, 118, 90),
                    Color32::from_rgb(224, 245, 238),
                    Color32::from_rgb(238, 249, 245),
                ),
                AccentColor::Gold => (
                    Color32::from_rgb(152, 98, 10),
                    Color32::from_rgb(134, 84, 8),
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
                text_secondary: Color32::from_rgb(62, 73, 88),
                text_muted: Color32::from_rgb(84, 94, 109),
                accent: acc,
                accent_hover: acc_hov,
                on_accent: Color32::WHITE,
                accent_highlight: acc_hi,
                accent_soft: acc_soft,
                gold: Color32::from_rgb(138, 84, 4),
                gold_soft: Color32::from_rgb(253, 242, 214),
                coral: Color32::from_rgb(182, 38, 48),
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

/// Smallest text drawn anywhere in the app at 100% scale.
pub(crate) const MIN_TEXT_SIZE: f32 = 12.0;

/// Opacity of switched-off controls. High enough that their labels stay readable.
pub(crate) const DISABLED_ALPHA: f32 = 0.8;

/// Fill of buttons that remove something or turn everything off, in both themes.
pub(crate) const DANGER: Color32 = Color32::from_rgb(168, 52, 56);

/// Text on [`DANGER`].
pub(crate) const ON_DANGER: Color32 = Color32::WHITE;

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
            FontId::new(MIN_TEXT_SIZE, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(12.2, FontFamily::Monospace),
        );

        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(11.0, 5.5);
        style.spacing.window_margin = Margin::same(18);
        style.spacing.menu_margin = Margin::same(10);
        style.spacing.interact_size = vec2(30.0, 28.0);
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
        v.disabled_alpha = DISABLED_ALPHA;
        // Selected text and list items keep the normal text colour, so the fill stays quiet.
        v.selection.bg_fill = selection_fill(&p);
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

        v.widgets.active.bg_fill = p.bg_card_hover;
        v.widgets.active.weak_bg_fill = p.bg_card_hover;
        v.widgets.active.bg_stroke = Stroke::new(1.5, p.accent_highlight);
        v.widgets.active.fg_stroke = Stroke::new(1.5, p.text_primary);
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

/// Fill behind selected text and selected list items.
#[must_use]
pub(crate) fn selection_fill(p: &Palette) -> Color32 {
    lerp_color(p.bg_card, p.accent, if p.is_dark { 0.4 } else { 0.22 })
}

/// Whether the controls drawn from here on are stops for the Tab key. Off for all rows of a long
/// list but one: the arrow keys move between them, so Tab does not visit hundreds of buttons.
pub(crate) fn set_tab_stops(ui: &Ui, on: bool) {
    ui.data_mut(|d| d.insert_temp(tab_stops_id(), on));
}

fn tab_stops_id() -> egui::Id {
    egui::Id::unique("tab_stops")
}

/// What a control that can be clicked senses, see [`set_tab_stops`].
pub(crate) fn click_sense(ui: &Ui) -> Sense {
    if ui.data(|d| d.get_temp(tab_stops_id()).unwrap_or(true)) {
        Sense::click()
    } else {
        Sense::CLICK
    }
}

/// Draws into `area` of a panel that was put there earlier. What is drawn later comes later for
/// the Tab key too.
pub(crate) fn fill_area(ui: &mut Ui, salt: &str, area: Rect, content: impl FnOnce(&mut Ui)) {
    let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(area));
    // Focus rings and hover fills reach a little beyond what they belong to.
    inner.set_clip_rect(area.expand(6.0).intersect(ui.clip_rect()));
    content(&mut inner);
}

/// Outlines the control that has keyboard focus, including the custom painted ones.
pub(crate) fn paint_focus_ring(ctx: &Context, p: &Palette) {
    let Some(response) = ctx
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
    else {
        return;
    };
    ctx.layer_painter(response.layer_id).rect_stroke(
        response.interact_rect.expand(2.0),
        CornerRadius::same(8),
        Stroke::new(2.0, p.accent_highlight),
        StrokeKind::Inside,
    );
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
                    .size(12.0)
                    .color(p.text_secondary),
            );
            ui.add_space(6.0);
        }
        if !total_label.is_empty() {
            ui.label(
                egui::RichText::new(format!("Total: {total_label}"))
                    .size(12.0)
                    .strong()
                    .color(p.text_primary),
            );
        }
    });
}

/// Short message shown in the bar at the bottom of the window.
#[derive(Debug, Clone)]
pub(crate) struct ToastItem {
    pub(crate) id: u64,
    pub(crate) is_error: bool,
    pub(crate) message: String,
    pub(crate) can_undo: bool,
    pub(crate) shown_at: std::time::Instant,
}

/// User interaction returned from [`paint_toast_stack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastAction {
    None,
    Dismiss(u64),
    Undo(u64),
}

/// A checkbox whose box stands out from the page in both themes.
pub(crate) fn checkbox(
    ui: &mut Ui,
    p: &Palette,
    checked: &mut bool,
    label: impl Into<egui::WidgetText>,
) -> Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, p.text_muted);
        ui.checkbox(checked, label.into())
    })
    .inner
}

/// The box of a [`checkbox`] alone, named `label`, for a list that has one in every row. Whether
/// Tab stops at it depends on [`set_tab_stops`].
pub(crate) fn tick_box(ui: &mut Ui, p: &Palette, checked: &mut bool, label: &str) -> Response {
    let side = ui.spacing().interact_size.y;
    let (rect, mut tick) = ui.allocate_exact_size(Vec2::splat(side), click_sense(ui));
    if tick.clicked() {
        *checked = !*checked;
        tick.mark_changed();
    }
    let on = *checked;
    tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let square = Rect::from_center_size(rect.center(), Vec2::splat(ui.spacing().icon_width));
    let edge = if tick.hovered() { p.accent_highlight } else { p.text_muted };
    let fill = ui.visuals().widgets.inactive.bg_fill;
    ui.painter().rect(
        square.shrink(1.0),
        CornerRadius::same(3),
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    if on {
        let at = |x: f32, y: f32| square.min + square.size() * Vec2::new(x, y);
        let line = vec![at(0.27, 0.52), at(0.44, 0.70), at(0.75, 0.32)];
        ui.painter().add(egui::Shape::line(line, Stroke::new(1.5, p.text_primary)));
    }
    tick.on_hover_text(label)
}

/// A dialog in the middle of the window. All dialogs look and behave the same.
pub(crate) fn dialog(title: &str, width: f32) -> egui::Window<'_> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .default_width(width)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
}

/// Keeps the keyboard and the pointer in this dialog: Tab never reaches what is behind it.
pub(crate) fn keep_input_here(ui: &Ui) {
    let layer = ui.layer_id();
    ui.ctx().memory_mut(|m| m.set_modal_layer(layer));
}

/// A button for something that takes away files.
pub(crate) fn danger_button(ui: &mut Ui, label: &str) -> Response {
    let text = egui::RichText::new(label).strong().color(ON_DANGER);
    ui.add(egui::Button::new(text).fill(DANGER))
}

/// The content of a dialog. It scrolls when the window is too low to show all of it.
/// Buttons belong in [`dialog_footer`], drawn right after this.
pub(crate) fn dialog_body(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let height = (ui.ctx().content_rect().height() - 120.0).max(120.0);
    // The window may be as tall as this, not only as tall as its default size.
    ui.set_max_height(height);
    keep_input_here(ui);
    let footer = ui
        .data(|d| d.get_temp::<f32>(footer_height_id(ui)))
        .unwrap_or_default();
    let body_height = (height - footer).max(48.0);
    egui::ScrollArea::vertical()
        .max_height(body_height)
        // Without this the body starts too low to read and grows a little every frame.
        .min_scrolled_height(body_height)
        .show(ui, content);
}

/// The part of a dialog that never scrolls: its buttons, and what must be seen before using them.
pub(crate) fn dialog_footer(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let top = ui.cursor().top();
    ui.separator();
    ui.scope(content);
    // The body leaves this much room the next time it is drawn.
    let height = ui.min_rect().bottom() - top + ui.spacing().item_spacing.y;
    let id = footer_height_id(ui);
    let before = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or_default();
    if (before - height).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, height));
        ui.ctx().request_discard("dialog footer height changed");
    }
}

fn footer_height_id(ui: &Ui) -> egui::Id {
    ui.layer_id().id.with("dialog_footer_height")
}

/// Shows the latest message in its own bar at the bottom, so it never covers a control.
/// Its buttons are off while a dialog is open (`enabled` is `false`).
pub(crate) fn paint_toast_bar(
    ui: &mut Ui,
    p: &Palette,
    toasts: &[ToastItem],
    enabled: bool,
) -> ToastAction {
    let Some(toast) = toasts.last() else {
        return ToastAction::None;
    };
    let mut action = ToastAction::None;
    let (word, color) = if toast.is_error {
        ("Problem", p.coral)
    } else {
        ("Done", p.accent_highlight)
    };
    egui::Panel::bottom("toast_bar")
        .frame(
            egui::Frame::new()
                .fill(p.bg_modal)
                .stroke(Stroke::new(1.0, p.border_strong))
                .inner_margin(Margin::symmetric(14, 7)),
        )
        .show(ui, |ui| {
            if !enabled {
                ui.disable();
            }
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Dismiss").clicked() {
                        action = ToastAction::Dismiss(toast.id);
                    }
                    if toast.can_undo && ui.button("Undo").clicked() {
                        action = ToastAction::Undo(toast.id);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(word).size(13.0).strong().color(color));
                        let text = egui::RichText::new(&toast.message)
                            .size(13.0)
                            .color(p.text_primary);
                        let lines = ui
                            .painter()
                            .layout(
                                toast.message.clone(),
                                FontId::new(13.0, FontFamily::Proportional),
                                p.text_primary,
                                ui.available_width(),
                            )
                            .rows
                            .len();
                        // A very long message scrolls, so the bar never takes over a small window.
                        let most = match ui.ctx().content_rect().height() {
                            h if h < 300.0 => 2,
                            h if h < 460.0 => 3,
                            _ => 4,
                        };
                        if lines > most {
                            egui::ScrollArea::vertical()
                                .id_salt(("toast_text", toast.id))
                                .max_height(most as f32 * 18.0)
                                .min_scrolled_height(most as f32 * 18.0)
                                .show(ui, |ui| ui.add(egui::Label::new(text).wrap()));
                        } else {
                            ui.add(egui::Label::new(text).wrap());
                        }
                    });
                });
            });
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
pub(crate) fn paint_drop_insertion_line(painter: &Painter, card_rect: Rect, below: bool, p: &Palette) {
    let y = if below {
        card_rect.bottom() + 3.0
    } else {
        card_rect.top() - 3.0
    };
    let left = card_rect.left() + 8.0;
    let right = card_rect.right() - 8.0;
    painter.line_segment(
        [pos2(left, y), pos2(right, y)],
        Stroke::new(2.5, p.accent_highlight),
    );
    painter.circle_filled(pos2(left, y), 4.0, p.accent_highlight);
    painter.circle_filled(pos2(right, y), 4.0, p.accent_highlight);
}

/// Paints a smooth dark scrim behind any open modal dialog. It keeps clicks and the mouse wheel
/// from the page behind. True when the player clicked it, so outside the dialog.
pub(crate) fn paint_modal_scrim(ctx: &Context, p: &Palette) -> bool {
    let rect = ctx.content_rect();
    let alpha = if p.is_dark { 165 } else { 95 };
    egui::Area::new(egui::Id::unique("fmm_modal_scrim"))
        .fixed_pos(rect.min)
        .order(egui::Order::Middle)
        .movable(false)
        .show(ctx, |ui| {
            let (_, response) = ui.allocate_exact_size(rect.size(), Sense::CLICK);
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(6, 12, 15, alpha));
            response.clicked()
        })
        .inner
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
                "Drop to look at it before installing".to_owned()
            } else {
                format!("Drop {count} items to look at them before installing")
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
            let text = egui::RichText::new(text).size(12.0).strong().color(fg);
            ui.add(egui::Label::new(text).extend());
        });
}

/// A mod's ID behind its name, small. A click copies it, for a bug report or a guide.
pub(crate) fn copyable_id(ui: &mut Ui, p: &Palette, id: &str) {
    let text = egui::RichText::new(id).size(12.0).color(p.text_muted);
    let button = ui.add(egui::Button::new(text).frame(false));
    if button.on_hover_text("Copy this ID").clicked() {
        ui.ctx().copy_text(id.to_owned());
    }
}

/// Renders an animated pill toggle switch (`34×18`) with full AccessKit `CheckBox` semantics.
pub(crate) fn pill_toggle(
    ui: &mut Ui,
    p: &Palette,
    on: &mut bool,
    accessible_label: &str,
) -> Response {
    // The switch is drawn 18 high in an area that is easier to hit.
    let (area, mut response) = ui.allocate_exact_size(vec2(34.0, 28.0), click_sense(ui));
    let rect = Rect::from_center_size(area.center(), vec2(34.0, 18.0));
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
            Color32::from_rgb(120, 129, 142)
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
    let total_h = pill_h.max(galley.size().y).max(28.0);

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
            Color32::from_rgb(120, 129, 142)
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
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), click_sense(ui));
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, accessible_label));

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let (fill, fg) = if !enabled {
                (Color32::TRANSPARENT, p.text_secondary)
            } else if active {
                (p.accent_soft, p.accent_highlight)
            } else if hovered && danger_hover {
                (p.coral_soft, p.coral)
            } else if hovered {
                (p.bg_card_hover, p.text_primary)
            } else if emphasize {
                (Color32::TRANSPARENT, p.text_primary)
            } else {
                (Color32::TRANSPARENT, p.text_secondary)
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
                    p.text_muted,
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
    collapsed_size: f32,
) -> Response {
    if !expanded {
        return icon_button(ui, p, icon, collapsed_size, label, tooltip, active, false, enabled);
    }

    ui.add_enabled_ui(enabled, |ui| {
        let width = ui.available_width().max(120.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let (fill, fg) = if !enabled {
                (Color32::TRANSPARENT, p.text_secondary)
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
                    FontId::new(MIN_TEXT_SIZE, FontFamily::Proportional),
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

/// Draws `content` at the right end of a row, from left to right, so the Tab key visits it in the
/// order it is read. Its width is known from the last time it was drawn.
pub(crate) fn push_right(ui: &mut Ui, salt: &str, content: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with(salt);
    let before = ui.data(|d| d.get_temp::<f32>(id));
    ui.add_space((ui.available_width() - before.unwrap_or_default()).max(0.0));
    let width = ui.scope(content).response.rect.width();
    if before.is_none_or(|w| (w - width).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, width));
        ui.ctx().request_discard("content at the right changed its width");
    }
}

/// Goes to the next row when a button with this text does not fit in what is left of this one.
/// egui does that for a plain button, but not for one inside a scope, which it squeezes instead.
pub(crate) fn next_row_unless_room(ui: &mut Ui, text: &str) {
    if !ui.layout().main_wrap() {
        return;
    }
    let font = TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    let width = galley.size().x + 2.0 * ui.spacing().button_padding.x.max(12.0);
    if width > ui.available_size_before_wrap().x {
        ui.end_row();
    }
}

/// Says that something is being worked on in the background.
pub(crate) fn working(ui: &mut Ui, p: &Palette, text: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(16.0).color(p.accent_highlight));
        ui.label(egui::RichText::new(text).color(p.text_primary));
    });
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
    next_row_unless_room(ui, label);
    ui.add_enabled_ui(enabled, |ui| {
        let font_id = TextStyle::Button.resolve(ui.style());
        let text_col = if enabled { p.on_accent } else { p.text_secondary };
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

/// Renders a full-width clickable line with a title, a detail line and an optional state word.
pub(crate) fn list_row(
    ui: &mut Ui,
    p: &Palette,
    icon: Option<Icon>,
    title: &str,
    detail: &str,
    state: Option<&str>,
    enabled: bool,
) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let height = if detail.is_empty() { 32.0 } else { 44.0 };
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        response.widget_info(|| {
            let name = match state {
                Some(word) => format!("{title}, {word}"),
                None => title.to_owned(),
            };
            WidgetInfo::labeled(Role::Button, enabled, name)
        });
        if !ui.is_rect_visible(rect) {
            return response;
        }
        if enabled && response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), p.bg_card_hover);
        }
        let mut left = rect.left() + 8.0;
        if let Some(icon) = icon {
            let icon_rect =
                Rect::from_min_size(pos2(left, rect.center().y - 8.0), Vec2::splat(16.0));
            draw_icon(ui.painter(), icon_rect, icon, p.text_secondary);
            left += 26.0;
        }
        let chevron = Rect::from_min_size(
            pos2(rect.right() - 20.0, rect.center().y - 6.0),
            Vec2::splat(12.0),
        );
        draw_icon(ui.painter(), chevron, Icon::ChevronRight, p.text_secondary);
        let mut right = chevron.left() - 8.0;
        if let Some(word) = state {
            let galley = ui.painter().layout_no_wrap(
                word.to_owned(),
                FontId::new(13.0, FontFamily::Proportional),
                p.text_secondary,
            );
            right -= galley.size().x;
            ui.painter().galley(
                pos2(right, rect.center().y - galley.size().y * 0.5),
                galley,
                p.text_secondary,
            );
            right -= 8.0;
        }
        let line = |text: &str, size: f32, color: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.to_owned(),
                FontId::new(size, FontFamily::Proportional),
                color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(40.0));
            ui.painter().layout_job(job)
        };
        let title = line(title, 14.0, p.text_primary);
        if detail.is_empty() {
            let y = rect.center().y - title.size().y * 0.5;
            ui.painter().galley(pos2(left, y), title, p.text_primary);
        } else {
            ui.painter()
                .galley(pos2(left, rect.top() + 4.0), title, p.text_primary);
            let detail = line(detail, 12.5, p.text_secondary);
            ui.painter()
                .galley(pos2(left, rect.top() + 23.0), detail, p.text_secondary);
        }
        response
    })
    .inner
}

/// Content higher than this has no limit: it is in [`whole_page_scroll`].
const NO_LIMIT: f32 = 100_000.0;

/// Shows a page. With less than `needed` room above the fold everything on it scrolls, the title
/// too, so a low window or large text does not leave a slit for the list.
pub(crate) fn whole_page_scroll(
    ui: &mut Ui,
    needed: f32,
    id: impl std::hash::Hash + std::fmt::Debug,
    content: impl FnOnce(&mut Ui),
) {
    if ui.available_height() >= needed {
        content(ui);
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_height(NO_LIMIT);
            content(ui);
        });
}

/// The scrolling part of a page or tab, with `below` left free under it. Inside a page that
/// scrolls as a whole it is not a scroll area of its own, which would keep things from being
/// scrolled into view.
pub(crate) fn page_scroll(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    below: f32,
    content: impl FnOnce(&mut Ui),
) {
    if ui.available_height() > NO_LIMIT / 2.0 {
        ui.push_id(id, content);
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, true])
        .max_height((ui.available_height() - below).max(120.0))
        .show(ui, content);
}

/// Renders a page title. Pages inside a section pass the section's name as `parent`, which adds
/// a link back to it; returns `true` when that link is clicked.
pub(crate) fn page_header(
    ui: &mut Ui,
    p: &Palette,
    title: &str,
    subtitle: &str,
    parent: Option<&str>,
) -> bool {
    let mut back = false;
    if let Some(parent) = parent {
        let label = format!("Back to {parent}");
        back = ui
            .add(
                egui::Button::new(
                    egui::RichText::new(format!("‹ {label}"))
                        .size(13.0)
                        .color(p.accent_highlight),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .min_size(vec2(0.0, 28.0)),
            )
            .clicked();
    }
    ui.label(
        egui::RichText::new(title)
            .size(20.0)
            .strong()
            .color(p.text_primary),
    );
    if !subtitle.is_empty() {
        ui.label(
            egui::RichText::new(subtitle)
                .size(13.0)
                .color(p.text_secondary),
        );
    }
    ui.add_space(8.0);
    back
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
            // A crescent: a circle with an equal circle cut from its upper right.
            let r = w.min(h) * 0.42;
            let (facing, half) = (-std::f32::consts::FRAC_PI_4, 1.16_f32);
            let cut = pos2(c.x + facing.cos() * r * 0.8, c.y + facing.sin() * r * 0.8);
            let arc = |centre: egui::Pos2, from: f32, to: f32| {
                let points = (0..=16)
                    .map(|i| {
                        let a = from + (to - from) * i as f32 / 16.0;
                        pos2(centre.x + a.cos() * r, centre.y + a.sin() * r)
                    })
                    .collect();
                painter.add(egui::Shape::line(points, s));
            };
            arc(c, facing + half, facing - half + std::f32::consts::TAU);
            let back = facing + std::f32::consts::PI;
            arc(cut, back - half, back + half);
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
            // Three bars run together in a very small icon.
            let bars: &[(f32, f32)] = if h < 13.0 {
                &[(0.28, 0.32), (0.74, 0.68)]
            } else {
                &[(0.24, 0.32), (0.52, 0.68), (0.80, 0.44)]
            };
            for &(y_mul, knob_mul) in bars {
                let y = rect.top() + h * y_mul;
                painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], s);
                painter.circle_filled(
                    pos2(rect.left() + w * knob_mul, y),
                    (w * 0.17).min(2.3),
                    color,
                );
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

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: [ThemeMode; 2] = [ThemeMode::Dark, ThemeMode::Light];

    /// Draws `fg` over an opaque `bg`. egui colours are premultiplied.
    fn over(fg: Color32, bg: Color32) -> [f32; 3] {
        let rest = 1.0 - f32::from(fg.a()) / 255.0;
        let mix = |f: u8, b: u8| f32::from(f) + f32::from(b) * rest;
        [mix(fg.r(), bg.r()), mix(fg.g(), bg.g()), mix(fg.b(), bg.b())]
    }

    fn opaque(c: [f32; 3]) -> Color32 {
        Color32::from_rgb(c[0].round() as u8, c[1].round() as u8, c[2].round() as u8)
    }

    /// WCAG 2 relative luminance.
    fn luminance(c: Color32) -> f32 {
        let linear = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Every text/background combination the pages draw, on an opaque background.
    fn text_pairs(p: &Palette) -> Vec<(String, Color32, Color32)> {
        let surfaces = [
            ("bg_deep", p.bg_deep),
            ("bg_panel", p.bg_panel),
            ("bg_card", p.bg_card),
            ("bg_card_hover", p.bg_card_hover),
            ("bg_card_selected", p.bg_card_selected),
            ("bg_input", p.bg_input),
            ("bg_modal", p.bg_modal),
        ];
        let texts = [
            ("text_primary", p.text_primary),
            ("text_secondary", p.text_secondary),
            ("text_muted", p.text_muted),
            ("accent_highlight", p.accent_highlight),
            ("gold", p.gold),
            ("coral", p.coral),
            ("blue", p.blue),
            ("purple", p.purple),
        ];
        let mut pairs = Vec::new();
        for (bg_name, bg) in surfaces {
            for (name, text) in texts {
                pairs.push((format!("{name} on {bg_name}"), text, bg));
            }
            // Tinted badges and strips, which can sit on any surface.
            for (name, text, soft) in [
                ("accent_highlight", p.accent_highlight, p.accent_soft),
                ("text_primary/accent", p.text_primary, p.accent_soft),
                ("gold", p.gold, p.gold_soft),
                ("coral", p.coral, p.coral_soft),
                ("blue", p.blue, p.blue_soft),
                ("purple", p.purple, p.purple_soft),
            ] {
                let fill = opaque(over(soft, bg));
                pairs.push((format!("{name} on its tint over {bg_name}"), text, fill));
            }
        }
        for (bg_name, bg) in [
            ("selection", selection_fill(p)),
            ("bg_card_hover", p.bg_card_hover),
        ] {
            pairs.push((format!("text_primary on {bg_name}"), p.text_primary, bg));
        }
        pairs.push(("on_accent on accent".to_owned(), p.on_accent, p.accent));
        pairs.push(("on_accent on hover".to_owned(), p.on_accent, p.accent_hover));
        pairs.push(("on_danger on danger".to_owned(), ON_DANGER, DANGER));
        pairs
    }

    #[test]
    fn text_contrast_is_at_least_4_5_in_every_theme_and_accent() {
        let mut lowest = (f32::MAX, String::new());
        for mode in MODES {
            for accent in AccentColor::ALL {
                let p = palette(mode, accent);
                for (name, text, bg) in text_pairs(&p) {
                    let ratio = contrast(text, bg);
                    let label = format!("{mode:?} {accent:?}: {name} = {ratio:.2}");
                    assert!(ratio >= 4.5, "{label}");
                    if ratio < lowest.0 {
                        lowest = (ratio, label);
                    }
                }
            }
        }
        println!("lowest contrast: {}", lowest.1);
    }

    #[test]
    fn bold_text_without_a_colour_is_readable() {
        for mode in MODES {
            for accent in AccentColor::ALL {
                let p = palette(mode, accent);
                let ctx = Context::default();
                apply_albion_theme(&ctx, mode, accent);
                let theme = if p.is_dark { Theme::Dark } else { Theme::Light };
                let bold = ctx.style_of(theme).visuals.strong_text_color();
                for bg in [p.bg_deep, p.bg_panel, p.bg_card, p.bg_modal] {
                    assert!(contrast(bold, bg) >= 4.5, "{mode:?} {accent:?}");
                }
            }
        }
    }

    #[test]
    fn switched_off_controls_stay_readable() {
        let fade = |c: Color32, behind: Color32| {
            opaque(over(c.gamma_multiply(DISABLED_ALPHA), behind))
        };
        let mut lowest = (f32::MAX, String::new());
        for mode in MODES {
            for accent in AccentColor::ALL {
                let p = palette(mode, accent);
                for behind in [p.bg_deep, p.bg_panel, p.bg_card, p.bg_modal] {
                    for (name, text, fill) in [
                        ("text_primary", p.text_primary, p.bg_card),
                        ("text_secondary", p.text_secondary, p.bg_card),
                        ("icon", p.text_muted, behind),
                    ] {
                        let bg = fade(fill, behind);
                        let ratio = contrast(fade(text, bg), bg);
                        let label = format!("{mode:?} {accent:?}: disabled {name} = {ratio:.2}");
                        // Icons carry a text label for screen readers and need 3:1.
                        let needed = if name == "icon" { 3.0 } else { 4.5 };
                        assert!(ratio >= needed, "{label}");
                        if name != "icon" && ratio < lowest.0 {
                            lowest = (ratio, label);
                        }
                    }
                }
            }
        }
        println!("lowest disabled contrast: {}", lowest.1);
    }

    /// Text sizes written in the source. The UI tests also check what is really drawn.
    #[test]
    fn no_source_file_asks_for_text_below_the_minimum() {
        fn check(dir: &std::path::Path) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    check(&path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                for marker in [".size(", "FontId::new(", "FontId::proportional(", "FontId::monospace("] {
                    for (at, _) in source.match_indices(marker) {
                        let digits: String = source[at + marker.len()..]
                            .chars()
                            .take_while(|c| c.is_ascii_digit() || *c == '.')
                            .collect();
                        if let Ok(size) = digits.parse::<f32>() {
                            assert!(size >= MIN_TEXT_SIZE, "{}: {marker}{size}", path.display());
                        }
                    }
                }
            }
        }
        check(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    }
}
