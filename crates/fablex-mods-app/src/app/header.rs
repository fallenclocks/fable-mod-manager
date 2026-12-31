//! The top bar: play, add a mod, switch loadout and search.

use crate::theme::Weight as _;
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

/// Below this the search is only an icon.
const ROOM_FOR_SEARCH: f32 = 940.0;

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
                    .inner_margin(Margin { left: 12, right: 8, top: 9, bottom: 9 }),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Equally high with and without buttons, so the page below never moves.
                    ui.set_min_height(30.0);
                    let (logo_rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    theme::draw_brand_logo(ui, logo_rect);
                    if viewport_w >= 860.0 || self.game_dir.is_none() {
                        ui.label(
                            RichText::new("Fable Mod Manager")
                                .size(14.0)
                                .semibold()
                                .color(p.text_primary),
                        );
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
                        const SEARCH: &str = "Command palette";
                        const TIP: &str = "Find a mod, page or action (Ctrl+K)";
                        let open = self.command_palette_open;
                        if if viewport_w >= ROOM_FOR_SEARCH {
                            theme::search_opener(ui, &p, 210.0, SEARCH).on_hover_text(TIP)
                        } else {
                            theme::icon_button(ui, &p, Icon::Search, 28.0, SEARCH, TIP, open, false, true)
                        }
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
                        // It keeps its size while the game runs, so nothing beside it moves.
                        let leads = (can_launch_modded || game_running)
                            && match self.active_page {
                                ActivePage::Mods => true,
                                ActivePage::Home => self.setup_complete(),
                                _ => false,
                            };
                        let play = if leads {
                            theme::primary_button(ui, &p, Some(Icon::Play), "Play with mods", can_launch_modded, cannot)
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

    /// The one place to add mods: an archive, a folder, or another source.
    pub(crate) fn add_mod_menu(&mut self, ui: &mut Ui, p: &Palette, label: &str, primary: bool) {
        let game_running = self.is_game_running();
        let enabled = self.has_ready_mods_dir() && !game_running;
        let mut choice: Option<AddModChoice> = None;
        ui.add_enabled_ui(enabled, |ui| {
            let response = menu(ui, &format!("{label} ▾"), label, primary && enabled, p, |ui| {
                for (text, picked) in [
                    ("From a file…", AddModChoice::Archive),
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
    let more = text == "…";
    let color = if primary { p.on_accent } else { p.text_primary };
    // The arrow and the dots are drawn, so they look the same in every font.
    let words = text.trim_end_matches(['▾', '…']).trim_end();
    let label = if more { RichText::new("      ") } else { RichText::new(format!("{words}     ")) };
    let label = if primary { label.semibold().color(color) } else { label };
    let mut button = egui::Button::new(label).sense(theme::click_sense(ui));
    if primary {
        button = button.fill(p.accent).stroke(Stroke::NONE);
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
            if more {
                // Quiet until the pointer is near: every row of a list has one.
                let widgets = &mut ui.visuals_mut().widgets;
                for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.open] {
                    state.bg_stroke = Stroke::NONE;
                }
                widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                widgets.hovered.weak_bg_fill = p.hover;
            }
            MenuButton::from_button(button).ui(ui, |ui| {
                menu_items(ui, room.max(200.0), content);
            })
        })
        .inner;
    let enabled = ui.is_enabled();
    let color = if enabled { color } else { p.text_secondary };
    let (icon, middle, side) = if more {
        let color = if response.hovered() { p.text_primary } else { p.text_secondary };
        ((Icon::More, color), response.rect.center(), 16.0)
    } else {
        ((Icon::ChevronDown, color), response.rect.right_center() - vec2(15.0, 0.0), 11.0)
    };
    let place = Rect::from_center_size(middle, vec2(side, side));
    theme::draw_icon(ui.painter(), place, icon.0, icon.1);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response
}
