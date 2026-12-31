//! **Settings > In-game menu**: a card, and the dialog that changes FableExt's keys, controller
//! buttons and size. Nothing is written before **Save**.

use egui::{vec2, RichText, Ui};

use crate::app::ModsApp;
use crate::controllers::{Connected, Held, Kind, Seen, Watch};
use crate::game_menu::{
    chord_from_press, key_label, pad_label, GameMenuSettings, FONT_SIZES,
};
use crate::gamepad_picture;
use crate::icons::{draw_icon, Icon};
use crate::theme::{self, Palette, Weight as _};

/// Menu sizes to choose from. A different one from the file is shown too.
const SCALES: [f64; 8] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyFor {
    Menu,
    Console,
    Explorer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    KeysAndSize,
    Controller,
}

#[derive(Debug)]
struct Editing {
    tab: Tab,
    /// What the file held when the dialog opened.
    saved: GameMenuSettings,
    now: GameMenuSettings,
    /// The next key pressed is for this.
    waiting: Option<KeyFor>,
    /// The key pressed last can't be used.
    refused: bool,
    /// Why saving failed.
    error: Option<String>,
    /// Reads the controller while its page is open.
    controllers: Option<Watch>,
}

/// The dialog, while it is open.
#[derive(Debug, Default)]
pub(crate) struct GameMenuDialog {
    editing: Option<Editing>,
}

impl GameMenuDialog {
    pub(crate) fn is_open(&self) -> bool {
        self.editing.is_some()
    }

    pub(crate) fn close(&mut self) {
        self.editing = None;
    }

    /// While a key is being chosen, no key does anything else in this window.
    pub(crate) fn take_key(&mut self, ctx: &egui::Context) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let Some(target) = editing.waiting else {
            return;
        };
        let mut pressed = None;
        ctx.input_mut(|i| {
            i.events.retain(|event| match event {
                egui::Event::Key { key, physical_key, pressed: down, repeat, modifiers } => {
                    if *down && !*repeat && pressed.is_none() {
                        pressed = Some((*key, *physical_key, *modifiers));
                    }
                    false
                }
                egui::Event::Text(_) => false,
                _ => true,
            });
        });
        let Some((key, physical, modifiers)) = pressed else {
            return;
        };
        // egui picks its own Tab and arrow keys before this.
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        if key == egui::Key::Escape {
            editing.waiting = None;
            editing.refused = false;
            return;
        }
        let Some(chord) = chord_from_press(key, physical, modifiers) else {
            editing.refused = true;
            return;
        };
        match target {
            KeyFor::Menu => editing.now.menu_key = Some(chord),
            KeyFor::Console => editing.now.console_key = chord,
            KeyFor::Explorer => editing.now.explorer_key = chord,
        }
        editing.waiting = None;
        editing.refused = false;
    }
}

impl ModsApp {
    /// Opens the dialog with what is in the file now.
    pub(crate) fn open_game_menu(&mut self) {
        let Some(mods_dir) = self.mods_dir.clone().filter(|_| self.has_ready_mods_dir()) else {
            return;
        };
        match GameMenuSettings::load(&mods_dir) {
            Ok(saved) => {
                self.game_menu.editing = Some(Editing {
                    tab: Tab::default(),
                    now: saved.clone(),
                    saved,
                    waiting: None,
                    refused: false,
                    error: None,
                    controllers: None,
                });
            }
            Err(err) => {
                let file = mods_dir.join("_config").join("fablex.toml");
                self.push_toast(
                    true,
                    format!("Can't read the in-game menu settings: {err}. The file is {}.", file.display()),
                    None,
                );
            }
        }
    }

