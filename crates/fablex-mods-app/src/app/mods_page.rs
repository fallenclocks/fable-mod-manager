//! The Mods page: filters and the mod list.

use crate::theme::Weight as _;
use crate::wording::count;
use super::header::{menu, menu_items};
use super::*;

impl ModsApp {
    pub(super) fn render_mod_list_pane(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        wide_layout: bool,
        game_running: bool,
    ) {
        let mods_snapshot = self.ordered_mod_entries();
        let total_count = mods_snapshot.len();
        let disabled_count = mods_snapshot.iter().filter(|m| m.player_off).count();
        let enabled_count = total_count.saturating_sub(disabled_count);
        let fav_count = mods_snapshot
            .iter()
            .filter(|m| self.mod_layout.favorites.contains(&m.mod_id))
            .count();

        let mut reset_order_clicked = false;
        let mut auto_sort_clicked = false;
        let mut bulk_action: Option<bool> = None;
        let mut toggle_density_clicked = false;
        // With little room, a bar of buttons would push the list out of the window.
        let low = ui.available_height() < 300.0;

        if total_count > 0 {
            ui.horizontal_wrapped(|ui| {
                let (all, on, off) = (
                    format!("All ({total_count})"),
                    format!("On ({enabled_count})"),
                    format!("Off ({disabled_count})"),
                );
                let choices = [
                    (ModListFilter::All, all.as_str()),
                    (ModListFilter::Enabled, on.as_str()),
                    (ModListFilter::Disabled, off.as_str()),
                ];
                if let Some(filter) = theme::segmented(ui, p, &choices, self.mod_filter) {
                    self.mod_filter = filter;
                }

                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .desired_width(if low && self.bulk_select_mode { 70.0 } else { 140.0 })
                        // Room for the button that clears it, so nothing beside it ever moves.
                        .margin(Margin { left: 28, right: 28, top: 6, bottom: 6 })
                        .hint_text("Search mods"),
                );
                search.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search mods")
                });
                let glass = Rect::from_center_size(
                    pos2(search.rect.left() + 15.0, search.rect.center().y),
                    vec2(13.0, 13.0),
                );
                theme::draw_icon(ui.painter(), glass, Icon::Search, p.text_muted);
                if self.search_focus_pending {
                    search.request_focus();
                    self.search_focus_pending = false;
                }
                if !self.search_query.is_empty() {
                    let field = search.rect;
                    let at = Rect::from_min_max(
                        pos2(field.right() - 28.0, field.top()),
                        field.right_bottom(),
                    );
                    let cross = egui::Button::new(RichText::new("×").size(15.0).color(p.text_secondary))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE);
                    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(at));
                    inside.spacing_mut().button_padding = egui::Vec2::ZERO;
                    let clear = inside.add_sized(at.size(), cross);
                    clear.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear")
                    });
                    if clear.on_hover_text("Clear the search").clicked() {
                        self.search_query.clear();
                    }
                }

                menu(ui, "View ▾", "View", false, p, |ui| {
                    self.render_view_menu(ui, p, &mods_snapshot, fav_count, &mut toggle_density_clicked);
                });

                if self.bulk_select_mode && low {
                    let label = format!("Selected: {}", self.bulk_selected.len());
                    menu(ui, &format!("{label} ▾"), &label, false, p, |ui| {
                        bulk_action = self.bulk_buttons(ui, &mods_snapshot);
                    });
                }

                let has_ooo = !self.out_of_order_mods.is_empty();
                if total_count > 1 && (has_ooo || self.explicit_load_order.is_some())
                {
                    menu(ui, "Load order ▾", "Load order", false, p, |ui| {
                        // The menu stays while the game runs, so nothing beside it moves.
                        if ui
                            .add_enabled(!game_running, egui::Button::new("Fix load order"))
                            .on_disabled_hover_text("Close the game first.")
                            .on_hover_text("Puts every mod after the mods it needs")
                            .clicked()
                        {
                            auto_sort_clicked = true;
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                !game_running && self.explicit_load_order.is_some(),
                                egui::Button::new("Reset order"),
                            )
                            .on_hover_text("Go back to the automatic order")
                            .clicked()
                        {
                            reset_order_clicked = true;
                            ui.close();
                        }
                    });
                }

                // Filters chosen in the menu stay visible, so a short list is never a mystery.
                if let Some(tag) = self.format_filter {
                    if ui
                        .button(format!("Only {} ×", tag.label()))
                        .on_hover_text("Show all types")
                        .clicked()
                    {
                        self.format_filter = None;
                    }
                }
                if self.favorites_only
                    && ui
                        .button("Only favorites ×")
                        .on_hover_text("Show all mods")
                        .clicked()
                {
                    self.favorites_only = false;
                }
                if self.conflicts_only
                    && ui
                        .button("Only file conflicts ×")
                        .on_hover_text("Show all mods")
                        .clicked()
                {
                    self.conflicts_only = false;
                }
                if self.sort_mode != ModSortMode::LoadOrder
                    && ui
                        .button(format!("Sorted: {} ×", self.sort_mode.label()))
                        .on_hover_text("Show in load order")
                        .clicked()
                {
                    self.sort_mode = ModSortMode::LoadOrder;
                }
            });

            if self.categories_bar_open {
                ui.add_space(5.0);
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Add default categories").clicked() {
                                let existing: BTreeSet<String> = self
                                    .mod_layout
                                    .separators
                                    .iter()
                                    .map(|s| s.id.clone())
                                    .collect();
                                for sep in ModLayout::default_separators() {
                                    if !existing.contains(&sep.id) {
                                        self.mod_layout.separators.push(sep);
                                    }
                                }
                                self.save_mod_layout();
                            }
                            let lbl = ui.label("New category");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_category_input)
                                    .desired_width(120.0)
                                    .hint_text("Category title"),
                            )
                            .labelled_by(lbl.id);
                            for key in theme::CATEGORY_COLOR_KEYS {
                                let (fg, bg) = theme::category_colors(p, Some(key));
                                let active = self.new_category_color == key;
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("●").size(12.0).color(fg))
                                            .fill(if active { bg } else { Color32::TRANSPARENT })
                                            .stroke(Stroke::new(
                                                1.0,
                                                if active { fg } else { p.border_subtle },
                                            ))
                                            .corner_radius(CornerRadius::same(8)),
                                    )
                                    .on_hover_text(format!("Category color: {key}"))
                                    .clicked()
                                {
                                    self.new_category_color = key.to_owned();
                                }
                            }
                            if ui.button("Add category").clicked() {
                                let title = self.new_category_input.trim().to_owned();
                                if !title.is_empty() {
                                    let id = title
                                        .to_ascii_lowercase()
                                        .chars()
                                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                                        .collect::<String>();
                                    if !self.mod_layout.separators.iter().any(|s| s.id == id) {
                                        self.mod_layout.separators.push(CategorySeparator {
                                            id,
                                            title,
                                            collapsed: false,
                                            color: Some(self.new_category_color.clone()),
                                        });
                                        self.save_mod_layout();
                                    }
                                    self.new_category_input.clear();
                                }
                            }
                        });
                    });
            }

            if self.bulk_select_mode && !low {
                ui.add_space(5.0);
                egui::Frame::new()
                    .fill(p.bg_card)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("Selected: {}", self.bulk_selected.len()))
                                    .semibold()
                                    .color(p.accent_highlight),
                            );
                            bulk_action = self.bulk_buttons(ui, &mods_snapshot);
                        });
                    });
            }
            ui.add_space(8.0);
        }

        if toggle_density_clicked {
            self.toggle_density();
        }
        if auto_sort_clicked {
            self.auto_sort_load_order();
        }
        if reset_order_clicked {
            if let Some(ref mods_dir) = self.mods_dir.clone() {
                let prev = self.explicit_load_order.clone();
                if let Err(err) = clear_load_order(mods_dir) {
                    self.push_toast(true, err.to_string(), None);
                } else {
                    self.push_toast(
                        false,
                        "Load order reset. Mods now load in the automatic order."
                            .to_owned(),
                        Some(UndoEntry::LoadOrder {
                            previous_order: prev,
                            label: "resetting load order".to_owned(),
                        }),
                    );
                    self.refresh_switches();
                }
            }
        }
        if let Some(enable_val) = bulk_action {
            let ids: Vec<String> = self.bulk_selected.iter().cloned().collect();
            self.apply_bulk_mod_switch(&ids, enable_val, "bulk mod switch");
        }

        if mods_snapshot.is_empty() {
            theme::empty_state(
                ui,
                p,
                Icon::Mods,
                "No mods yet",
                "Add a .zip, .7z or .rar file, or a folder. You can also drop one anywhere on this window.",
                |ui| self.add_mod_menu(ui, p, "Add your first mod", !game_running),
            );
            self.last_visible_mod_ids.clear();
            return;
        }

        let needle = self.search_query.trim().to_ascii_lowercase();
        let mut visible_mods: Vec<(usize, ModListEntry)> = mods_snapshot
            .iter()
            .enumerate()
            .filter(|(_, entry)| match self.mod_filter {
                ModListFilter::All => true,
                ModListFilter::Enabled => !entry.player_off,
                ModListFilter::Disabled => entry.player_off,
            })
            .filter(|(_, entry)| {
                !self.favorites_only || self.mod_layout.favorites.contains(&entry.mod_id)
            })
            .filter(|(_, entry)| {
                !self.conflicts_only
                    || self
                        .conflict_report
                        .per_mod
                        .get(&entry.mod_id)
                        .is_some_and(|s| !s.conflicts.is_empty())
            })
            .filter(|(_, entry)| {
                self.format_filter.is_none_or(|want| {
                    self.mod_formats
                        .get(&entry.mod_id)
                        .is_some_and(|tags| tags.contains(&want))
                })
            })
            .filter(|(_, entry)| {
                needle.is_empty()
                    || entry.name.to_ascii_lowercase().contains(&needle)
                    || entry.mod_id.to_ascii_lowercase().contains(&needle)
            })
            .map(|(idx, e)| (idx, e.clone()))
            .collect();

        match self.sort_mode {
            ModSortMode::LoadOrder => {}
            ModSortMode::NameAsc => {
                visible_mods.sort_by(|a, b| {
                    a.1.name
                        .to_ascii_lowercase()
                        .cmp(&b.1.name.to_ascii_lowercase())
                });
            }
            ModSortMode::ConflictsDesc => {
                visible_mods.sort_by(|a, b| {
                    let ca = self
                        .conflict_report
                        .per_mod
                        .get(&a.1.mod_id)
                        .map_or(0, |s| s.conflicts.len());
                    let cb = self
                        .conflict_report
                        .per_mod
                        .get(&b.1.mod_id)
                        .map_or(0, |s| s.conflicts.len());
                    cb.cmp(&ca).then_with(|| a.0.cmp(&b.0))
                });
            }
            ModSortMode::SizeDesc => {
                visible_mods.sort_by(|a, b| {
                    let sa = self
                        .storage_summary
                        .per_mod_bytes
                        .get(&a.1.mod_id)
                        .copied()
                        .unwrap_or(0);
                    let sb = self
                        .storage_summary
                        .per_mod_bytes
                        .get(&b.1.mod_id)
                        .copied()
                        .unwrap_or(0);
                    sb.cmp(&sa).then_with(|| a.0.cmp(&b.0))
                });
            }
            ModSortMode::RecentDesc => {
                visible_mods.sort_by(|a, b| {
                    let ta = a
                        .1
                        .install_marker
                        .as_ref()
                        .map_or(0, |m| m.installed_unix_secs);
                    let tb = b
                        .1
                        .install_marker
                        .as_ref()
                        .map_or(0, |m| m.installed_unix_secs);
                    tb.cmp(&ta).then_with(|| a.0.cmp(&b.0))
                });
            }
        }
        // The rows add themselves in the order in which they are drawn.
        let drawn = std::mem::take(&mut self.last_visible_mod_ids);
        let selected = self.selected_mod_id.clone();
        self.list_keys.stop = selected
            .filter(|id| drawn.is_empty() || drawn.contains(id))
            .or_else(|| drawn.into_iter().next());
        self.list_keys.has_focus = false;
        let by_load_order = total_count > 1 && self.sort_mode == ModSortMode::LoadOrder;

        let mut toggle_action: Option<(String, bool)> = None;
        let mut favorite_toggle: Option<String> = None;
        let mut remove_request: Option<(String, String)> = None;
        let mut select_request: Option<(String, Option<InspectorTab>)> = None;
        let mut move_request: Option<(String, isize)> = None;
        let mut move_edge_request: Option<(String, bool)> = None;
        let mut drag_drop_reorder: Option<(usize, usize)> = None;
        let mut toggle_separator_idx: Option<usize> = None;
        let mut cycle_separator_color_idx: Option<usize> = None;
        let mut category_batch_action: Option<(Vec<String>, bool, String)> = None;
        let mut enable_deps_mod: Option<String> = None;
        let mut open_mod_folder_path: Option<PathBuf> = None;
        let mut copy_mod_id_req: Option<String> = None;

        if visible_mods.is_empty() {
            theme::empty_state(
                ui,
                p,
                Icon::Search,
                "No mods match the current filter.",
                "Try another word, or show all mods.",
                |_| {},
            );
        } else {
            let separators = self.mod_layout.separators.clone();
            let has_categories = !separators.is_empty();
            let mut list = ScrollArea::vertical();
            if let Some(offset) = ui.data_mut(|d| d.remove_temp::<f32>(drag_scroll_id())) {
                list = list.vertical_scroll_offset(offset);
            }
            let list = list
                .id_salt("mod_list_scroll")
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if has_categories {
                        let mut rendered_ids = BTreeSet::new();
                        for (sep_idx, sep) in separators.iter().enumerate() {
                            let group: Vec<(usize, ModListEntry)> = visible_mods
                                .iter()
                                .filter(|(_, m)| {
                                    self.mod_layout
                                        .mod_categories
                                        .get(&m.mod_id)
                                        .is_some_and(|c| c == &sep.id)
                                })
                                .cloned()
                                .collect();
                            let (cat_fg, cat_bg) =
                                theme::category_colors(p, sep.color.as_deref());
                            let arrow = if sep.collapsed { "▶" } else { "▼" };
                            // Folds and unfolds wherever it is clicked, except on its buttons.
                            let header = egui::UiBuilder::new()
                                .id_salt(("category", &sep.id))
                                .sense(Sense::CLICK);
                            let header = ui.scope_builder(header, |ui| {
                            egui::Frame::new()
                                .fill(cat_bg)
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(format!(
                                                        "{arrow}  {} ({})",
                                                        sep.title,
                                                        group.len()
                                                    ))
                                                    .size(12.5)
                                                    .semibold()
                                                    .color(cat_fg),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::NONE),
                                            )
                                            .clicked()
                                        {
                                            toggle_separator_idx = Some(sep_idx);
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .button("●")
                                                    .on_hover_text("Cycle category color")
                                                    .clicked()
                                                {
                                                    cycle_separator_color_idx = Some(sep_idx);
                                                }
                                                if !group.is_empty() {
                                                    let cat_ids: Vec<String> = group
                                                        .iter()
                                                        .map(|(_, m)| m.mod_id.clone())
                                                        .collect();
                                                    if ui
                                                        .button("All off")
                                                        .on_hover_text(format!(
                                                            "Switch off all mods in {}",
                                                            sep.title
                                                        ))
                                                        .clicked()
                                                    {
                                                        category_batch_action = Some((
                                                            cat_ids.clone(),
                                                            false,
                                                            format!("disabling '{}'", sep.title),
                                                        ));
                                                    }
                                                    if ui
                                                        .button("All on")
                                                        .on_hover_text(format!(
                                                            "Switch on all mods in {}",
                                                            sep.title
                                                        ))
                                                        .clicked()
                                                    {
                                                        category_batch_action = Some((
                                                            cat_ids,
                                                            true,
                                                            format!("enabling '{}'", sep.title),
                                                        ));
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                            });
                            if header.response.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if header.response.clicked() {
                                toggle_separator_idx = Some(sep_idx);
                            }
                            ui.add_space(4.0);
                            for (_, m) in &group {
                                rendered_ids.insert(m.mod_id.clone());
                            }
                            if !sep.collapsed {
                                for (order_idx, entry) in &group {
                                    self.render_mod_row(
                                        ui,
                                        p,
                                        *order_idx,
                                        total_count,
                                        by_load_order,
                                        entry,
                                        game_running,
                                        &mut toggle_action,
                                        &mut favorite_toggle,
                                        &mut remove_request,
                                        &mut select_request,
                                        &mut move_request,
                                        &mut move_edge_request,
                                        &mut drag_drop_reorder,
                                        &mut enable_deps_mod,
                                        &mut open_mod_folder_path,
                                        &mut copy_mod_id_req,
                                    );
                                }
                            }
                        }

                        let uncategorized: Vec<(usize, ModListEntry)> = visible_mods
                            .iter()
                            .filter(|(_, m)| !rendered_ids.contains(&m.mod_id))
                            .cloned()
                            .collect();
                        if !uncategorized.is_empty() {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("Uncategorized ({})", uncategorized.len()))
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                            ui.add_space(3.0);
                            for (order_idx, entry) in &uncategorized {
                                self.render_mod_row(
                                    ui,
                                    p,
                                    *order_idx,
                                    total_count,
                                    by_load_order,
                                    entry,
                                    game_running,
                                    &mut toggle_action,
                                    &mut favorite_toggle,
                                    &mut remove_request,
                                    &mut select_request,
                                    &mut move_request,
                                    &mut move_edge_request,
                                    &mut drag_drop_reorder,
                                    &mut enable_deps_mod,
                                    &mut open_mod_folder_path,
                                    &mut copy_mod_id_req,
                                );
                            }
                        }
                    } else {
                        for (order_idx, entry) in &visible_mods {
                            self.render_mod_row(
                                ui,
                                p,
                                *order_idx,
                                total_count,
                                by_load_order,
                                entry,
                                game_running,
                                &mut toggle_action,
                                &mut favorite_toggle,
                                &mut remove_request,
                                &mut select_request,
                                &mut move_request,
                                &mut move_edge_request,
                                &mut drag_drop_reorder,
                                &mut enable_deps_mod,
                                &mut open_mod_folder_path,
                                &mut copy_mod_id_req,
                            );
                        }
                    }
                });
            scroll_while_dragging(ui, list);
        }

        if let Some(fav_id) = favorite_toggle {
            self.toggle_favorite(&fav_id);
        }
        if let Some(sep_idx) = toggle_separator_idx {
            if let Some(sep) = self.mod_layout.separators.get_mut(sep_idx) {
                sep.collapsed = !sep.collapsed;
                self.save_mod_layout();
            }
        }
        if let Some(sep_idx) = cycle_separator_color_idx {
            if let Some(sep) = self.mod_layout.separators.get_mut(sep_idx) {
                let cur = sep.color.as_deref().unwrap_or("emerald");
                let pos = theme::CATEGORY_COLOR_KEYS
                    .iter()
                    .position(|k| k.eq_ignore_ascii_case(cur))
                    .unwrap_or(0);
                let next = theme::CATEGORY_COLOR_KEYS[(pos + 1) % theme::CATEGORY_COLOR_KEYS.len()];
                sep.color = Some(next.to_owned());
                self.save_mod_layout();
            }
        }
        if let Some((ids, en, lbl)) = category_batch_action {
            self.apply_bulk_mod_switch(&ids, en, &lbl);
        }
        if let Some((from_idx, to_idx)) = drag_drop_reorder {
            if from_idx != to_idx {
                let mut order: Vec<String> =
                    mods_snapshot.into_iter().map(|m| m.mod_id).collect();
                if from_idx < order.len() && to_idx < order.len() {
                    let item = order.remove(from_idx);
                    order.insert(to_idx, item);
                    self.apply_new_mod_order(order, "reordering mods");
                }
            }
        }
        if let Some((mod_id, delta)) = move_request {
            self.move_mod_by(&mod_id, delta);
        }
        if let Some((mod_id, to_top)) = move_edge_request {
            self.move_mod_to_edge(&mod_id, to_top);
        }
        if let Some((mod_id, tab)) = select_request {
            self.select_mod(mod_id, tab);
            if !wide_layout {
                self.compact_inspector_open = true;
            }
        }
        if let Some(mod_id) = enable_deps_mod {
            if let Some(ref mods_dir) = self.mods_dir.clone() {
                match enable_with_dependencies(mods_dir, &mod_id) {
                    Ok(enabled) => {
                        self.push_toast(
                            false,
                            format!(
                                "Switched on: {}.",
                                wording::names(
                                    &enabled.iter().map(|id| self.mod_name(id)).collect::<Vec<_>>()
                                )
                            ),
                            None,
                        );
                        self.refresh_switches();
                    }
                    Err(err) => self.push_toast(true, err.to_string(), None),
                }
            }
        }
        if let Some((mod_id, new_enabled)) = toggle_action {
            self.request_mod_toggle(mod_id, new_enabled);
        }
        if let Some(path) = open_mod_folder_path {
            if let Err(err) = self.platform.open_local_path(&path) {
                self.push_toast(true, err, None);
            }
        }
        if let Some(id) = copy_mod_id_req {
            ui.ctx().copy_text(id.clone());
            self.push_toast(false, format!("Copied mod ID '{id}' to clipboard."), None);
        }
        if let Some(req) = remove_request {
            self.pending_remove = Some(req);
        }
    }

    /// Tells which mods have settings that were changed but not saved.
    fn render_unsaved_badge(
        &self,
        ui: &mut Ui,
        p: &Palette,
        entry: &ModListEntry,
        select_request: &mut Option<(String, Option<InspectorTab>)>,
    ) {
        if !self.has_unsaved_config(&entry.mod_id) {
            return;
        }
        let button = egui::Button::new(RichText::new("Unsaved settings").size(12.0).color(p.gold))
            .fill(p.gold_soft)
            .stroke(Stroke::NONE)
            .sense(theme::click_sense(ui));
        if ui
            .add(button)
            .on_hover_text("Open the settings to save or reset them")
            .clicked()
        {
            *select_request = Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
        }
    }

    /// Names the mods that this one needs and that are not installed. Returns whether there are any.
    fn render_missing_mods(
        &self,
        ui: &mut Ui,
        p: &Palette,
        entry: &ModListEntry,
        select_request: &mut Option<(String, Option<InspectorTab>)>,
    ) -> bool {
        let missing = self.dependency_graph.missing_for(&entry.mod_id);
        if entry.player_off || missing.is_empty() {
            return false;
        }
        let text = match missing.as_slice() {
            [only] if only.chars().count() <= 24 => format!("Needs {only}"),
            all => format!("Needs {}", count(all.len(), "missing mod", "missing mods")),
        };
        let button = egui::Button::new(RichText::new(text).size(12.0).color(p.coral))
            .fill(p.coral_soft)
            .stroke(Stroke::NONE)
            .sense(theme::click_sense(ui));
        if ui
            .add(button)
            .on_hover_text(format!("Not installed: {}", missing.join(", ")))
            .clicked()
        {
            *select_request = Some((entry.mod_id.clone(), Some(InspectorTab::Overview)));
        }
        true
    }

    /// The most important problem of a mod, as one button that leads to the fix.
    fn render_row_problem(
        &self,
        ui: &mut Ui,
        p: &Palette,
        entry: &ModListEntry,
        select_request: &mut Option<(String, Option<InspectorTab>)>,
        enable_deps_mod: &mut Option<String>,
    ) {
        let chip = |ui: &mut Ui, text: String, fg: Color32, bg: Color32| {
            ui.add(
                egui::Button::new(RichText::new(text).size(12.0).color(fg))
                    .fill(bg)
                    .stroke(Stroke::NONE)
                    .sense(theme::click_sense(ui)),
            )
            .clicked()
        };
        if self.render_missing_mods(ui, p, entry, select_request) {
            return;
        }
        let id = &entry.mod_id;
        let missing = self.mod_disabled_deps.get(id).map_or(0, Vec::len);
        let overridden = self
            .conflict_report
            .per_mod
            .get(id)
            .map_or(0, |c| c.overridden_by_mods.len());
        let overview = Some((id.clone(), Some(InspectorTab::Overview)));
        match entry.state {
            ModLoadState::NotLoaded { .. } => {
                if chip(ui, "Cannot load".to_owned(), p.coral, p.coral_soft) {
                    *select_request = overview;
                }
            }
            ModLoadState::OmittedFromLoadOrder => {
                if chip(ui, "Not in load order".to_owned(), p.gold, p.gold_soft) {
                    *select_request = overview;
                }
            }
            _ if entry.player_off => {}
            _ if missing > 0 => {
                if chip(ui, format!("Turn on {missing} needed"), p.gold, p.gold_soft) {
                    *enable_deps_mod = Some(id.clone());
                }
            }
            _ if self.out_of_order_mods.contains_key(id) => {
                if chip(ui, "Wrong order".to_owned(), p.gold, p.gold_soft) {
                    *select_request = overview;
                }
            }
            _ if self.was_kept_off(entry) => {
                if chip(ui, "Did not load last time".to_owned(), p.gold, p.gold_soft) {
                    *select_request = overview;
                }
            }
            _ => {
                if overridden > 0
                    && chip(ui, format!("Overridden by {overridden}"), p.text_secondary, p.hover)
                {
                    *select_request = Some((id.clone(), Some(InspectorTab::Conflicts)));
                }
            }
        }
    }

    /// What is listed, in which order and how: the choices most people rarely change.
    fn render_view_menu(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        mods: &[ModListEntry],
        fav_count: usize,
        toggle_density: &mut bool,
    ) {
        let heading = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).size(12.0).color(p.text_muted));
        };
        let mut format_counts: BTreeMap<ModFormatTag, usize> = BTreeMap::new();
        for tags in mods.iter().filter_map(|m| self.mod_formats.get(&m.mod_id)) {
            for &tag in tags {
                *format_counts.entry(tag).or_insert(0) += 1;
            }
        }
        heading(ui, "Show only");
        for (tag, count) in format_counts {
            let active = self.format_filter == Some(tag);
            if ui
                .selectable_label(active, format!("{} ({count})", tag.label()))
                .clicked()
            {
                self.format_filter = (!active).then_some(tag);
                ui.close();
            }
        }
        if ui
            .selectable_label(self.favorites_only, format!("Favorites ({fav_count})"))
            .clicked()
        {
            self.favorites_only = !self.favorites_only;
            ui.close();
        }
        if ui
            .selectable_label(self.conflicts_only, "With file conflicts")
            .clicked()
        {
            self.conflicts_only = !self.conflicts_only;
            ui.close();
        }
        ui.separator();
        heading(ui, "Sort by");
        for mode in [
            ModSortMode::LoadOrder,
            ModSortMode::NameAsc,
            ModSortMode::ConflictsDesc,
            ModSortMode::SizeDesc,
            ModSortMode::RecentDesc,
        ] {
            if ui
                .selectable_label(self.sort_mode == mode, mode.label())
                .clicked()
            {
                self.sort_mode = mode;
                ui.close();
            }
        }
        ui.separator();
        if ui
            .button(match self.view_density {
                ViewDensity::Comfortable => "Compact view",
                ViewDensity::Compact => "Comfortable view",
            })
            .clicked()
        {
            *toggle_density = true;
            ui.close();
        }
        if ui
            .selectable_label(self.categories_bar_open, "Edit categories")
            .clicked()
        {
            self.categories_bar_open = !self.categories_bar_open;
            ui.close();
        }
        if ui
            .selectable_label(self.bulk_select_mode, "Select several mods")
            .clicked()
        {
            self.bulk_select_mode = !self.bulk_select_mode;
            if !self.bulk_select_mode {
                self.bulk_selected.clear();
            }
            ui.close();
        }
    }

    /// What can be done with several chosen mods. Returns whether to switch them on or off.
    fn bulk_buttons(&mut self, ui: &mut Ui, mods: &[ModListEntry]) -> Option<bool> {
        let mut switch = None;
        if ui.button("Select all").clicked() {
            self.bulk_selected = mods.iter().map(|m| m.mod_id.clone()).collect();
        }
        if ui.button("Clear selection").clicked() {
            self.bulk_selected.clear();
        }
        let any = !self.bulk_selected.is_empty();
        for (label, on) in [("Switch on selected", true), ("Switch off selected", false)] {
            if ui.add_enabled(any, egui::Button::new(label)).clicked() {
                switch = Some(on);
                ui.close();
            }
        }
        if ui.button("Done").on_hover_text("Stop selecting several mods").clicked() {
            self.bulk_select_mode = false;
            self.bulk_selected.clear();
            ui.close();
        }
        switch
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_mod_row(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        order_idx: usize,
        total_count: usize,
        by_load_order: bool,
        entry: &ModListEntry,
        game_running: bool,
        toggle_action: &mut Option<(String, bool)>,
        favorite_toggle: &mut Option<String>,
        remove_request: &mut Option<(String, String)>,
        select_request: &mut Option<(String, Option<InspectorTab>)>,
        move_request: &mut Option<(String, isize)>,
        move_edge_request: &mut Option<(String, bool)>,
        drag_drop_reorder: &mut Option<(usize, usize)>,
        enable_deps_mod: &mut Option<String>,
        open_mod_folder_path: &mut Option<PathBuf>,
        copy_mod_id_req: &mut Option<String>,
    ) {
        let is_selected = self.selected_mod_id.as_deref() == Some(entry.mod_id.as_str());
        self.last_visible_mod_ids.push(entry.mod_id.clone());
        let tab_stop = self.list_keys.stop.as_deref() == Some(entry.mod_id.as_str());
        // While several mods are being chosen, a row has one stop, and Space ticks it.
        theme::set_tab_stops(ui, tab_stop && !self.bulk_select_mode);
        let is_fav = self.mod_layout.favorites.contains(&entry.mod_id);
        // The large rows need more room than a small window with large text has.
        let compact = self.view_density == ViewDensity::Compact || ui.available_width() < 400.0;
        let tags_owned = self
            .mod_formats
            .get(&entry.mod_id)
            .cloned()
            .unwrap_or_default();
        let primary_tag = primary_format_tag(&tags_owned);
        let is_configurable = tags_owned.contains(&ModFormatTag::Configurable);
        let has_ooo = self.out_of_order_mods.contains_key(&entry.mod_id);
        let disk_bytes = self
            .storage_summary
            .per_mod_bytes
            .get(&entry.mod_id)
            .copied();

        let hover_id = ui.scope_id().with(("card_hover", &entry.mod_id));
        let was_hovered = ui.data(|d| d.get_temp::<bool>(hover_id).unwrap_or(false));
        let emphasize_actions = is_selected || was_hovered;

        // Rows lie flat on the page. Only the chosen one and the one below the pointer have a fill.
        let fill = if is_selected {
            p.bg_card_selected
        } else if was_hovered {
            p.hover
        } else {
            Color32::TRANSPARENT
        };
        let frame = egui::Frame::new()
            .fill(fill)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(if compact {
                Margin { left: 10, right: 6, top: 4, bottom: 4 }
            } else {
                Margin { left: 10, right: 8, top: 10, bottom: 10 }
            });

        let row_facts = RowFacts {
            by_load_order,
            is_first: order_idx == 0,
            is_last: order_idx + 1 >= total_count,
            is_fav,
            is_configurable,
            game_running,
        };
        let mut menu_action: Option<RowAction> = None;
        let mut title_response: Option<egui::Response> = None;
        let mut number_clicked = false;

        // The whole card takes clicks, underneath its switch and buttons. The name is what the
        // keyboard and screen readers use, so the card is not one more stop for the Tab key.
        let whole_row = egui::UiBuilder::new()
            .id_salt(("mod_row", &entry.mod_id))
            .sense(Sense::CLICK);
        let row = ui.scope_builder(whole_row, |ui| frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Text that can be marked would keep clicks from reaching the card.
            ui.style_mut().interaction.selectable_labels = false;

            // Row 1: Priority + Mod Emblem Avatar + Pill Toggle + Title + Quiet Version | Whisper-Quiet Actions
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                let number = order_handle(ui, p, entry, order_idx, total_count, by_load_order && !game_running);
                number_clicked = number.clicked();

                if self.bulk_select_mode {
                    let mut checked = self.bulk_selected.contains(&entry.mod_id);
                    if theme::tick_box(ui, p, &mut checked, &format!("Select {}", entry.mod_id)).changed() {
                        if checked {
                            self.bulk_selected.insert(entry.mod_id.clone());
                        } else {
                            self.bulk_selected.remove(&entry.mod_id);
                        }
                    }
                }

                if !compact {
                    let (emblem_rect, _) =
                        ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                    theme::draw_mod_emblem(
                        ui.painter(),
                        emblem_rect,
                        p,
                        primary_tag,
                        !entry.player_off,
                    );
                }

                let mut enabled = !entry.player_off;
                let switch_label = format!("{} ({})", entry.name, entry.mod_id);
                if theme::pill_toggle(ui, p, &mut enabled, &switch_label).changed() {
                    *toggle_action = Some((entry.mod_id.clone(), enabled));
                }

                let title_col = if entry.player_off {
                    p.text_secondary
                } else {
                    p.text_primary
                };
                let title = egui::Label::new(
                    RichText::new(&entry.name)
                        .size(13.5)
                        .semibold()
                        .color(title_col),
                )
                .truncate()
                .sense(if tab_stop { Sense::click() } else { Sense::CLICK });
                if compact && ui.available_width() >= 300.0 {
                    let (emblem, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                    theme::draw_mod_emblem(ui.painter(), emblem, p, primary_tag, !entry.player_off);
                }
                if compact {
                    // The right side is placed first, so a long name is shortened instead of
                    // pushing the buttons out of view.
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        menu(ui, "…", &format!("More for {}", entry.mod_id), false, p, |ui| {
                            menu_action = row_menu(ui, p, entry, &row_facts).or(menu_action);
                        });
                        if !entry.version.is_empty() && ui.available_width() >= 260.0 {
                            let version = RichText::new(format!("v{}", entry.version));
                            ui.label(version.size(12.0).color(p.text_muted));
                        }
                        self.render_row_problem(ui, p, entry, select_request, enable_deps_mod);
                        self.render_unsaved_badge(ui, p, entry, select_request);
                        if is_fav {
                            let (star, response) =
                                ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            theme::draw_icon(ui.painter(), star, Icon::StarFilled, p.gold);
                            response.on_hover_text("Favorite");
                        }
                        if entry.trust_level != ModTrustLevel::Sandboxed {
                            render_trust_badge(ui, p, entry.trust_level);
                        }
                        ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                            title_response = Some(ui.add(title));
                        });
                    });
                    return;
                }
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() - 210.0).max(80.0));
                    title_response = Some(ui.add(title));
                });

                if !entry.version.is_empty() {
                    ui.label(
                        RichText::new(format!("v{}", entry.version))
                            .size(12.0)
                            .color(p.text_muted),
                    );
                }

                // Every mod shows its access level in the details. Rows only flag the elevated ones.
                if entry.trust_level != ModTrustLevel::Sandboxed {
                    render_trust_badge(ui, p, entry.trust_level);
                }

                // Whisper-quiet right-aligned icon cluster (fades in smoothly on hover or selection)
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let can_remove = !game_running && entry.managed_by_installer;
                    let remove_label = format!("Remove {}", entry.mod_id);
                    let remove_tip = if game_running {
                        "Close the game before removing mods."
                    } else if !entry.managed_by_installer {
                        "External / manual install (no .fablex-install.json). Switch it on/off here, or remove it where you installed it."
                    } else {
                        "Move this mod folder to the Recycle Bin (keeps settings)."
                    };
                    if theme::quiet_icon_button(
                        ui,
                        p,
                        Icon::Trash,
                        28.0,
                        &remove_label,
                        remove_tip,
                        false,
                        true,
                        can_remove,
                        emphasize_actions,
                    )
                    .clicked()
                    {
                        *remove_request = Some((entry.mod_id.clone(), entry.name.clone()));
                    }

                    if theme::quiet_icon_button(
                        ui,
                        p,
                        Icon::ChevronRight,
                        28.0,
                        &format!("Inspect {}", entry.mod_id),
                        "Inspect mod details, settings, conflicts, and logs",
                        is_selected,
                        false,
                        true,
                        emphasize_actions,
                    )
                    .clicked()
                    {
                        *select_request = Some((entry.mod_id.clone(), None));
                    }

                    if by_load_order {
                        if theme::quiet_icon_button(
                            ui,
                            p,
                            Icon::ArrowDown,
                            28.0,
                            &format!("Move down {}", entry.mod_id),
                            "Move down in load order (higher priority, wins overrides)",
                            false,
                            false,
                            !game_running && order_idx + 1 < total_count,
                            emphasize_actions,
                        )
                        .clicked()
                        {
                            *move_request = Some((entry.mod_id.clone(), 1));
                        }
                        if theme::quiet_icon_button(
                            ui,
                            p,
                            Icon::ArrowUp,
                            28.0,
                            &format!("Move up {}", entry.mod_id),
                            "Move up in load order (earlier priority)",
                            false,
                            false,
                            !game_running && order_idx > 0,
                            emphasize_actions,
                        )
                        .clicked()
                        {
                            *move_request = Some((entry.mod_id.clone(), -1));
                        }
                    }

                    if theme::quiet_icon_button(
                        ui,
                        p,
                        if is_fav { Icon::StarFilled } else { Icon::Star },
                        28.0,
                        &format!("Favorite {}", entry.mod_id),
                        if is_fav {
                            "Remove from favorites"
                        } else {
                            "Add to favorites"
                        },
                        is_fav,
                        false,
                        true,
                        is_fav || emphasize_actions,
                    )
                    .clicked()
                    {
                        *favorite_toggle = Some(entry.mod_id.clone());
                    }
                });
            });

            // Row 2 (Comfortable density): editorial 1-line description + borderless tonal chips
            if !compact {
                if let Some(ref desc) = entry.description {
                    if !desc.trim().is_empty() {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.add_space(36.0);
                            ui.label(
                                RichText::new(crate::home_dashboard::truncate_one_line(desc, 72))
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        });
                    }
                }

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(36.0);
                    ui.spacing_mut().item_spacing.x = 5.0;

                    if entry.state != ModLoadState::On {
                        render_state_line(ui, p, entry);
                    } else if let Some(ref author) = entry.author {
                        if !author.trim().is_empty() {
                            ui.label(
                                RichText::new(format!("by {author}"))
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        }
                    }

                    for &tag in &tags_owned {
                        let (fg, bg) = format_tag_colors(p, tag);
                        if tag == ModFormatTag::Configurable {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(tag.label()).size(12.0).semibold().color(fg),
                                    )
                                    .fill(bg)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
.sense(theme::click_sense(ui)),
                                )
                                .on_hover_text("Change this mod's settings")
                                .clicked()
                            {
                                *select_request =
                                    Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                            }
                        } else {
                            theme::badge_pill(ui, tag.label(), fg, bg);
                        }
                    }

                    self.render_unsaved_badge(ui, p, entry, select_request);
                    if has_ooo {
                        theme::badge_pill(ui, "Order warning", p.gold, p.gold_soft);
                    }
                    if let Some(pin) = self.mod_layout.pinned_positions.get(&entry.mod_id) {
                        let pin_lbl = match pin {
                            LoadOrderPin::Top => "Pinned Top",
                            LoadOrderPin::Bottom => "Pinned Bottom",
                        };
                        theme::badge_pill(ui, pin_lbl, p.purple, p.purple_soft);
                    }

                    if let Some(note) = self.mod_layout.notes.get(&entry.mod_id) {
                        let badge = ui.add(
                            egui::Button::new(
                                RichText::new("Note").size(12.0).color(p.text_secondary),
                            )
                            .fill(p.bg_input)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6))
