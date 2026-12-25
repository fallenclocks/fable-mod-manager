//! One frame of the window: input, panels, the active page and dialogs.

use super::*;

/// How long a message about a finished action stays on screen.
const TOAST_LIFETIME: Duration = Duration::from_secs(12);

/// Facts about the game and window worked out once per frame and shared by the panels.
pub(crate) struct FrameFacts {
    pub(super) game_running: bool,
    pub(super) has_ready_mods: bool,
    pub(super) can_launch_vanilla: bool,
    pub(super) can_launch_modded: bool,
    pub(super) viewport_w: f32,
    pub(crate) attention: Vec<AttentionItem>,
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

        // Escape closes the dialog on top, or the mod details that fill a small window.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !self.close_top_dialog() {
            self.compact_inspector_open = false;
        }

        // Global shortcuts: Ctrl+K (Command Palette), Ctrl+F (Search), Ctrl+Z (Undo)
        let wants_kb = ctx.egui_wants_keyboard_input();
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
            if !wants_kb
                && !self.undo_stack.is_empty()
                && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z))
            {
                self.execute_undo();
            }
            if !wants_kb
                && ctx.input(|i| {
                    i.events
                        .iter()
                        .any(|ev| matches!(ev, egui::Event::Text(t) if t == "?"))
                })
            {
                self.shortcuts_overlay_open = true;
            }
        }

        // Mod-list keyboard navigation (Up/Down select, Space toggle, Alt+Up/Down reorder, Delete remove)
        if self.active_page == ActivePage::Mods
            && self.has_ready_mods_dir()
            && !self.any_modal_open()
            && !wants_kb
            && ctx.memory(|m| m.focused().is_none())
        {
            let (alt_up, alt_down, up, down, space, delete) = ctx.input(|i| {
                (
                    i.modifiers.alt && i.key_pressed(egui::Key::ArrowUp),
                    i.modifiers.alt && i.key_pressed(egui::Key::ArrowDown),
                    !i.modifiers.alt && !i.modifiers.command && i.key_pressed(egui::Key::ArrowUp),
                    !i.modifiers.alt
                        && !i.modifiers.command
                        && i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Space),
                    i.key_pressed(egui::Key::Delete),
                )
            });
            if alt_up && !self.is_game_running() {
                if let Some(id) = self.selected_mod_id.clone() {
                    self.move_mod_by(&id, -1);
                }
            } else if alt_down && !self.is_game_running() {
                if let Some(id) = self.selected_mod_id.clone() {
                    self.move_mod_by(&id, 1);
                }
            } else if (up || down) && !self.last_visible_mod_ids.is_empty() {
                let cur_idx = self
                    .selected_mod_id
                    .as_deref()
                    .and_then(|id| self.last_visible_mod_ids.iter().position(|x| x == id));
                let next_idx = match (cur_idx, down) {
                    (Some(i), true) => (i + 1).min(self.last_visible_mod_ids.len() - 1),
                    (Some(i), false) => i.saturating_sub(1),
                    (None, _) => 0,
                };
                let target = self.last_visible_mod_ids[next_idx].clone();
                self.select_mod(target, None);
            } else if space {
                if let Some(sel) = self.selected_mod_id.clone() {
                    if let Some(cur_off) = self
                        .report
                        .as_ref()
                        .and_then(|r| r.mods.iter().find(|m| m.mod_id == sel))
                        .map(|m| m.player_off)
                    {
                        self.request_mod_toggle(sel, cur_off);
                    }
                }
            } else if delete && !self.is_game_running() {
                if let Some(sel) = self.selected_mod_id.clone() {
                    if let Some(entry) = self
                        .report
                        .as_ref()
                        .and_then(|r| r.mods.iter().find(|m| m.mod_id == sel))
                    {
                        if entry.managed_by_installer {
                            self.pending_remove = Some((entry.mod_id.clone(), entry.name.clone()));
                        }
                    }
                }
            }
        }

        // Accept drag-and-drop archives or folders onto the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            if self.is_game_running() {
                self.push_toast(
                    true,
                    "Close the game before adding mods.".to_owned(),
                    None,
                );
            } else if !self.has_ready_mods_dir() {
                self.push_toast(
                    true,
                    "Finish the setup steps on Home before adding mods.".to_owned(),
                    None,
                );
            } else {
                for path in dropped {
                    self.pending_sources.push_back(path);
                }
                if self.active_install_plan.is_none() {
                    self.advance_install_queue();
                }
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
        let frame = FrameFacts {
            game_running,
            has_ready_mods,
            can_launch_vanilla,
            can_launch_modded,
            viewport_w,
            attention: self.attention_items(game_running, &readiness_checks),
        };

        self.render_header(ui, p, &frame);
        self.render_update_question(ui, p);
        self.render_opening_folder(ui, p);
        self.render_recovered_saves(ui, &p);
        self.render_attention_line(ui, p, &frame);

        // The latest message has its own bar, so it never covers a control.
        let dialog_open = self.any_modal_open();
        match theme::paint_toast_bar(ui, &p, &self.toasts, !dialog_open) {
            ToastAction::None => {}
            ToastAction::Dismiss(id) => self.toasts.retain(|t| t.id != id),
            ToastAction::Undo(id) => {
                self.toasts.retain(|t| t.id != id);
                self.execute_undo();
            }
        }
        self.render_sidebar(ui, p, &frame);

        // 4. Master-Detail Right Inspector Panel (shown only on ActivePage::Mods)
        let wide_layout = ui.available_width() >= 760.0;
        let has_any_mods = self.report.as_ref().is_some_and(|r| !r.mods.is_empty());
        let show_inspector = self.active_page == ActivePage::Mods
            && has_ready_mods
            && has_any_mods
            && self.selected_mod_id.is_some()
            && wide_layout;

        if show_inspector {
            let inspector_frame = egui::Frame::new()
                .fill(p.bg_panel)
                .inner_margin(Margin::symmetric(14, 10))
                .stroke(Stroke::new(1.0, p.border_subtle));
            egui::Panel::right("mod_inspector")
                .resizable(true)
                .default_size(320.0)
                .min_size(280.0)
                .max_size(460.0)
                .frame(inspector_frame)
                .show(ui, |ui| {
                    self.render_inspector_panel(ui, &p);
                });
        }

        self.render_workspace(ui, p, &frame, wide_layout);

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
        self.render_old_copies_dialog(&ctx, &p);
        self.render_fableext_dialog(&ctx, &p);
        self.render_share_links_modal(&ctx, &p);
        self.render_open_link_modal(&ctx, &p);
        self.render_job_progress(&ctx, &p);
        theme::paint_focus_ring(&ctx, &p);

        // Last, so a scan asked for by an edit in this frame starts right away.
        self.start_folder_opening(&ctx);
        self.start_game_search(&ctx);
        self.start_setup_check(&ctx);
        self.start_library_jobs(&ctx);
        self.start_background_scan(&ctx);
    }
}
