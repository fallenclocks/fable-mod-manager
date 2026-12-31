//! **Settings > In-game menu**: a card, and the dialog that changes FableExt's keys, controller
//! buttons and size. Nothing is written before **Save**.

use egui::{Margin, RichText, Ui};

use crate::app::ModsApp;
use crate::game_menu::{
    chord_from_press, key_label, pad_label, GameMenuSettings, FONT_SIZES, PAD_BUTTONS,
};
use crate::theme::{self, Palette};

/// Menu sizes to choose from. A different one from the file is shown too.
const SCALES: [f64; 8] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyFor {
    Menu,
    Console,
    Explorer,
}

#[derive(Debug)]
struct Editing {
    /// What the file held when the dialog opened.
    saved: GameMenuSettings,
    now: GameMenuSettings,
    /// The next key pressed is for this.
    waiting: Option<KeyFor>,
    /// The key pressed last can't be used.
    refused: bool,
    /// Why saving failed.
    error: Option<String>,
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
                    now: saved.clone(),
                    saved,
                    waiting: None,
                    refused: false,
                    error: None,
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

    /// The card on the Settings page.
    pub(crate) fn render_game_menu_settings(&mut self, ui: &mut Ui, p: &Palette) {
        let mut open = false;
        theme::card_frame(p, false, 12)
            .inner_margin(Margin::symmetric(15, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("In-game menu").size(14.5).strong().color(p.text_primary));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("The FableExt menu you open while playing.")
                            .color(p.text_secondary),
                    );
                    let button = egui::Button::new("Keys, buttons and size…");
                    open = ui
                        .add_enabled(self.has_ready_mods_dir(), button)
                        .on_disabled_hover_text("Set up FableExt first.")
                        .clicked();
                });
            });
        ui.add_space(8.0);
        if open {
            self.open_game_menu();
        }
    }

    pub(crate) fn render_game_menu_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(editing) = &mut self.game_menu.editing else {
            return;
        };
        let (mut save, mut cancel) = (false, false);
        theme::dialog("In-game menu", 470.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                let mut shown = editing.now.overlay && editing.now.menu;
                if theme::checkbox(ui, p, &mut shown, "Show the menu in the game").changed() {
                    editing.now.menu = shown;
                    // The console and warnings may stay when only the menu goes.
                    editing.now.overlay |= shown;
                }
                ui.add_enabled_ui(editing.now.overlay, |ui| {
                    keys(ui, p, editing);
                    ui.add_space(8.0);
                    controller(ui, p, &mut editing.now);
                    ui.add_space(8.0);
                    size(ui, p, &mut editing.now);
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

fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).strong().color(p.text_primary));
}

fn keys(ui: &mut Ui, p: &Palette, editing: &mut Editing) {
    ui.add_space(8.0);
    heading(ui, p, "Keys");
    let waiting = editing.waiting;
    let mut choose = |ui: &mut Ui, target: KeyFor, name: &str, key: String| {
        let text = if waiting == Some(target) { "Press a key…".to_owned() } else { key };
        let button = ui.add(egui::Button::new(text.as_str()).min_size(egui::vec2(120.0, 0.0)));
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} key: {text}"))
        });
        if button.clicked() {
            editing.waiting = (waiting != Some(target)).then_some(target);
            editing.refused = false;
        }
    };
    let now = &mut editing.now;
    ui.horizontal_wrapped(|ui| {
        ui.label("Open the menu");
        let key = now.menu_key.map_or_else(|| "No key".to_owned(), key_label);
        choose(ui, KeyFor::Menu, "Menu", key);
        if now.menu_key.is_some() && ui.button("Remove key").clicked() {
            now.menu_key = None;
        }
    });
    ui.horizontal_wrapped(|ui| {
        theme::checkbox(ui, p, &mut now.console, "Console, for commands");
        choose(ui, KeyFor::Console, "Console", key_label(now.console_key));
    });
    ui.horizontal_wrapped(|ui| {
        theme::checkbox(ui, p, &mut now.explorer, "Object explorer, for mod makers");
        choose(ui, KeyFor::Explorer, "Object explorer", key_label(now.explorer_key));
    });
    let note = if editing.refused {
        RichText::new("That key can't be used. Try an F key, a letter or a number.").color(p.coral)
    } else {
        RichText::new("Letters and numbers may also do something in the game.")
            .color(p.text_secondary)
    };
    ui.label(note.size(12.0));
}

fn controller(ui: &mut Ui, p: &Palette, now: &mut GameMenuSettings) {
    heading(ui, p, "Controller");
    ui.label(format!("Press together to open the menu: {}", pad_label(now.pad)));
    ui.horizontal_wrapped(|ui| {
        for (bit, (_, label)) in PAD_BUTTONS.iter().enumerate() {
            let on = now.pad & (1 << bit) != 0;
            if ui.add(egui::Button::new(*label).selected(on)).clicked() {
                now.pad ^= 1 << bit;
            }
        }
    });
}

fn size(ui: &mut Ui, p: &Palette, now: &mut GameMenuSettings) {
    heading(ui, p, "Size");
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Text size");
        let slider = egui::Slider::new(&mut now.font_size, FONT_SIZES)
            .step_by(1.0)
            .min_decimals(0)
            .max_decimals(1)
            .trailing_fill(true)
            .suffix(" px");
        ui.add(slider).labelled_by(label.id);
    });
    let name = |scale: Option<f64>| match scale {
        None => "Same as Windows".to_owned(),
        Some(factor) => format!("{:.0}%", factor * 100.0),
    };
    egui::ComboBox::from_label("Menu size").selected_text(name(now.scale)).show_ui(ui, |ui| {
        let own = now.scale.filter(|s| !SCALES.contains(s));
        for scale in std::iter::once(None).chain(own.map(Some)).chain(SCALES.map(Some)) {
            ui.selectable_value(&mut now.scale, scale, name(scale));
        }
    });
    theme::checkbox(ui, p, &mut now.keep_layout, "Remember where I put the windows");
}