.sense(theme::click_sense(ui)),
                        );
                        if badge.on_hover_text(note).clicked() {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Overview)));
                        }
                    }

                    if let Some(conf) = self.conflict_report.per_mod.get(&entry.mod_id) {
                        if !conf.overrides_mods.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Overrides {}",
                                            conf.overrides_mods.len()
                                        ))
                                        .size(12.0)
                                        .semibold()
                                        .color(p.accent_highlight),
                                    )
                                    .fill(p.accent_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
.sense(theme::click_sense(ui)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                        if !conf.overridden_by_mods.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Overridden by {}",
                                            conf.overridden_by_mods.len()
                                        ))
                                        .size(12.0)
                                        .semibold()
                                        .color(p.text_secondary),
                                    )
                                    .fill(p.hover)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
.sense(theme::click_sense(ui)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                    }

                    self.render_missing_mods(ui, p, entry, select_request);
                    if !entry.player_off {
                        if let Some(disabled_deps) = self.mod_disabled_deps.get(&entry.mod_id) {
                            if !disabled_deps.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!(
                                                "Switch on mods that {} needs ({})",
                                                entry.mod_id,
                                                disabled_deps.len()
                                            ))
                                            .size(12.0)
                                            .semibold()
                                            .color(p.on_accent),
                                        )
                                        .fill(p.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(6))
