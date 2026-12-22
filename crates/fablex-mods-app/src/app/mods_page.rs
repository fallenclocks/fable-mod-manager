//! The Mods page: health strip, filters and the mod list.

use super::*;

impl ModsApp {
    pub(super) fn render_health_strip(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        enabled_count: usize,
        total_count: usize,
    ) -> bool {
        let conflict_count = self.conflict_report.all_conflicts.len();
        let dep_issue_mods = self.mod_disabled_deps.len();
        let (mount_text, mount_col) = if self.vanilla_unmounted {
            ("Unmounted", p.gold)
        } else if self
            .game_dir
            .as_deref()
            .is_some_and(launcher::is_vanilla_bypassed)
        {
            ("Vanilla bypass", p.gold)
        } else if matches!(self.game_update_status, GameUpdateStatus::GameUpdated { .. }) {
            ("Game updated", p.gold)
        } else if self.in_sample_mode {
            ("Sample mode", p.gold)
        } else {
            ("Modded ready", p.accent_highlight)
        };

        let mut fix_all_deps = false;
        let bar_resp = theme::card_frame(p, false, 12)
            .inner_margin(Margin::symmetric(14, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.columns(4, |cols| {
                    render_metric_cell(
                        &mut cols[0],
                        p,
                        "Active mods",
                        &format!("{enabled_count} / {total_count}"),
                        p.accent_highlight,
                        false,
                        false,
                    );

                    let conf_val = if conflict_count == 0 {
                        "None".to_owned()
                    } else {
                        format!("{conflict_count} active")
                    };
                    let conf_col = if conflict_count == 0 {
                        p.accent_highlight
                    } else {
                        p.gold
                    };
                    let conf_resp = render_metric_cell(
                        &mut cols[1],
                        p,
                        "File conflicts",
                        &conf_val,
                        conf_col,
                        self.conflicts_only,
                        conflict_count > 0,
                    );
                    if conflict_count > 0
                        && conf_resp
                            .on_hover_text("Click to filter only conflicting mods")
                            .clicked()
                    {
                        self.conflicts_only = !self.conflicts_only;
                    }

                    let dep_val = if dep_issue_mods == 0 {
                        "All satisfied".to_owned()
                    } else {
                        format!("{dep_issue_mods} need deps")
                    };
                    let dep_col = if dep_issue_mods == 0 {
                        p.accent_highlight
                    } else {
                        p.gold
                    };
                    let dep_resp = render_metric_cell(
                        &mut cols[2],
                        p,
                        "Dependencies",
                        &dep_val,
                        dep_col,
                        false,
                        dep_issue_mods > 0,
                    );
                    if dep_issue_mods > 0
                        && dep_resp
                            .on_hover_text("Click to enable all disabled required dependencies")
                            .clicked()
                    {
                        fix_all_deps = true;
                    }

                    render_metric_cell(
                        &mut cols[3],
                        p,
                        "Mount state",
                        mount_text,
                        mount_col,
                        false,
                        false,
                    );
                });
            })
            .response;

        // Subtle vertical hairlines separating the 4 metrics inside the unified bar
        let r = bar_resp.rect;
        let col_w = r.width() * 0.25;
        for i in 1..4 {
            let x = r.left() + col_w * (i as f32);
            ui.painter().line_segment(
                [pos2(x, r.top() + 10.0), pos2(x, r.bottom() - 10.0)],
                Stroke::new(1.0, p.border_subtle),
            );
        }

        ui.add_space(9.0);
        fix_all_deps
    }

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
        let mut fix_all_deps = false;
        let mut toggle_density_clicked = false;

