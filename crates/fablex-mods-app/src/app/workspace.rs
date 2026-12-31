//! The central area: the welcome screen or the active page.

use super::*;

impl ModsApp {
    /// Draws the active page.
    pub(super) fn render_workspace(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        frame: &FrameFacts,
        wide_layout: bool,
    ) {
        let has_game = self.game_dir.is_some();
        let welcome = !has_game
            && matches!(
                self.active_page,
                ActivePage::Home | ActivePage::Mods | ActivePage::Loadouts
            );
        // A page keeps to a width that can be read, in the middle of a large window.
        let mut page = ui.available_rect_before_wrap();
        if !welcome && self.active_page != ActivePage::Mods {
            let spare = page.width() - theme::PAGE_WIDTH;
            page = page.shrink2(vec2((spare * 0.5).max(0.0), 0.0));
        }
        let side = if page.width() < 560.0 { 12 } else { 20 };
        let builder = egui::UiBuilder::new().scope_id(egui::Id::unique("page")).max_rect(page);
        let ui = &mut ui.new_child(builder);
        let central_frame = egui::Frame::new()
            .inner_margin(if welcome {
                Margin::ZERO
            } else {
                Margin::symmetric(side, 14)
            });
        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                // The list on Mods draws only the rows in view, so it scrolls by itself.
                let needed = match self.active_page {
                    ActivePage::DataConflicts | ActivePage::Logs | ActivePage::Bisector
                    | ActivePage::Doctor | ActivePage::Tools | ActivePage::Updates
                    | ActivePage::Loadouts => 360.0,
                    _ => 0.0,
                };
                let id = ("whole_page", self.active_page);
                theme::whole_page_scroll(ui, needed, id, |ui| match self.active_page {
                ActivePage::Doctor => self.render_doctor_page(ui, &p),
                ActivePage::Updates => self.render_updates_page(ui, &p),
                ActivePage::Preferences => self.render_preferences_page(ui, &p),
                ActivePage::FixProblem => self.render_fix_page(ui, &p, frame),
                _ if !has_game => self.render_welcome_screen(ui, &p),
                ActivePage::Home => self.render_home_dashboard(ui, &p),
                ActivePage::Loadouts => self.render_loadouts_page(ui, &p),
                ActivePage::DataConflicts => self.render_data_explorer_page(ui, &p),
                ActivePage::Logs => self.render_logs_page(ui, &p),
                ActivePage::Bisector => self.render_bisector_page(ui, &p),
                ActivePage::Tools => self.render_tools_page(ui, &p),
                ActivePage::Mods => self.render_mods_page(ui, &p, frame, wide_layout),
                });
            });
    }

    fn render_mods_page(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        frame: &FrameFacts,
        wide_layout: bool,
    ) {
        if !frame.has_ready_mods {
            theme::page_header(
                ui,
                p,
                "Mods",
                "Your mods appear here once the setup steps on Home are done.",
                None,
            );
            if ui.button("Go to setup").clicked() {
                self.navigate_to_page(ActivePage::Home);
            }
            return;
        }
        // Small windows show the details of a mod as a page of its own.
        if !wide_layout && self.compact_inspector_open && self.selected_mod_id.is_some() {
            if theme::back_link(ui, p, "Mods") {
                self.compact_inspector_open = false;
            }
            ui.add_space(4.0);
            self.render_inspector_panel(ui, p);
            return;
        }
        self.render_mod_list_pane(ui, p, wide_layout, frame.game_running);
    }
}
