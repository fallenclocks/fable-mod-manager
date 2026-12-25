//! The top bar: play, add a mod, switch loadout and search.

use super::*;
use egui::containers::menu::MenuButton;

/// What was picked in the Add mod menu.
#[derive(Clone, Copy)]
enum AddModChoice {
    Archive,
    Folder,
    Tool(ToolsTab),
}

/// Narrower windows, or larger text, have no room for every button of the top bar.
pub(crate) const ROOM_FOR_ALL_BUTTONS: f32 = 560.0;

impl ModsApp {
    /// Draws the top bar and acts on its buttons.
    pub(super) fn render_header(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts) {
        let FrameFacts {
            game_running,
            has_ready_mods,
            can_launch_vanilla,
            can_launch_modded,
            viewport_w,
            ..
        } = *frame;
        let mut exit_sample = false;
        let mut launch_request: Option<LaunchMode> = None;
        let mut preview_loadout_pick: Option<Loadout> = None;

        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(p.bg_panel)
                    .inner_margin(Margin::symmetric(12, 8))
                    .stroke(Stroke::new(1.0, p.border_subtle)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let tight = viewport_w < ROOM_FOR_ALL_BUTTONS;
                    if !tight || self.updater.available_release.is_none() {
                        let (logo_rect, _) =
                            ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                        theme::draw_brand_logo(ui, logo_rect);
                    }
                    if viewport_w >= 860.0 || self.game_dir.is_none() {
                        ui.label(
                            RichText::new("Fable Mod Manager")
                                .size(16.0)
                                .strong()
                                .color(p.text_primary),
                        );
                    }
                    if let Some(ref rel) = self.updater.available_release.clone() {
                        let label = if tight {
                            "Update".to_owned()
                        } else {
                            format!("Update v{}", rel.version)
                        };
                        if ui
                            .button(label)
                            .on_hover_text("A new version of this app is ready to install")
                            .clicked()
                        {
                            self.navigate_to_page(ActivePage::Updates);
                        }
                    }
                    if self.in_sample_mode {
                        theme::badge_pill(ui, "Practice library", p.gold, p.gold_soft);
                        if ui
                            .button("Leave practice")
                            .on_hover_text("Go back and choose your own game")
                            .clicked()
                        {
                            exit_sample = true;
                        }
                    }
                    if self.game_dir.is_none() {
                        return;
                    }

                    // Too little room for everything: this one moves to Launch options.
                    let show_vanilla = viewport_w >= ROOM_FOR_ALL_BUTTONS;
                    theme::push_right(ui, "toolbar_actions", |ui| {
                        if theme::icon_button(
                            ui,
                            &p,
                            Icon::Search,
                            28.0,
                            "Command palette",
                            "Find a mod, page or action (Ctrl+K)",
                            self.command_palette_open,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.command_palette_open = true;
                            self.command_palette_query.clear();
                            self.command_palette_selected = 0;
                            self.command_palette_focus_pending = true;
                        }

                        if has_ready_mods && !self.loadouts.is_empty() && viewport_w >= 980.0 {
                            menu(ui, "Loadout ▾", "Quick loadout", false, &p, |ui| {
                                ui.label(
                                    RichText::new("Preview before switching")
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                for lo in &self.loadouts {
                                    if ui.button(&lo.name).clicked() {
                                        preview_loadout_pick = Some(lo.clone());
                                        ui.close();
                                    }
                                }
                            });
                        }

                        self.add_mod_menu(ui, &p, "Add mod", false);

                        if self.in_sample_mode {
                            return;
                        }
                        if theme::icon_button(
                            ui,
                            &p,
                            Icon::Preferences,
                            28.0,
                            "Launch options",
                            "Launch options",
                            false,
                            false,
                            true,
                        )
                        .clicked()
                        {
                            self.launch_options_open = true;
                        }
                        if show_vanilla
                            && ui
                                .add_enabled(
                                    can_launch_vanilla,
                                    egui::Button::new("Play without mods"),
                                )
                                .on_disabled_hover_text(if game_running {
                                    "The game is already running."
                                } else {
                                    "Fable.exe was not found. You can start through Steam in Launch options."
                                })
                                .clicked()
                        {
                            launch_request = Some(LaunchMode::Vanilla);
                        }

                        let cannot = if game_running {
                            "The game is already running."
                        } else if !has_ready_mods || self.fableext_missing() {
                            "Finish the setup steps on Home first."
                        } else {
                            "Fable.exe was not found. You can start through Steam in Launch options."
                        };
                        // One main action per screen: Play leads on Home and Mods once setup is done.
                        let leads = can_launch_modded
                            && match self.active_page {
                                ActivePage::Mods => true,
                                ActivePage::Home => self.setup_complete(),
                                _ => false,
                            };
                        let play = if leads {
                            theme::primary_button(ui, &p, Some(Icon::Play), "Play with mods", true, "")
                        } else {
                            ui.add_enabled(can_launch_modded, egui::Button::new("Play with mods"))
                                .on_disabled_hover_text(cannot)
                        };
                        if play.clicked() {
                            launch_request = Some(LaunchMode::Modded);
                        }
                    });
                });
            });

        if let Some(lo) = preview_loadout_pick {
            if let Some(ref mods_dir) = self.mods_dir {
                let installed_ids: Vec<String> = self
                    .report
                    .as_ref()
                    .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                    .unwrap_or_default();
                self.loadout_preview = Some(preview_loadout(mods_dir, &lo, &installed_ids));
                self.active_page = ActivePage::Loadouts;
            }
        }
        if exit_sample {
            self.close_game_dir();
        }
        if let Some(mode) = launch_request {
            self.trigger_launch(mode);
        }
    }

    /// The one place to add mods: a zip, a folder, or another source.
    pub(crate) fn add_mod_menu(&mut self, ui: &mut Ui, p: &Palette, label: &str, primary: bool) {
        let game_running = self.is_game_running();
        let enabled = self.has_ready_mods_dir() && !game_running;
        let mut choice: Option<AddModChoice> = None;
        ui.add_enabled_ui(enabled, |ui| {
            let response = menu(ui, &format!("{label} ▾"), label, primary && enabled, p, |ui| {
                for (text, picked) in [
                    ("From a zip file…", AddModChoice::Archive),
                    ("From a folder…", AddModChoice::Folder),
                ] {
                    if ui.button(text).clicked() {
                        choice = Some(picked);
                        ui.close();
                    }
                }
                ui.separator();
                for tab in [
                    ToolsTab::Downloads,
                    ToolsTab::ImportProfile,
                    ToolsTab::ModCreator,
                ] {
                    if ui.button(tab.title()).on_hover_text(tab.summary()).clicked() {
                        choice = Some(AddModChoice::Tool(tab));
                        ui.close();
                    }
                }
            });
            response.on_disabled_hover_text(if game_running {
                "Close the game before adding mods."
            } else {
                "Finish the setup steps on Home first."
            });
        });
        let picked = match choice {
            Some(AddModChoice::Archive) => self.platform.pick_mod_archive(),
            Some(AddModChoice::Folder) => self.platform.pick_mod_folder(),
            Some(AddModChoice::Tool(tab)) => {
                self.open_tool(tab);
                None
            }
            None => None,
        };
        if let Some(path) = picked {
            self.queue_install_path(path);
        }
    }
}