    /// The row on the Settings page.
    pub(crate) fn render_game_menu_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let ready = self.has_ready_mods_dir();
        let row = theme::list_group(ui, p, |ui| {
            let detail = "Keys, controller buttons and size of the FableExt menu.";
            theme::list_row(ui, p, Some(Icon::Gamepad), "In-game menu", detail, None, ready)
        });
        if row.on_disabled_hover_text("Set up FableExt first.").clicked() {
            self.open_game_menu();
        }
        ui.add_space(8.0);
    }

    pub(crate) fn render_game_menu_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(editing) = &mut self.game_menu.editing else {
            return;
        };
        let (mut save, mut cancel) = (false, false);
        let wide = ctx.content_rect().width() >= 860.0;
        theme::dialog("In-game menu", if wide { 780.0 } else { 440.0 }).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                ui.set_width(ui.available_width());
                let tabs = [(Tab::KeysAndSize, "Keys and size"), (Tab::Controller, "Controller")];
                if let Some(tab) = theme::segmented(ui, p, &tabs, editing.tab) {
                    editing.tab = tab;
                    editing.waiting = None;
                    editing.refused = false;
                }
                ui.add_space(8.0);
                if editing.tab == Tab::Controller {
                    let watch = editing.controllers.get_or_insert_with(|| Watch::start(ctx));
                    let seen = watch.seen(ctx);
                    controller(ui, p, &mut editing.now, &seen);
                    return;
                }
                editing.controllers = None;
                theme::list_group(ui, p, |ui| {
                    let mut shown = editing.now.overlay && editing.now.menu;
                    let name = "Show the menu in the game";
                    let detail = "See your mods and change their settings while you play.";
                    let (switch, _) = theme::control_row(ui, p, name, detail, |ui| {
                        theme::pill_toggle(ui, p, &mut shown, name)
                    });
                    if switch.changed() {
                        editing.now.menu = shown;
                        // The console and warnings may stay when only the menu goes.
                        editing.now.overlay |= shown;
                    }
                });
                ui.add_enabled_ui(editing.now.overlay, |ui| {
                    if wide {
                        ui.columns(2, |columns| {
                            keys(&mut columns[0], p, editing);
                            size(&mut columns[1], p, &mut editing.now);
                        });
                    } else {
                        keys(ui, p, editing);
                        size(ui, p, &mut editing.now);
                    }
                });
            });
            theme::dialog_footer(ui, |ui| {
                let problem = editing.now.problem();
                // Always one line, so that the buttons stay where they are.
                match (&editing.error, problem) {
                    (Some(error), _) => ui.colored_label(p.coral, error),
                    (None, Some(problem)) => ui.colored_label(p.coral, problem),
                    (None, None) => ui.label(
                        RichText::new("Changes show the next time you start the game.")
                            .color(p.text_secondary),
                    ),
                };
                ui.horizontal_wrapped(|ui| {
                    let ready = problem.is_none() && editing.now != editing.saved;
                    save = theme::primary_button(ui, p, None, "Save", ready, "").clicked();
                    cancel = ui.button("Cancel").clicked();
                    let normal = GameMenuSettings::default();
                    let reset = egui::Button::new("Use defaults");
                    if ui.add_enabled(editing.now != normal, reset).clicked() {
                        editing.now = normal;
                        editing.waiting = None;
                        editing.refused = false;
                    }
                });
            });
        });
        if cancel {
            self.game_menu.close();
        } else if save {
            self.save_game_menu();
        }
    }

    fn save_game_menu(&mut self) {
        let (Some(mods_dir), Some(editing)) = (&self.mods_dir, &mut self.game_menu.editing) else {
            return;
        };
        match editing.now.save(&editing.saved, mods_dir) {
            Ok(()) => {
                self.game_menu.close();
                self.push_toast(false, "In-game menu settings saved.".to_owned(), None);
            }
            Err(err) => editing.error = Some(format!("Could not save to fablex.toml: {err}.")),
        }
    }
}

/// The key of a window, as a key to press. The next key pressed replaces it.
fn key_button(ui: &mut Ui, p: &Palette, name: &str, key: &str, waiting: bool) -> bool {
    let text = if waiting { "Press a key…" } else { key };
    let (fill, edge, color) = if waiting {
        (p.accent_soft, p.accent, p.accent_highlight)
    } else {
        (p.bg_raised, p.border_strong, p.text_primary)
    };
    let button = egui::Button::new(RichText::new(text).semibold().color(color))
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, edge))
        .corner_radius(6)
        .min_size(vec2(64.0, 30.0));
    let button = ui.add(button).on_hover_text("Click, then press the new key.");
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} key: {text}"))
    });
    button.clicked()
}

