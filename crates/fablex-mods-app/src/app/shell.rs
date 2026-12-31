//! One frame of the window: input, panels, the active page and dialogs.

use super::*;

/// How long a message about a finished action stays on screen.
const TOAST_LIFETIME: Duration = Duration::from_secs(12);

/// Room between the sheet that holds the page and the right edge of the window.
const SHEET_MARGIN: f32 = 8.0;
const SHEET_RADIUS: f32 = 10.0;

/// Facts about the game and window worked out once per frame and shared by the panels.
pub(crate) struct FrameFacts {
    pub(super) game_running: bool,
    pub(super) has_ready_mods: bool,
    pub(super) can_launch_vanilla: bool,
    pub(super) can_launch_modded: bool,
    pub(super) viewport_w: f32,
    pub(crate) attention: Vec<AttentionItem>,
}

/// What the keys need to know about the mod list as it was last drawn.
#[derive(Debug, Default)]
pub(super) struct ListKeys {
    /// The one mod whose row the Tab key stops at.
    pub(super) stop: Option<String>,
    /// The name in that row, which stands for the whole row.
    pub(super) title: Option<egui::Id>,
    /// Something in that row has the keyboard focus.
    pub(super) has_focus: bool,
    /// The row takes the focus as soon as it is drawn.
    pub(super) focus_pending: bool,
    /// Whether the name in that row had the focus in the last frame.
    pub(super) on_title: bool,
    /// How high the visible part of the list was in the last frame.
    pub(super) view_height: f32,
    /// Frames until the row is scrolled back into view, once the list keeps its height.
    pub(super) reveal: u8,
}

/// Scrolls to the control that the Tab key went to.
#[derive(Debug, Default)]
pub(super) struct FocusInView {
    last: Option<egui::Id>,
    /// Frames in which it is still checked. Getting the focus can move a control by a little.
    check: u8,
    scroll_to: Option<egui::Id>,
    /// Frames that have to follow until the scrolled place is shown.
    settle: u8,
}

impl FocusInView {
    fn before_drawing(&mut self, ctx: &egui::Context) {
        if self.settle > 0 {
            self.settle -= 1;
            ctx.request_repaint();
        }
        let Some(id) = self.scroll_to.take() else {
            return;
        };
        // The same request that a screen reader sends. Every control answers it.
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::ScrollIntoView,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        };
        ctx.input_mut(|i| i.events.push(egui::Event::AccessKitActionRequest(request)));
        self.settle = 2;
        ctx.request_repaint();
    }

    /// The mod list scrolls to whole rows itself; `list` is the name of its row.
    fn after_drawing(&mut self, ctx: &egui::Context, list: Option<egui::Id>) {
        let focused = ctx.memory(|m| m.focused());
        if focused != self.last {
            self.last = focused;
            self.check = 3;
        }
        if self.check == 0 {
            return;
        }
        self.check -= 1;
        let Some(id) = focused.filter(|_| focused != list) else {
            return;
        };
        let hidden = ctx
            .read_response(id)
            .is_some_and(|r| !r.interact_rect.expand(1.0).contains_rect(r.rect));
        if hidden {
            self.check = 0;
            self.scroll_to = Some(id);
            ctx.request_repaint();
        } else if self.check > 0 {
            ctx.request_repaint();
        }
    }
}

impl ModsApp {
    /// Renders the complete UI inside `ui` (called by both [`eframe::App::ui`] and
    /// `egui_kittest::Harness`).
    pub fn render(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();

        if self.applied_theme != Some(self.theme_mode)
            || self.applied_accent != Some(self.accent_color)
        {
            theme::apply_albion_theme(&ctx, self.theme_mode, self.accent_color);
            self.applied_theme = Some(self.theme_mode);
            self.applied_accent = Some(self.accent_color);
        }
        if self.applied_scale != Some(self.ui_scale) {
            ctx.set_zoom_factor(self.ui_scale.factor());
            self.applied_scale = Some(self.ui_scale);
        }
        let p = theme::palette(self.theme_mode, self.accent_color);

        self.guard_closing(&ctx);
        self.keep_unsaved_settings(&ctx);

        // Poll single-instance IPC handoff paths every frame.
        if self.poll_ipc() > 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        // Poll background GitHub auto-update checks & verified installs.
        self.poll_update_jobs(&ctx);
        self.poll_save_jobs(&ctx);
        self.poll_fableext_job(&ctx);
        self.poll_game_support();
        self.poll_downloads(&ctx);

        self.collect_folder_opening();
        self.collect_game_search();
        self.collect_setup_check();
        self.collect_file_check();
        self.collect_library_jobs();
        self.collect_background_scan();

        if self.is_waiting_for_jobs() {
            // Neither the mouse nor the keyboard may reach a control behind the progress window.
            ui.disable();
        }

        self.focus_in_view.before_drawing(&ctx);

        // Before anything else sees the keys: the next one may be meant for the game.
        self.game_menu.take_key(&ctx);

        // Escape closes the dialog on top, or the mod details that fill a small window.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !self.close_top_dialog() {
            self.compact_inspector_open = false;
        }