/// The entries of a menu, which scroll when there are more than fit in `room`.
pub(super) fn menu_items(ui: &mut Ui, room: f32, content: impl FnOnce(&mut Ui)) {
    // egui would otherwise stop a menu at 400 points, however tall the window is.
    ui.set_max_height(room);
    egui::ScrollArea::vertical().max_height(room).show(ui, content);
}

/// A button that opens a menu. Screen readers hear `name` rather than the arrow in `text`.
pub(super) fn menu(
    ui: &mut Ui,
    text: &str,
    name: &str,
    primary: bool,
    p: &Palette,
    content: impl FnOnce(&mut Ui),
) -> egui::Response {
    let mut label = RichText::new(text);
    if primary {
        label = label.strong().color(p.on_accent);
    }
    let mut button = egui::Button::new(label).sense(theme::click_sense(ui));
    if primary {
        button = button.fill(p.accent);
    }
    // A long menu scrolls in a small window instead of running off its edge.
    let window = ui.ctx().content_rect();
    let y = ui.next_widget_position().y;
    // It opens to the side with more room.
    let room = (window.bottom() - y).max(y - window.top()) - 50.0;
    theme::next_row_unless_room(ui, text);
    // egui remembers an open menu by its button's id. An id of its own keeps the menu open when a
    // background scan adds or removes something above the button.
    let scope = egui::UiBuilder::new().scope_id(egui::Id::unique(("menu", name)));
    let (response, _) = ui
        .scope_builder(scope, |ui| {
            MenuButton::from_button(button).ui(ui, |ui| {
                menu_items(ui, room.max(200.0), content);
            })
        })
        .inner;
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response
}
