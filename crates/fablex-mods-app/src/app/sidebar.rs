//! The navigation sidebar: five destinations and a few small utilities.

use super::*;

impl ModsApp {
    fn sidebar_expanded(&self, frame: &FrameFacts) -> bool {
        self.sidebar_collapsed_override
            .map_or(frame.viewport_w >= 800.0, |collapsed| !collapsed)
    }

    /// Whether a section can be opened yet.
    pub(super) fn can_open(&self, section: Section) -> bool {
        match section {
            Section::Home | Section::Fix | Section::Settings => true,
            Section::Mods => self.game_dir.is_some(),
            Section::Loadouts => self.has_ready_mods_dir(),
        }
    }

    /// Takes the room for the sidebar, which [`Self::render_sidebar`] fills later.
    pub(super) fn sidebar_panel(&self, ui: &mut Ui, p: Palette, frame: &FrameFacts) -> Rect {
        egui::Panel::left("nav_rail")
            .exact_size(if self.sidebar_expanded(frame) { 176.0 } else { 48.0 })
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(p.bg_panel)
                    .inner_margin(Margin { left: 8, right: 8, top: 2, bottom: 4 }),
            )
            .show(ui, |ui| ui.allocate_space(ui.available_size()).1)
            .inner
    }

    /// Draws the sidebar and acts on its buttons.
    pub(super) fn render_sidebar(&mut self, ui: &mut Ui, p: Palette, frame: &FrameFacts, area: Rect) {
        let expanded = self.sidebar_expanded(frame);
        let current = self.active_section();
        let mods_badge = self.report.as_ref().filter(|r| !r.mods.is_empty()).map(|r| {
            let on = r.mods.iter().filter(|m| !m.player_off).count();
            format!("{on}/{}", r.mods.len())
        });

        let mut target: Option<Section> = None;
        let mut utility: Option<&'static str> = None;
        let (theme_icon, theme_label) = match self.theme_mode {
            ThemeMode::Dark => (Icon::Sun, "Light mode"),
            ThemeMode::Light => (Icon::Moon, "Dark mode"),
        };
        let utilities = [
            (
                Icon::SidebarToggle,
                "Toggle sidebar",
                if expanded { "Hide the names" } else { "Show the names" },
                true,
            ),
            (theme_icon, theme_label, "Switch between dark and light", true),
            (
                Icon::Folder,
                "Open mods folder",
                "Open the mods folder in Explorer",
                frame.has_ready_mods,
            ),
            (
                Icon::Refresh,
                "Refresh",
                "Look for changes on disk",
                self.game_dir.is_some(),
            ),
        ];

        theme::fill_area(ui, "sidebar_area", area, |ui| {
                // Lists fade out into the colour behind them.
                ui.visuals_mut().panel_fill = p.bg_panel;
                ui.spacing_mut().item_spacing.y = if expanded { 2.0 } else { 3.0 };
                let count = Section::ALL.len() + utilities.len();
                // A small window leaves little room: the icons shrink a bit first.
                let fitting = (ui.available_height() / count as f32 - 4.0).floor();
                let size = fitting.clamp(23.0, 28.0);
                let nav_size = if fitting >= 32.0 { 32.0 } else { size };
                let mut nav_buttons = |ui: &mut Ui| {
                    for section in Section::ALL {
                        let enabled = self.can_open(section);
                        let badge = match section {
                            Section::Mods => mods_badge.as_deref(),
                            _ => None,
                        };
                        let finder = section == Section::Fix && self.bisect_session.is_some();
                        let button = theme::sidebar_nav_button(
                            ui,
                            &p,
                            section.icon(),
                            section.label(),
                            if finder {
                                "The crash finder is running. Some mods may be off for now."
                            } else if enabled {
                                section.tooltip()
                            } else {
                                "Finish the setup steps on Home first"
                            },
                            expanded,
                            current == section,
                            badge,
                            enabled,
                            nav_size,
                        );
                        if finder {
                            // Also there while the status bar says something else.
                            let at = if expanded {
                                button.rect.right_center() - vec2(14.0, 0.0)
                            } else {
                                button.rect.right_top() + vec2(-6.0, 6.0)
                            };
                            ui.painter().circle(at, 4.5, p.gold, Stroke::new(1.0, p.bg_panel));
                            ui.ctx().accesskit_node_builder(button.id, |node| {
                                node.set_description("The crash finder is running");
                            });
                        }
                        if button.clicked() {
                            target = Some(section);
                        }
                    }
                };

                let refreshing = self.is_rehashing();
                let mut utility_buttons = |ui: &mut Ui| {
                    for (icon, label, tip, enabled) in utilities {
                        if label == "Refresh" && refreshing {
                            ui.add_sized([size, size], egui::Spinner::new().size(16.0))
                                .on_hover_text("Reading your mods again…");
                            continue;
                        }
                        if theme::icon_button(ui, &p, icon, size, label, tip, false, false, enabled)
                            .clicked()
                        {
                            utility = Some(label);
                        }
                    }
                };
                // A small window can be too low for both groups of icons.
                if !expanded && ui.available_height() < (size + 3.0) * count as f32 {
                    ScrollArea::vertical()
                        .id_salt("nav_rail_scroll")
                        // The bar would lie on the icons.
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            nav_buttons(ui);
                            utility_buttons(ui);
                        });
                    return;
                }
                nav_buttons(ui);
                let bottom = if expanded { Align::Min } else { Align::Center };
                ui.with_layout(egui::Layout::bottom_up(bottom), |ui| {
                    if expanded {
                        ui.horizontal(&mut utility_buttons);
                    } else {
                        utility_buttons(ui);
                    }
                });
            });

        if let Some(section) = target {
            self.navigate_to_page(section.page());
        }
        match utility {
            Some("Toggle sidebar") => self.sidebar_collapsed_override = Some(expanded),
            Some("Open mods folder") => self.open_mods_folder(),
            Some("Refresh") => self.refresh_and_rehash(),
            Some(_) => self.toggle_theme(),
            None => {}
        }
    }

    /// Opens the game folder in Explorer.
    pub(crate) fn open_game_folder(&mut self) {
        if let Some(ref dir) = self.game_dir {
            if let Err(err) = self.platform.open_local_path(dir) {
                self.push_toast(true, err, None);
            }
        }
    }

    /// Opens the mods folder in Explorer.
    pub(crate) fn open_mods_folder(&mut self) {
        if let Some(ref dir) = self.mods_dir {
            if let Err(err) = self.platform.open_local_path(dir) {
                self.push_toast(true, err, None);
            }
        }
    }
}