fn keys(ui: &mut Ui, p: &Palette, editing: &mut Editing) {
    theme::group_title(ui, p, "Keys");
    let waiting = editing.waiting;
    let mut chosen = None;
    let now = &mut editing.now;
    theme::list_group(ui, p, |ui| {
        theme::control_row(ui, p, "Open the menu", "", |ui| {
            let key = now.menu_key.map_or_else(|| "No key".to_owned(), key_label);
            if key_button(ui, p, "Menu", &key, waiting == Some(KeyFor::Menu)) {
                chosen = Some(KeyFor::Menu);
            }
            let remove = "Remove key";
            if now.menu_key.is_some()
                && theme::quiet_icon_button(
                    ui, p, Icon::Cross, 28.0, remove, remove, false, false, true, false,
                )
                .clicked()
            {
                now.menu_key = None;
            }
        });
        for (target, name, detail, on, key) in [
            (KeyFor::Console, "Console", "To type commands.", &mut now.console, now.console_key),
            (
                KeyFor::Explorer,
                "Object explorer",
                "For mod makers.",
                &mut now.explorer,
                now.explorer_key,
            ),
        ] {
            theme::control_row(ui, p, name, detail, |ui| {
                theme::pill_toggle(ui, p, on, name);
                ui.add_enabled_ui(*on, |ui| {
                    if key_button(ui, p, name, &key_label(key), waiting == Some(target)) {
                        chosen = Some(target);
                    }
                });
            });
        }
    });
    if let Some(target) = chosen {
        editing.waiting = (waiting != Some(target)).then_some(target);
        editing.refused = false;
    }
    let note = if editing.refused {
        RichText::new("That key can't be used. Try an F key, a letter or a number.").color(p.coral)
    } else {
        RichText::new("Letters and numbers may also do something in the game.")
            .color(p.text_muted)
    };
    ui.add_space(2.0);
    ui.label(note.size(12.0));
}

const LOOKING: (&str, &str) = ("Looking for a controller…", "");
const NOTHING: (&str, &str) =
    ("No controller found", "Connect one to see its buttons light up here.");
const LIGHTS_UP: &str = "Press a button to see it light up here.";
const STEAM_INPUT: &str = "To open the menu with it, turn on Steam Input for Fable in Steam.";
const NOT_READABLE: &str =
    "Its buttons can't light up here. To use it, turn on Steam Input for Fable in Steam.";
const HIDDEN: &str =
    "Another app keeps it hidden from this one, such as HidHide or DS4Windows.";

/// Which controller is connected. Always as high as the longest text needs, so that nothing below
/// moves when one is connected.
fn connected(ui: &mut Ui, p: &Palette, seen: &Seen) {
    const TILE: f32 = 32.0;
    let (name, detail) = match seen {
        Seen::Looking => LOOKING,
        Seen::Nothing => NOTHING,
        Seen::One(Connected { kind, hidden: true, .. }) => (kind.name(), HIDDEN),
        Seen::One(Connected { kind, .. }) if !kind.lights_up() => (kind.name(), NOT_READABLE),
        Seen::One(Connected { kind, .. }) if kind.needs_steam_input() => (kind.name(), STEAM_INPUT),
        Seen::One(Connected { kind, .. }) => (kind.name(), LIGHTS_UP),
    };
    let (tile, mark) = match seen {
        Seen::One(one) if one.kind.needs_steam_input() => (p.gold_soft, p.gold),
        Seen::One(_) => (p.accent_soft, p.accent_highlight),
        Seen::Looking | Seen::Nothing => (p.bg_input, p.text_muted),
    };
    let room = ui.available_width() - TILE - 12.0;
    let small = egui::FontId::proportional(12.0);
    let high = |text: &str| {
        ui.painter().layout(text.to_owned(), small.clone(), p.text_muted, room).size().y
    };
    let details = [NOTHING.1, LIGHTS_UP, STEAM_INPUT, NOT_READABLE, HIDDEN].map(high);
    let bold = egui::FontId::new(14.0, theme::semibold_family());
    let title = ui.painter().layout_no_wrap("A".to_owned(), bold, p.text_primary);
    let height = title.size().y + 2.0 + details.into_iter().fold(0.0, f32::max);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (place, _) =
            ui.allocate_exact_size(vec2(TILE, height.max(TILE)), egui::Sense::hover());
        let square = egui::Rect::from_center_size(place.center(), vec2(TILE, TILE));
        ui.painter().rect_filled(square, 8, tile);
        draw_icon(ui.painter(), square.shrink(7.0), Icon::Gamepad, mark);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let name = RichText::new(name).size(14.0).semibold().color(p.text_primary);
            ui.add(egui::Label::new(name).truncate());
            ui.label(RichText::new(detail).size(12.0).color(p.text_secondary));
        });
    });
}