.sense(theme::click_sense(ui)),
                                    )
                                    .clicked()
                            {
                                *enable_deps_mod = Some(entry.mod_id.clone());
                            }
                        }
                    }

                    if self.was_kept_off(entry) {
                        let chip = egui::Button::new(
                            RichText::new("Did not load last time").size(12.0).semibold().color(p.gold),
                        )
                        .fill(p.gold_soft)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(6))
                        .sense(theme::click_sense(ui));
                        if ui.add(chip).on_hover_text("See why").clicked() {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Overview)));
                        }
                    }

                    if !entry.managed_by_installer {
                        theme::badge_pill(ui, "External", p.gold, p.gold_soft);
                    }

                    if let Some(bytes) = disk_bytes {
                        if bytes > 0 {
                            ui.label(
                                RichText::new(format_bytes(bytes))
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        }
                    }
                });
            }
        }))
        .response;

        theme::set_tab_stops(ui, true);
        let card_rect = row.rect;
        if let Some(title) = title_response.as_ref().filter(|_| tab_stop) {
            // Something new above the list gives the row another ID.
            let renamed = self.list_keys.on_title && self.list_keys.title != Some(title.id);
            if std::mem::take(&mut self.list_keys.focus_pending) || renamed {
                title.request_focus();
            }
            // A message below the list makes it lower, which could hide the row.
            let view = ui.clip_rect();
            if title.has_focus() && view.height() < self.list_keys.view_height - 0.5 {
                self.list_keys.reveal = 3;
            }
            self.list_keys.view_height = view.height();
            if title.gained_focus() {
                ui.scroll_to_rect(card_rect, None);
            } else if self.list_keys.reveal > 0 {
                self.list_keys.reveal -= 1;
                if self.list_keys.reveal == 0 && !view.y_range().contains(card_rect.bottom()) {
                    let still = egui::style::ScrollAnimation::none();
                    ui.scroll_to_rect_animation(card_rect, None, still);
                }
                ui.ctx().request_repaint();
            }
            self.list_keys.title = Some(title.id);
            self.list_keys.on_title = title.has_focus();
            let focused = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id));
            self.list_keys.has_focus = title.has_focus()
                || focused.is_some_and(|r| r.layer_id == ui.layer_id() && card_rect.contains(r.rect.center()));
        }
        if self.scroll_to_mod.as_ref() == Some(&entry.mod_id) {
            self.scroll_to_mod = None;
            ui.scroll_to_rect(card_rect, Some(Align::Center));
        }
        let over_name = title_response.as_ref().is_some_and(|r| r.hovered());
        if row.hovered() || over_name {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // A button that was pressed in the same moment has already said which tab to open.
        if select_request.is_none()
            && (row.clicked() || number_clicked || title_response.is_some_and(|r| r.clicked()))
        {
            *select_request = Some((entry.mod_id.clone(), None));
        }
        // The same actions sit behind the row's "…" button and a right-click anywhere on it.
        row.container_context_menu(|ui| {
            let room = ui.ctx().content_rect().height() - 30.0;
            menu_items(ui, room, |ui| {
                menu_action = row_menu(ui, p, entry, &row_facts).or(menu_action);
            });
        });
        let id = || entry.mod_id.clone();
        match menu_action {
            Some(RowAction::Inspect(tab)) => *select_request = Some((id(), tab)),
            Some(RowAction::Toggle) => *toggle_action = Some((id(), entry.player_off)),
            Some(RowAction::Move(delta)) => *move_request = Some((id(), delta)),
            Some(RowAction::MoveToEdge(top)) => *move_edge_request = Some((id(), top)),
            Some(RowAction::Favorite) => *favorite_toggle = Some(id()),
            Some(RowAction::OpenFolder) => *open_mod_folder_path = Some(entry.path.clone()),
            Some(RowAction::CopyId) => *copy_mod_id_req = Some(id()),
            Some(RowAction::Remove) => *remove_request = Some((id(), entry.name.clone())),
            None => {}
        }

        let dragging = egui::DragAndDrop::payload::<usize>(ui.ctx());
        let hovered = dragging.is_none() && ui.rect_contains_pointer(card_rect);
        if hovered != was_hovered {
            ui.data_mut(|d| d.insert_temp(hover_id, hovered));
            ui.ctx().request_repaint();
        }
        // The switch already says on or off. Only a mod that should load and does not gets a mark.
        let trouble = match &entry.state {
            ModLoadState::NotLoaded { .. } => Some(p.coral),
            ModLoadState::OmittedFromLoadOrder => Some(p.gold),
            _ => None,
        };
        if let Some(color) = trouble {
            let mark = Rect::from_min_max(
                pos2(card_rect.left() + 1.0, card_rect.top() + 9.0),
                pos2(card_rect.left() + 4.0, card_rect.bottom() - 9.0),
            );
            ui.painter().rect_filled(mark, CornerRadius::same(2), color);
        }
        if !compact {
            let across = (card_rect.left() + 10.0)..=(card_rect.right() - 10.0);
            let line = Stroke::new(1.0, p.border_subtle);
            ui.painter().hline(across, card_rect.bottom() + 1.0, line);
        }

        let gap = if compact { 1.0 } else { 2.0 };
        if let Some(from) = dragging {
            // Half of the space between two rows belongs to each of them.
            let reach = card_rect.expand2(vec2(0.0, (gap + ui.spacing().item_spacing.y) / 2.0));
            let pointer = ui.input(|i| i.pointer.interact_pos());
            if let Some(pointer) = pointer.filter(|_| ui.rect_contains_pointer(reach)) {
                let below = pointer.y > card_rect.center().y;
                if let Some(to) = drop_position(*from, order_idx, below) {
                    theme::paint_drop_insertion_line(ui.painter(), card_rect, below, p);
                    if ui.input(|i| i.pointer.any_released()) {
                        *drag_drop_reorder = Some((*from, to));
                    }
                }
            }
        }

        ui.add_space(gap);
    }
}