        if total_count > 0 {
            if ui.available_width() >= 420.0 {
                fix_all_deps = self.render_health_strip(ui, p, enabled_count, total_count);
            }

            // Row 1: macOS Segmented Filter + Pill Search Bar + Clean Utility Controls
            ui.horizontal_wrapped(|ui| {
                egui::Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::same(3))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.spacing_mut().button_padding = vec2(7.0, 3.5);
                        ui.horizontal(|ui| {
                            for (filter, label) in [
                                (ModListFilter::All, format!("All ({total_count})")),
                                (ModListFilter::Enabled, format!("Enabled ({enabled_count})")),
                                (
                                    ModListFilter::Disabled,
                                    format!("Disabled ({disabled_count})"),
                                ),
                            ] {
                                let active = self.mod_filter == filter;
                                let btn = egui::Button::new(
                                    RichText::new(label).size(12.0).strong().color(if active {
                                        p.text_primary
                                    } else {
                                        p.text_secondary
                                    }),
                                )
                                .fill(if active {
                                    if p.is_dark {
                                        p.bg_card_hover
                                    } else {
                                        p.bg_card
                                    }
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .stroke(if active {
                                    Stroke::new(1.0, p.border_subtle)
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(CornerRadius::same(7));
                                if ui.add(btn).clicked() {
                                    self.mod_filter = filter;
                                }
                            }
                        });
                    });

                // Sleek Pill Search Box
                let search_w = if ui.available_width() < 260.0 {
                    68.0
                } else {
                    92.0
                };
                egui::Frame::new()
                    .fill(p.bg_input)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(9, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (ic_r, _) =
                                ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            theme::draw_icon(ui.painter(), ic_r, Icon::Search, p.text_muted);
                            let search_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.search_query)
                                    .frame(egui::Frame::NONE)
                                    .desired_width(search_w)
                                    .hint_text("Search…"),
                            );
                            if self.search_focus_pending {
                                search_resp.request_focus();
                                self.search_focus_pending = false;
                            }
                        });
                    });
                if !self.search_query.is_empty() && ui.small_button("Clear").clicked() {
                    self.search_query.clear();
                }

                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Categories")
                                .size(12.0)
                                .strong()
                                .color(if self.categories_bar_open {
                                    p.accent_highlight
                                } else {
                                    p.text_secondary
                                }),
                        )
                        .fill(if self.categories_bar_open {
                            p.accent_soft
                        } else {
                            p.bg_input
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    self.categories_bar_open = !self.categories_bar_open;
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Bulk")
                                .size(12.0)
                                .strong()
                                .color(if self.bulk_select_mode {
                                    p.accent_highlight
                                } else {
                                    p.text_secondary
                                }),
                        )
                        .fill(if self.bulk_select_mode {
                            p.accent_soft
                        } else {
                            p.bg_input
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .on_hover_text("Toggle bulk multi-select checkboxes")
                    .clicked()
                {
                    self.bulk_select_mode = !self.bulk_select_mode;
                    if !self.bulk_select_mode {
                        self.bulk_selected.clear();
                    }
                }

                let (dens_icon, dens_label, dens_tip) = match self.view_density {
                    ViewDensity::Comfortable => (
                        Icon::CompactView,
                        "Compact view",
                        "Switch to dense single-line MO2/Gale rows",
                    ),
                    ViewDensity::Compact => (
                        Icon::CardView,
                        "Comfortable view",
                        "Switch back to rich 2-row cards",
                    ),
                };
                if theme::icon_button(ui, p, dens_icon, 24.0, dens_label, dens_tip, false, false, true)
                    .clicked()
                {
                    toggle_density_clicked = true;
                }

                if !wide_layout
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Inspector")
                                    .size(12.0)
                                    .strong()
                                    .color(if self.compact_inspector_open {
                                        p.accent_highlight
                                    } else {
                                        p.text_secondary
                                    }),
                            )
                            .fill(if self.compact_inspector_open {
                                p.accent_soft
                            } else {
                                p.bg_input
                            })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8)),
                        )
                        .clicked()
                {
                    self.compact_inspector_open = !self.compact_inspector_open;
                }
            });

            // Row 2: Format chips, Favorites chip, Sort menu, Auto-sort & Reset order
            let mut format_counts: BTreeMap<ModFormatTag, usize> = BTreeMap::new();
            for m in &mods_snapshot {
                if let Some(tags) = self.mod_formats.get(&m.mod_id) {
                    for &t in tags {
                        *format_counts.entry(t).or_insert(0) += 1;
                    }
                }
            }
            let show_format_chips = format_counts.len() >= 2 || self.format_filter.is_some();
            let has_ooo = !self.out_of_order_mods.is_empty();
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if show_format_chips {
                    let all_active = self.format_filter.is_none();
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("All types")
                                    .size(11.5)
                                    .strong()
                                    .color(if all_active {
                                        p.accent_highlight
                                    } else {
                                        p.text_secondary
                                    }),
                            )
                            .fill(if all_active {
                                p.accent_soft
                            } else {
                                p.bg_input
                            })
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(12)),
                        )
                        .clicked()
                    {
                        self.format_filter = None;
                    }
                    for (tag, count) in format_counts {
                        let active = self.format_filter == Some(tag);
                        let (fg, bg) = format_tag_colors(p, tag);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("{} ({count})", tag.label()))
                                        .size(11.5)
                                        .strong()
                                        .color(if active { fg } else { p.text_secondary }),
                                )
                                .fill(if active { bg } else { p.bg_input })
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(12)),
                            )
                            .clicked()
                        {
                            self.format_filter = if active { None } else { Some(tag) };
                        }
                    }
                }

                if fav_count > 0 || self.favorites_only {
                    let fav_btn = egui::Button::new(
                        RichText::new(format!("Favorites ({fav_count})"))
                            .size(11.5)
                            .strong()
                            .color(if self.favorites_only {
                                p.gold
                            } else {
                                p.text_secondary
                            }),
                    )
                    .fill(if self.favorites_only {
                        p.gold_soft
                    } else {
                        p.bg_input
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(12));
                    if ui.add(fav_btn).clicked() {
                        self.favorites_only = !self.favorites_only;
                    }
                }

                if self.conflicts_only && ui.small_button("Clear conflicts filter").clicked() {
                    self.conflicts_only = false;
                }

                // Compact Sort menu (never takes extra label space)
                ui.menu_button(
                    RichText::new(format!("Sort: {} ▾", self.sort_mode.label()))
                        .size(11.5)
                        .color(p.text_secondary),
                    |ui| {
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
                    },
                );

                if !game_running && total_count > 1 && (has_ooo || self.explicit_load_order.is_some())
                {
                    let sort_btn = egui::Button::new(
                        RichText::new("Auto-sort")
                            .size(11.5)
                            .strong()
                            .color(if has_ooo { p.gold } else { p.text_secondary }),
                    )
                    .fill(if has_ooo {
                        p.gold_soft
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if has_ooo { p.gold } else { p.border_subtle },
                    ))
                    .corner_radius(CornerRadius::same(10));
                    if ui
                        .add(sort_btn)
                        .on_hover_text(
                            "Topologically sort load order so every dependency loads before its dependents",
                        )
                        .clicked()
                    {
                        auto_sort_clicked = true;
                    }
                }

                if self.explicit_load_order.is_some() && ui.small_button("Reset order").clicked() {
                    reset_order_clicked = true;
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
                            if ui.small_button("Add default categories").clicked() {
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
                                if let Some(ref dir) = self.mods_dir {
                                    let _ = save_layout(dir, &self.mod_layout);
                                }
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
                                        egui::Button::new(RichText::new("●").size(11.0).color(fg))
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
                            if ui.small_button("Add category").clicked() {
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
                                        if let Some(ref dir) = self.mods_dir {
                                            let _ = save_layout(dir, &self.mod_layout);
                                        }
                                    }
                                    self.new_category_input.clear();
                                }
                            }
                        });
                    });
            }

            if self.bulk_select_mode {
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
                                    .strong()
                                    .color(p.accent_highlight),
                            );
                            if ui.small_button("Select all").clicked() {
                                self.bulk_selected =
                                    mods_snapshot.iter().map(|m| m.mod_id.clone()).collect();
                            }
                            if ui.small_button("Clear selection").clicked() {
                                self.bulk_selected.clear();
                            }
                            if ui
                                .add_enabled(
                                    !self.bulk_selected.is_empty(),
                                    egui::Button::new("Enable selected"),
                                )
                                .clicked()
                            {
                                bulk_action = Some(true);
                            }
                            if ui
                                .add_enabled(
                                    !self.bulk_selected.is_empty(),
                                    egui::Button::new("Disable selected"),
                                )
                                .clicked()
                            {
                                bulk_action = Some(false);
                            }
                        });
                    });
            }
            ui.add_space(8.0);
        }

        if toggle_density_clicked {
            self.toggle_density();
        }
        if fix_all_deps {
            self.fix_all_disabled_deps();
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
                        "Cleared fablex_load_order.json — using automatic dependency order."
                            .to_owned(),
                        Some(UndoEntry::LoadOrder {
                            previous_order: prev,
                            label: "resetting load order".to_owned(),
                        }),
                    );
                    self.refresh_all();
                }
            }
        }
        if let Some(enable_val) = bulk_action {
            let ids: Vec<String> = self.bulk_selected.iter().cloned().collect();
            self.apply_bulk_mod_switch(&ids, enable_val, "bulk mod switch");
        }

        if mods_snapshot.is_empty() {
            let proxy_ready = self.in_sample_mode
                || self
                    .game_dir
                    .as_deref()
                    .is_some_and(|g| g.join("version.dll").is_file());
            let mut pick_first_mod = false;
            let mut open_creator = false;
            ui.add_space(16.0);
            theme::card_frame(p, false, 14)
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(540.0));
                    ui.label(
                        RichText::new("Get Started with Fable Mod Manager")
                            .size(18.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Your FableExtMods workspace is ready — complete these quick steps to start playing modded.",
                        )
                        .size(12.5)
                        .color(p.text_secondary),
                    );
                    ui.add_space(12.0);
                    for (done, title, detail) in [
                        (
                            true,
                            "1. FableExtMods/ layout initialized",
                            "Config, loadouts, runtime, and staging directories are ready.",
                        ),
                        (
                            proxy_ready,
                            "2. FableExt proxy (version.dll)",
                            if proxy_ready {
                                "Detected next to Fable.exe — ready to load mods."
                            } else {
                                "Place FableExt's version.dll next to Fable.exe before launching Modded."
                            },
                        ),
                        (
                            false,
                            "3. Install your first mod",
                            "Drag and drop a .zip archive anywhere on this window, pick one below, or scaffold a starter mod.",
                        ),
                    ] {
                        ui.horizontal_wrapped(|ui| {
                            theme::badge_pill(
                                ui,
                                if done { "✓ Done" } else { "Next" },
                                if done { p.accent_highlight } else { p.gold },
                                if done { p.accent_soft } else { p.gold_soft },
                            );
                            ui.vertical(|ui| {
                                ui.label(RichText::new(title).strong().color(p.text_primary));
                                ui.label(RichText::new(detail).size(12.0).color(p.text_muted));
                            });
                        });
                        ui.add_space(6.0);
                    }
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !game_running,
                                egui::Button::new(
                                    RichText::new("Install first mod archive…")
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(p.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            pick_first_mod = true;
                        }
                        if ui.button("Open Mod Creator Wizard").clicked() {
                            open_creator = true;
                        }
                    });
                });
            if pick_first_mod {
                if let Some(path) = self.platform.pick_mod_archive() {
                    self.queue_install_path(path);
                }
            }
            if open_creator {
                self.tools.tab = ToolsTab::ModCreator;
                self.navigate_to_page(ActivePage::Tools);
            }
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
        self.last_visible_mod_ids = visible_mods.iter().map(|(_, e)| e.mod_id.clone()).collect();
        let can_reorder = !game_running && total_count > 1 && self.sort_mode == ModSortMode::LoadOrder;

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
            ui.add_space(12.0);
            ui.label(RichText::new("No mods match the current filter.").color(p.text_muted));
        } else {
            let separators = self.mod_layout.separators.clone();
            let has_categories = !separators.is_empty();
            ScrollArea::vertical()
                .id_salt("mod_list_scroll")
                .show(ui, |ui| {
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
                            egui::Frame::new()
                                .fill(cat_bg)
                                .stroke(Stroke::new(1.0, cat_fg.linear_multiply(0.45)))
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
                                                    .strong()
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
                                                    .small_button("●")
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
                                                        .small_button("Disable all")
                                                        .on_hover_text(format!(
                                                            "Switch OFF all mods in '{}'",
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
                                                        .small_button("Enable all")
                                                        .on_hover_text(format!(
                                                            "Switch ON all mods in '{}'",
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
                                        can_reorder,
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
                                    can_reorder,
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
                                can_reorder,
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
        }

        if let Some(fav_id) = favorite_toggle {
            self.toggle_favorite(&fav_id);
        }
        if let Some(sep_idx) = toggle_separator_idx {
            if let Some(sep) = self.mod_layout.separators.get_mut(sep_idx) {
                sep.collapsed = !sep.collapsed;
                if let Some(ref dir) = self.mods_dir {
                    let _ = save_layout(dir, &self.mod_layout);
                }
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
                if let Some(ref dir) = self.mods_dir {
                    let _ = save_layout(dir, &self.mod_layout);
                }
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
                            format!("Enabled required dependencies: {}.", enabled.join(", ")),
                            None,
                        );
                        self.refresh_all();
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_mod_row(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        order_idx: usize,
        total_count: usize,
        can_reorder: bool,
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
        let is_fav = self.mod_layout.favorites.contains(&entry.mod_id);
        let compact = self.view_density == ViewDensity::Compact;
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

        let card_radius = if compact { 9 } else { 12 };
        let frame = theme::card_frame(p, is_selected, card_radius).inner_margin(if compact {
            Margin {
                left: 12,
                right: 8,
                top: 5,
                bottom: 5,
            }
        } else {
            Margin {
                left: 14,
                right: 11,
                top: 10,
                bottom: 10,
            }
        });

        let (zone_resp, dropped_idx) = ui.dnd_drop_zone::<usize, ()>(frame, |ui| {
            ui.set_width(ui.available_width());

            // Row 1: Priority + Mod Emblem Avatar + Pill Toggle + Title + Quiet Version | Whisper-Quiet Actions
            ui.horizontal(|ui| {
                if can_reorder {
                    let drag_id = ui.scope_id().with(("drag_mod", &entry.mod_id));
                    ui.dnd_drag_source(drag_id, order_idx, |ui| {
                        ui.label(
                            RichText::new(format!("#{}", order_idx + 1))
                                .size(11.0)
                                .monospace()
                                .color(p.text_muted),
                        );
                    });
                } else {
                    ui.label(
                        RichText::new(format!("#{}", order_idx + 1))
                            .size(11.0)
                            .monospace()
                            .color(p.text_muted),
                    );
                }

                if self.bulk_select_mode {
                    let mut checked = self.bulk_selected.contains(&entry.mod_id);
                    if ui
                        .checkbox(&mut checked, format!("Select {}", entry.mod_id))
                        .changed()
                    {
                        if checked {
                            self.bulk_selected.insert(entry.mod_id.clone());
                        } else {
                            self.bulk_selected.remove(&entry.mod_id);
                        }
                    }
                }

                // Crisp Visual Mod Emblem Avatar
                let emblem_sz = if compact { 20.0 } else { 28.0 };
                let (emblem_rect, _) =
                    ui.allocate_exact_size(vec2(emblem_sz, emblem_sz), Sense::hover());
                theme::draw_mod_emblem(
                    ui.painter(),
                    emblem_rect,
                    p,
                    primary_tag,
                    !entry.player_off,
                );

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
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(&entry.name)
                                .size(if compact { 13.0 } else { 14.5 })
                                .strong()
                                .color(title_col),
                        )
                        .sense(Sense::click()),
                    )
                    .clicked()
                {
                    *select_request = Some((entry.mod_id.clone(), None));
                }

                if !entry.version.is_empty() {
                    ui.label(
                        RichText::new(format!("v{}", entry.version))
                            .size(11.5)
                            .color(p.text_muted),
                    );
                }

                if !compact {
                    // On cards, surface trust badges ONLY when elevated (Native / Game memory) to stay calm.
                    // Full trust level (including Sandboxed) is always displayed in the Inspector.
                    if entry.trust_level != ModTrustLevel::Sandboxed {
                        render_trust_badge(ui, p, entry.trust_level);
                    }
                } else {
                    // Compact single-line inline pills (Config + conflict indicator)
                    if is_configurable
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Config")
                                        .size(10.5)
                                        .strong()
                                        .color(p.accent_highlight),
                                )
                                .fill(p.accent_soft)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(10)),
                            )
                            .clicked()
                    {
                        *select_request =
                            Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                    }
                    if let Some(conf) = self.conflict_report.per_mod.get(&entry.mod_id) {
                        if !conf.overridden_by_mods.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Overridden by {}",
                                            conf.overridden_by_mods.len()
                                        ))
                                        .size(10.5)
                                        .color(p.gold),
                                    )
                                    .fill(p.gold_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(10)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                    }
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
                        22.0,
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
                        22.0,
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

                    if can_reorder {
                        if theme::quiet_icon_button(
                            ui,
                            p,
                            Icon::ArrowDown,
                            20.0,
                            &format!("Move down {}", entry.mod_id),
                            "Move down in load order (higher priority, wins overrides)",
                            false,
                            false,
                            order_idx + 1 < total_count,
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
                            20.0,
                            &format!("Move up {}", entry.mod_id),
                            "Move up in load order (earlier priority)",
                            false,
                            false,
                            order_idx > 0,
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
                        20.0,
                        &format!("Favorite {}", entry.mod_id),
                        if is_fav {
                            "Remove from favorites"
                        } else {
                            "Pin as favorite"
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
                                    .size(11.5)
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
                                        RichText::new(tag.label()).size(11.0).strong().color(fg),
                                    )
                                    .fill(bg)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(11)),
                                )
                                .on_hover_text("Open visual TOML settings for this mod")
                                .clicked()
                            {
                                *select_request =
                                    Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                            }
                        } else {
                            theme::badge_pill(ui, tag.label(), fg, bg);
                        }
                    }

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
                                RichText::new("Note").size(11.0).color(p.text_secondary),
                            )
                            .fill(p.bg_input)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(11)),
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
                                        .size(11.0)
                                        .strong()
                                        .color(p.accent_highlight),
                                    )
                                    .fill(p.accent_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(11)),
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
                                        .size(11.0)
                                        .strong()
                                        .color(p.gold),
                                    )
                                    .fill(p.gold_soft)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(11)),
                                )
                                .clicked()
                        {
                            *select_request =
                                Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                        }
                    }

                    if !entry.player_off {
                        if let Some(disabled_deps) = self.mod_disabled_deps.get(&entry.mod_id) {
                            if !disabled_deps.is_empty()
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!(
                                                "Enable deps for {} ({})",
                                                entry.mod_id,
                                                disabled_deps.len()
                                            ))
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                        )
                                        .fill(p.accent)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(11)),
                                    )
                                    .clicked()
                            {
                                *enable_deps_mod = Some(entry.mod_id.clone());
                            }
                        }
                    }

                    if !entry.managed_by_installer {
                        theme::badge_pill(ui, "External", p.gold, p.gold_soft);
                    }

                    if let Some(bytes) = disk_bytes {
                        if bytes > 0 {
                            ui.label(
                                RichText::new(format_bytes(bytes))
                                    .size(11.0)
                                    .color(p.text_muted),
                            );
                        }
                    }
                });
            }
        });

        // Right-click Context Menu (MO2 / BG3MM / Modrinth staple!)
        let card_rect = zone_resp.response.rect;
        zone_resp.response.context_menu(|ui| {
            ui.label(RichText::new(&entry.name).strong().color(p.text_primary));
            ui.separator();
            let toggle_txt = if entry.player_off {
                "Enable mod"
            } else {
                "Disable mod"
            };
            if ui.button(toggle_txt).clicked() {
                *toggle_action = Some((entry.mod_id.clone(), entry.player_off));
                ui.close();
            }
            if can_reorder {
                ui.separator();
                if ui.add_enabled(order_idx > 0, egui::Button::new("Move to Top")).clicked() {
                    *move_edge_request = Some((entry.mod_id.clone(), true));
                    ui.close();
                }
                if ui.add_enabled(order_idx > 0, egui::Button::new("Move Up")).clicked() {
                    *move_request = Some((entry.mod_id.clone(), -1));
                    ui.close();
                }
                if ui
                    .add_enabled(order_idx + 1 < total_count, egui::Button::new("Move Down"))
                    .clicked()
                {
                    *move_request = Some((entry.mod_id.clone(), 1));
                    ui.close();
                }
                if ui
                    .add_enabled(order_idx + 1 < total_count, egui::Button::new("Move to Bottom"))
                    .clicked()
                {
                    *move_edge_request = Some((entry.mod_id.clone(), false));
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .button(if is_fav {
                    "Unpin favorite"
                } else {
                    "Pin favorite"
                })
                .clicked()
            {
                *favorite_toggle = Some(entry.mod_id.clone());
                ui.close();
            }
            if is_configurable && ui.button("Open mod settings").clicked() {
                *select_request = Some((entry.mod_id.clone(), Some(InspectorTab::Settings)));
                ui.close();
            }
            if ui.button("Inspect conflicts").clicked() {
                *select_request = Some((entry.mod_id.clone(), Some(InspectorTab::Conflicts)));
                ui.close();
            }
            if ui.button("Open mod folder").clicked() {
                *open_mod_folder_path = Some(entry.path.clone());
                ui.close();
            }
            if ui.button("Copy mod ID").clicked() {
                *copy_mod_id_req = Some(entry.mod_id.clone());
                ui.close();
            }
            if !game_running && entry.managed_by_installer {
                ui.separator();
                if ui
                    .button(RichText::new("Remove to Recycle Bin").color(p.coral))
                    .clicked()
                {
                    *remove_request = Some((entry.mod_id.clone(), entry.name.clone()));
                    ui.close();
                }
            }
        });

        // Paint subtle hover lift border + crisp 3px left status stripe on the card
        let hovered = ui.rect_contains_pointer(card_rect);
        ui.data_mut(|d| d.insert_temp(hover_id, hovered));
        if hovered && !is_selected {
            ui.painter().rect_stroke(
                card_rect,
                CornerRadius::same(card_radius),
                Stroke::new(1.0, p.border_strong),
                egui::StrokeKind::Inside,
            );
        }
        let stripe_col = match &entry.state {
            ModLoadState::On if is_selected => p.accent_highlight,
            ModLoadState::On => p.accent,
            ModLoadState::NotLoaded { .. } => p.coral,
            ModLoadState::OmittedFromLoadOrder => p.gold,
            ModLoadState::OffByPlayer | ModLoadState::OffInManager => {
                p.text_muted.linear_multiply(0.4)
            }
        };
        let stripe_pad = if compact { 6.0 } else { 10.0 };
        let stripe = Rect::from_min_max(
            pos2(card_rect.left() + 2.0, card_rect.top() + stripe_pad),
            pos2(card_rect.left() + 4.8, card_rect.bottom() - stripe_pad),
        );
        ui.painter()
            .rect_filled(stripe, CornerRadius::same(2), stripe_col);

        // Paint tactile insertion line during drag-and-drop reordering
        if zone_resp.response.dnd_hover_payload::<usize>().is_some() {
            theme::paint_drop_insertion_line(ui.painter(), card_rect, p);
        }

        if let Some(payload) = dropped_idx {
            *drag_drop_reorder = Some((*payload, order_idx));
        }

        ui.add_space(if compact { 4.0 } else { 7.5 });
    }
}

pub(super) fn render_metric_cell(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    value: &str,
    value_col: Color32,
    highlighted: bool,
    interactive: bool,
) -> egui::Response {
    let resp = egui::Frame::new()
        .fill(if highlighted {
            p.gold_soft
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(label)
                    .size(10.5)
                    .color(p.text_muted),
            );
            ui.add_space(1.0);
            ui.label(RichText::new(value).size(14.0).strong().color(value_col));
        })
        .response;
    if interactive && ui.rect_contains_pointer(resp.rect) {
        ui.painter().rect_filled(
            resp.rect,
            CornerRadius::same(8),
            p.bg_card_hover.linear_multiply(0.55),
        );
    }
    resp.interact(Sense::click())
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