fn controller(ui: &mut Ui, p: &Palette, now: &mut GameMenuSettings, seen: &Seen) {
    let (kind, held) = match seen {
        Seen::One(one) => (&one.kind, one.held),
        Seen::Looking | Seen::Nothing => (&Kind::Xbox, Held::default()),
    };
    let on = now.overlay && now.menu;
    theme::card_frame(p, false, 12).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if ui.available_width() >= 620.0 {
            ui.columns(2, |columns| {
                columns[0].add_enabled_ui(on, |ui| combination(ui, p, now.pad, kind, &held));
                connected(&mut columns[1], p, seen);
            });
        } else {
            connected(ui, p, seen);
            ui.add_space(8.0);
            ui.add_enabled_ui(on, |ui| combination(ui, p, now.pad, kind, &held));
        }
        ui.add_space(4.0);
        ui.add_enabled_ui(on, |ui| gamepad_picture::show(ui, p, &mut now.pad, kind, &held));
    });
}

/// The chosen buttons. One line each, so that the picture stays where it is.
fn combination(ui: &mut Ui, p: &Palette, pad: u16, kind: &Kind, held: &Held) {
    let text = pad_label(pad, |names| kind.button(names));
    let text = RichText::new(text).size(14.0).semibold().color(p.text_primary);
    ui.add(egui::Label::new(text).truncate());
    let (text, color) = if pad != 0 && held.buttons & pad == pad {
        ("That's it. This opens the menu.", p.accent_highlight)
    } else {
        ("Click the buttons that open the menu together.", p.text_muted)
    };
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate());
}

fn size(ui: &mut Ui, p: &Palette, now: &mut GameMenuSettings) {
    theme::group_title(ui, p, "Size");
    theme::list_group(ui, p, |ui| {
        let (slider, name) = theme::control_row(ui, p, "Text size", "", |ui| {
            // The rail has to stand out from the card.
            ui.visuals_mut().widgets.inactive.bg_fill = p.border_strong;
            ui.visuals_mut().selection.bg_fill = p.accent;
            ui.spacing_mut().slider_width = 110.0;
            let slider = egui::Slider::new(&mut now.font_size, FONT_SIZES)
                .step_by(1.0)
                .custom_formatter(|size, _| ((size * 10.0).round() / 10.0).to_string())
                .trailing_fill(true)
                .suffix(" px");
            ui.add(slider)
        });
        slider.labelled_by(name);
        let scale_name = |scale: Option<f64>| match scale {
            None => "Same as Windows".to_owned(),
            Some(factor) => format!("{:.0}%", factor * 100.0),
        };
        let (choice, name) = theme::control_row(ui, p, "Menu size", "", |ui| {
            egui::ComboBox::from_id_salt("menu_size")
                .selected_text(scale_name(now.scale))
                .icon(|ui, rect, look, _| {
                    draw_icon(ui.painter(), rect, Icon::ChevronDown, look.fg_stroke.color);
                })
                .show_ui(ui, |ui| {
                    let own = now.scale.filter(|s| !SCALES.contains(s));
                    for scale in
                        std::iter::once(None).chain(own.map(Some)).chain(SCALES.map(Some))
                    {
                        ui.selectable_value(&mut now.scale, scale, scale_name(scale));
                    }
                })
                .response
        });
        choice.labelled_by(name);
        let name = "Remember where I put the windows";
        theme::control_row(ui, p, name, "", |ui| {
            theme::pill_toggle(ui, p, &mut now.keep_layout, name);
        });
    });
}