/// The number in front of a mod, which is also what the player drags to change the load order.
fn order_handle(
    ui: &mut Ui,
    p: &Palette,
    entry: &ModListEntry,
    order_idx: usize,
    total_count: usize,
    can_reorder: bool,
) -> egui::Response {
    let font = egui::FontId::proportional(12.0);
    let digits = total_count.to_string().len();
    let widest = ui.painter().layout_no_wrap(
        format!("#{}", "0".repeat(digits)),
        font.clone(),
        p.text_muted,
    );
    // Every number takes the same width, so all switches and names line up.
    let size = vec2(widest.size().x.max(24.0), 28.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let text = format!("#{}", order_idx + 1);
    let mut color = p.text_muted;
    let id = egui::Id::unique(("drag_mod", &entry.mod_id));
    // Without a drag, a press here is a click on the row like any other.
    let sense = if can_reorder { Sense::CLICK | Sense::DRAG } else { Sense::hover() };
    let handle = ui.interact(rect, id, sense);
    handle.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    if handle.dragged() {
        handle.dnd_set_drag_payload(order_idx);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
            let layer = egui::LayerId::new(egui::Order::Tooltip, id);
            let painter = ui.ctx().layer_painter(layer);
            let name = painter.layout_no_wrap(
                format!("{text}  {}", entry.name),
                egui::FontId::proportional(14.0),
                p.text_primary,
            );
            let at = pointer + vec2(16.0, -name.size().y / 2.0);
            let around = Rect::from_min_size(at, name.size()).expand2(vec2(10.0, 6.0));
            painter.rect(
                around,
                CornerRadius::same(8),
                p.bg_card_hover,
                Stroke::new(1.0, p.accent),
                egui::StrokeKind::Inside,
            );
            painter.galley(at, name, p.text_primary);
        }
    } else if handle.hovered() {
        color = p.text_primary;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    ui.painter()
        .text(rect.center(), egui::Align2::CENTER_CENTER, order_idx + 1, font, color);
    if can_reorder {
        handle.on_hover_text("Drag to change the load order")
    } else {
        handle
    }
}

/// Where the list scrolls to in the next frame because of a drag.
fn drag_scroll_id() -> egui::Id {
    egui::Id::unique("mod_list_drag_scroll")
}

/// Scrolls the list while a dragged mod is held near its top or bottom edge, faster further out.
fn scroll_while_dragging(ui: &Ui, list: egui::scroll_area::ScrollAreaOutput<()>) {
    const EDGE: f32 = 40.0;
    const FASTEST: f32 = 900.0;
    if !egui::DragAndDrop::has_payload_of_type::<usize>(ui.ctx()) {
        return;
    }
    let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let view = list.inner_rect;
    let above = (view.top() + EDGE - pointer.y).max(0.0);
    let below = (pointer.y - (view.bottom() - EDGE)).max(0.0);
    let speed = ((below - above) / EDGE).clamp(-1.0, 1.0) * FASTEST;
    let furthest = (list.content_size.y - view.height()).max(0.0);
    let before = list.state.clamped_offset().y;
    let after = (before + speed * ui.input(|i| i.stable_dt).min(0.05)).clamp(0.0, furthest);
    if (after - before).abs() > 0.01 {
        ui.data_mut(|d| d.insert_temp(drag_scroll_id(), after));
        ui.ctx().request_repaint();
    }
}

/// Where a mod ends up when it is dropped above or below another. `None` where it already is.
fn drop_position(from: usize, target: usize, below: bool) -> Option<usize> {
    let before = target + usize::from(below);
    let to = if from < before { before - 1 } else { before };
    (to != from).then_some(to)
}

/// An action from a row's menu.
#[derive(Clone, Copy)]
enum RowAction {
    Inspect(Option<InspectorTab>),
    Toggle,
    Move(isize),
    MoveToEdge(bool),
    Favorite,
    OpenFolder,
    CopyId,
    Remove,
}

/// What a row's menu needs to know to enable its entries.
struct RowFacts {
    /// The list shows the load order, so mods can move in it while the game is closed.
    by_load_order: bool,
    is_first: bool,
    is_last: bool,
    is_fav: bool,
    is_configurable: bool,
    game_running: bool,
}

/// Contents of the "…" button and the right-click menu of a mod.
fn row_menu(ui: &mut Ui, p: &Palette, entry: &ModListEntry, row: &RowFacts) -> Option<RowAction> {
    let mut picked = None;
    let mut item = |ui: &mut Ui, enabled: bool, text: &str, action: RowAction| {
        if ui.add_enabled(enabled, egui::Button::new(text)).clicked() {
            picked = Some(action);
            ui.close();
        }
    };
    item(ui, true, "Show details", RowAction::Inspect(None));
    if row.is_configurable {
        let settings = RowAction::Inspect(Some(InspectorTab::Settings));
        item(ui, true, "Open mod settings", settings);
    }
    let conflicts = RowAction::Inspect(Some(InspectorTab::Conflicts));
    item(ui, true, "Show file conflicts", conflicts);
    let switch = if entry.player_off {
        "Switch on"
    } else {
        "Switch off"
    };
    item(ui, true, switch, RowAction::Toggle);
    let favorite = if row.is_fav {
        "Remove from favorites"
    } else {
        "Add to favorites"
    };
    item(ui, true, favorite, RowAction::Favorite);
    if row.by_load_order {
        let still = !row.game_running;
        ui.separator();
        item(ui, still && !row.is_first, "Move up", RowAction::Move(-1));
        item(ui, still && !row.is_last, "Move down", RowAction::Move(1));
        item(ui, still && !row.is_first, "Move to top", RowAction::MoveToEdge(true));
        item(ui, still && !row.is_last, "Move to bottom", RowAction::MoveToEdge(false));
    }
    ui.separator();
    item(ui, true, "Open mod folder", RowAction::OpenFolder);
    item(ui, true, "Copy mod ID", RowAction::CopyId);
    let removable = !row.game_running && entry.managed_by_installer;
    let remove = ui
        .add_enabled(
            removable,
            egui::Button::new(RichText::new("Move to Recycle Bin").color(p.coral)),
        )
        .on_disabled_hover_text(if row.game_running {
            "Close the game before removing mods."
        } else {
            "This mod was not installed here. Remove it where you installed it."
        });
    if remove.clicked() {
        picked = Some(RowAction::Remove);
        ui.close();
    }
    picked
}

pub(super) fn format_tag_colors(p: &Palette, tag: ModFormatTag) -> (Color32, Color32) {
    match tag {
        ModFormatTag::Lua => (p.blue, p.blue_soft),
        ModFormatTag::Patch => (p.purple, p.purple_soft),
        ModFormatTag::Assets => (p.gold, p.gold_soft),
        ModFormatTag::NativeDll => (p.coral, p.coral_soft),
        ModFormatTag::Configurable => (p.accent_highlight, p.accent_soft),
    }
}