        // Global shortcuts: Ctrl+K (Command Palette), Ctrl+F (Search), Ctrl+Z (Undo)
        let typing = ctx.text_edit_focused();
        if !self.is_waiting_for_jobs()
            && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K))
        {
            self.command_palette_open = !self.command_palette_open;
            if self.command_palette_open {
                self.command_palette_query.clear();
                self.command_palette_selected = 0;
                self.command_palette_focus_pending = true;
            }
        }
        if !self.any_modal_open() {
            if self.has_ready_mods_dir()
                && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F))
            {
                self.active_page = ActivePage::Mods;
                self.search_focus_pending = true;
            }
            if !typing
                && !self.undo_stack.is_empty()
                && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z))
            {
                self.execute_undo();
            }
            if !typing
                && ctx.input(|i| {
                    i.events
                        .iter()
                        .any(|ev| matches!(ev, egui::Event::Text(t) if t == "?"))
                })
            {
                self.shortcuts_overlay_open = true;
            }
        }

        self.handle_section_keys(&ctx);
        self.handle_list_keys(&ctx);

        // Accept drag-and-drop archives or folders onto the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() && self.may_add_mods() {
            self.pending_sources.extend(dropped);
            if self.active_install_plan.is_none() {
                self.advance_install_queue();
            }
        }

        // Good news leaves by itself. Problems stay until they are dismissed.
        if self.auto_refresh_enabled {
            self.toasts
                .retain(|t| t.is_error || t.shown_at.elapsed() < TOAST_LIFETIME);
        }

        let game_running = self.is_game_running();
        let has_ready_mods = self.has_ready_mods_dir();
        let has_exe = self.game_files.has_exe;
        let can_launch_vanilla = !self.in_sample_mode
            && !game_running
            && self.game_dir.is_some()
            && (self.launch_use_steam || has_exe);
        let can_launch_modded = can_launch_vanilla && has_ready_mods && !self.fableext_missing();
        let viewport_w = ctx.content_rect().width();

        let recent_log_errors = self
            .log_entries
            .iter()
            .filter(|e| e.level == LogLevel::Error)
            .count();
        let fableext = self.game_files.can_install.then(|| self.fableext_status());
        let names_of = |mods: &BTreeMap<String, Vec<String>>| -> Vec<String> {
            mods.keys().map(|id| self.mod_name(id)).collect()
        };
        let readiness_checks = evaluate_launch_readiness(&ReadinessInput {
            has_exe,
            bypassed: self.game_files.bypassed,
            install_status: &self.install_status,
            fableext: fableext.as_ref(),
            in_sample_mode: self.in_sample_mode,
            launch_use_steam: self.launch_use_steam,
            vanilla_unmounted: self.vanilla_unmounted,
            game_update_status: &self.game_update_status,
            id_table_status: &self.id_table_status,
            disabled_dep_mods: &names_of(&self.mod_disabled_deps),
            out_of_order_mods: &names_of(&self.out_of_order_mods),
            conflict_count: self.conflict_report.all_conflicts.len(),
            recent_log_errors,
        });
        self.sync_kept_copies();
        self.sync_old_copies();
        self.recover_saves(&ctx, game_running);
        if self.active_page != ActivePage::FixProblem {
            self.fix_items = None;
        }
        let frame = FrameFacts {
            game_running,
            has_ready_mods,
            can_launch_vanilla,
            can_launch_modded,
            viewport_w,
            attention: self.attention_items(game_running, &readiness_checks),
        };

        self.render_header(ui, p, &frame);
        self.render_status_bar(ui, p, &frame);
        // egui names a control after the number of things drawn before it. Below the bars it starts
        // again, so a message that comes or goes does not take the keyboard focus from a control.
        let mut below = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(egui::Id::unique("below_bars"))
                .max_rect(ui.available_rect_before_wrap()),
        );
        let ui = &mut below;
        // The bars and the sidebar are one quiet frame. The page lies on it as a sheet.
        ui.painter().rect_filled(ui.max_rect(), 0.0, p.bg_panel);
        let sidebar = self.sidebar_panel(ui, p, &frame);
        let mut sheet = ui.available_rect_before_wrap();
        sheet.max.x -= SHEET_MARGIN;
        ui.painter().rect_filled(sheet, SHEET_RADIUS, p.bg_deep);
        let mut on_sheet = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(egui::Id::unique("sheet"))
                .max_rect(sheet),
        );
        on_sheet.set_clip_rect(sheet.intersect(ui.clip_rect()));
        let frame_ui = ui;
        let ui = &mut on_sheet;

        // 4. Master-Detail Right Inspector Panel (shown only on ActivePage::Mods)
        let wide_layout = ui.available_width() >= 760.0;
        let has_any_mods = self.report.as_ref().is_some_and(|r| !r.mods.is_empty());
        let show_inspector = self.active_page == ActivePage::Mods
            && has_ready_mods
            && has_any_mods
            && self.selected_mod_id.is_some()
            && wide_layout;

        let mut details = None;
        
        if show_inspector {
            let inspector_frame = egui::Frame::new()
                .inner_margin(Margin::symmetric(16, 12));
            let panel = egui::Panel::right("mod_inspector")
                .resizable(true)
                .default_size(320.0)
                .min_size(self.details_width.clamp(280.0, 460.0))
                .max_size(460.0)
                .frame(inspector_frame)
                .show(ui, |ui| ui.allocate_space(ui.available_size()).1);
            details = Some(panel.inner);
        }

        // The Tab key goes from the top bar to the page, then to the details and the sidebar.
        self.render_workspace(ui, p, &frame, wide_layout);
        if let Some(area) = details {
            theme::fill_area(ui, "details_area", area, |ui| self.render_inspector_panel(ui, &p));
            // Tabs with long names push the edge, as they would inside the panel.
            let needed = (self.tabs_width + 29.0).min(460.0);
            if self.tabs_width > area.width() && needed > self.details_width {
                self.details_width = needed;
                ctx.request_discard("the tabs of the details need more room");
            }
        }
        // What a page paints up to its edges ends at the round corners of the sheet.
        // The bottom bar is drawn already, and must keep its upper edge.
        let painter = frame_ui.painter().with_clip_rect(frame_ui.max_rect());
        let around = Stroke::new(SHEET_MARGIN, p.bg_panel);
        painter.rect_stroke(sheet, SHEET_RADIUS, around, egui::StrokeKind::Outside);
        let edge = Stroke::new(1.0, p.border_subtle);
        painter.rect_stroke(sheet, SHEET_RADIUS, edge, egui::StrokeKind::Inside);
        self.render_sidebar(frame_ui, p, &frame, sidebar);

        // Live Drag-and-Drop Overlay whenever files hover over the window
        let hovered_count = ctx.input(|i| i.raw.hovered_files.len());
        if hovered_count > 0 && has_ready_mods && !game_running {
            theme::paint_drop_overlay(&ctx, &p, hovered_count);
        }

        let busy = self.any_modal_open() || self.folder_opening.dir().is_some();
        self.show_whats_new_once(busy);

        // Paint smooth scrim ONLY when a focused confirmation / overlay modal is active
        if self.any_modal_open() {
            let clicked_outside = theme::paint_modal_scrim(&ctx, &p);
            // These only show something. A question stays until it is answered.
            if clicked_outside {
                self.command_palette_open = false;
                self.shortcuts_overlay_open = false;
                self.whats_new.open = false;
            }
        }

        self.render_install_confirm_modal(&ctx, &p);
        self.render_install_options(&ctx, &p);
        self.render_modpack_dialog(&ctx, &p);
        self.render_remove_confirm_modal(&ctx, &p);
        self.render_disable_guard_modal(&ctx, &p);
        self.render_launch_options_modal(&ctx, &p);
        self.render_vanilla_restore_confirm_modal(&ctx, &p);
        self.render_clear_history_modal(&ctx);
        self.render_command_palette_modal(&ctx, &p);
        self.render_diff_viewer_modal(&ctx, &p);
        self.render_file_preview_modal(&ctx, &p);
        self.render_shortcuts_overlay_modal(&ctx, &p);
        self.render_whats_new(&ctx, &p);
        self.render_save_restore_modal(&ctx, &p);
        self.render_recovered_saves(&ctx, &p);
        self.render_kept_copies_dialog(&ctx, &p);
        self.render_full_message(&ctx);
        self.render_take_links_dialog(&ctx);
        self.render_old_copies_dialog(&ctx, &p);
        self.render_last_session_dialog(&ctx, &p);
        self.render_game_menu_dialog(&ctx, &p);
        self.render_fableext_dialog(&ctx, &p);
        self.render_game_support_dialog(&ctx, &p);
        self.render_game_fit_dialog(&ctx, &p);
        self.render_share_links_modal(&ctx, &p);
        self.render_open_link_modal(&ctx, &p);
        self.render_job_progress(&ctx, &p);
        theme::paint_focus_ring(&ctx, &p);
        self.focus_in_view.after_drawing(&ctx, self.list_keys.title);

        // Last, so a scan asked for by an edit in this frame starts right away.
        self.start_folder_opening(&ctx);
        self.start_game_search(&ctx);
        self.start_setup_check(&ctx);
        self.start_library_jobs(&ctx);
        self.start_background_scan(&ctx);
    }

    /// Ctrl+1 to Ctrl+5 open the pages of the sidebar.
    fn handle_section_keys(&mut self, ctx: &egui::Context) {
        use egui::Key::{Num1, Num2, Num3, Num4, Num5};
        if self.any_modal_open() {
            return;
        }
        for (key, section) in [Num1, Num2, Num3, Num4, Num5].into_iter().zip(Section::ALL) {
            if ctx.input(|i| i.modifiers.command && i.key_pressed(key)) && self.can_open(section) {
                self.navigate_to_page(section.page());
            }
        }
    }

    /// Keys of the mod list. They work while nothing has the focus or while a row has it.
    fn handle_list_keys(&mut self, ctx: &egui::Context) {
        use egui::Key;
        let focused = ctx.memory(|m| m.focused());
        let in_list = self.list_keys.has_focus && focused.is_some();
        if self.active_page != ActivePage::Mods
            || !self.has_ready_mods_dir()
            || self.any_modal_open()
            || egui::Popup::is_any_open(ctx)
            || !(in_list || focused.is_none())
        {
            return;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key) && !i.modifiers.command);
        let alt = ctx.input(|i| i.modifiers.alt);
        let (up, down) = (pressed(Key::ArrowUp), pressed(Key::ArrowDown));
        if up || down {
            // egui would move the focus to whatever is nearest.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        let selected = self.selected_mod_id.clone();
        if alt {
            if let Some(id) = selected.filter(|_| (up || down) && !self.is_game_running()) {
                self.move_mod_by(&id, if up { -1 } else { 1 });
                self.scroll_to_mod = Some(id);
            }
            return;
        }
        if let Some(last) = self.last_visible_mod_ids.len().checked_sub(1) {
            let current = selected
                .as_deref()
                .and_then(|id| self.last_visible_mod_ids.iter().position(|x| x == id));
            let next = match current {
                _ if pressed(Key::Home) => Some(0),
                _ if pressed(Key::End) => Some(last),
                None if up || down => Some(0),
                Some(i) if down => Some((i + 1).min(last)),
                Some(i) if up => Some(i.saturating_sub(1)),
                _ => None,
            };
            if let Some(next) = next {
                let target = self.last_visible_mod_ids[next].clone();
                self.select_mod(target, None);
                self.list_keys.focus_pending = true;
                return;
            }
        }
        // On a button in the row, Space presses that button.
        let on_row = focused.is_none() || focused == self.list_keys.title;
        if on_row && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Space)) {
            if self.bulk_select_mode {
                if let Some(id) = selected {
                    if !self.bulk_selected.remove(&id) {
                        self.bulk_selected.insert(id);
                    }
                }
                return;
            }
            let off = self.report.as_ref().and_then(|r| {
                r.mods.iter().find(|m| Some(&m.mod_id) == selected.as_ref()).map(|m| m.player_off)
            });
            if let (Some(id), Some(off)) = (selected, off) {
                self.request_mod_toggle(id, off);
            }
        } else if pressed(Key::Delete) && !self.is_game_running() {
            let entry = self
                .report
                .as_ref()
                .and_then(|r| r.mods.iter().find(|m| Some(&m.mod_id) == selected.as_ref()));
            if let Some(entry) = entry.filter(|e| e.managed_by_installer) {
                self.pending_remove = Some((entry.mod_id.clone(), entry.name.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_that_moves_when_it_gets_the_focus_is_still_scrolled_to() {
        let mut h = egui_kittest::Harness::builder().with_size([200.0, 100.0]).build_ui_state(
            |ui, view: &mut FocusInView| {
                let ctx = ui.ctx().clone();
                view.before_drawing(&ctx);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let room = ui.available_height();
                    let id = egui::Id::unique("row");
                    // Fits exactly, until it has the focus.
                    let had_focus = view.last == Some(id);
                    ui.add_space(room - 20.0 + if had_focus { 4.0 } else { 0.0 });
                    let (_, place) = ui.allocate_space(vec2(100.0, 20.0));
                    ui.interact(place, id, egui::Sense::click());
                    ui.add_space(200.0);
                });
                view.after_drawing(&ctx, None);
            },
            FocusInView::default(),
        );
        h.run();
        h.key_press(egui::Key::Tab);
        h.run_steps(6);
        let id = h.ctx.memory(|m| m.focused()).expect("the row has the focus");
        let row = h.ctx.read_response(id).unwrap();
        assert!(row.interact_rect.expand(1.0).contains_rect(row.rect), "{row:?}");
    }
}
