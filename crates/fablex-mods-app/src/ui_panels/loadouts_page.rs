//! The Loadouts page.

use crate::mod_insights::UndoEntry;
use crate::wording::count;
use super::*;

impl ModsApp {
    pub(crate) fn render_loadouts_page(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(mods_dir) = self.mods_dir.clone() else {
            self.active_page = ActivePage::Mods;
            return;
        };

        let mut close = theme::page_header(
            ui,
            p,
            "Loadouts",
            "Save which mods are on, their order and settings. Switch between sets or share them.",
            None,
        );
        let mut do_save = false;
        let mut do_undo = false;
        let mut preview_target: Option<Loadout> = None;
        let mut share_target: Option<Loadout> = None;
        let mut delete_target: Option<String> = None;
        let mut do_apply = false;
        let mut clear_preview = false;
        let mut do_import_code = false;
        let mut do_copy_list = false;
        let mut do_backup_zip = false;
        let mut do_open_pack = false;
        let mut link_action = None;
        let active_match_name = self.active_matching_loadout_name();

        theme::page_scroll(ui, "loadouts_page_scroll", 0.0, |ui| {
                // Save current setup card
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label(
                                RichText::new("Loadout name")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            let edit = ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.loadout_name_input)
                                        .desired_width(240.0)
                                        .hint_text("e.g. Exploration"),
                                )
                                .labelled_by(lbl.id);
                            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                do_save = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Save loadout")
                                            .strong()
                                            .color(p.on_accent),
                                    )
                                    .fill(p.accent),
                                )
                                .clicked()
                            {
                                do_save = true;
                            }
                        });
                    });

                if let Some((ref last_name, _)) = self.last_loadout_undo {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(p.gold_soft)
                        .stroke(Stroke::new(1.0, p.gold.linear_multiply(0.45)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(p.gold, format!("Last applied: {last_name}"));
                                if ui.button("Undo last loadout").clicked() {
                                    do_undo = true;
                                }
                            });
                        });
                }

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("Saved loadouts ({})", self.loadouts.len()))
                            .size(13.0)
                            .strong()
                            .color(p.text_secondary),
                    );
                    if let Some(ref matched) = active_match_name {
                        theme::badge_pill(
                            ui,
                            &format!("In use: {matched}"),
                            p.accent_highlight,
                            p.accent_soft,
                        );
                    } else if !self.loadouts.is_empty() {
                        theme::badge_pill(ui, "Changed since last loadout", p.gold, p.gold_soft);
                    }
                });
                ui.add_space(6.0);

                if self.loadouts.is_empty() {
                    egui::Frame::new()
                        .fill(p.bg_card)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "No loadouts yet. Type a name above and press Save loadout.",
                                )
                                .color(p.text_muted),
                            );
                        });
                } else {
                    for lo in &self.loadouts {
                        theme::card_frame(p, false, 11)
                            .inner_margin(Margin::symmetric(14, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&lo.name)
                                            .size(14.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    let cfg_note = if lo.configs.is_empty() {
                                        String::new()
                                    } else {
                                        format!(
                                            ", settings for {}",
                                            count(lo.configs.len(), "mod", "mods")
                                        )
                                    };
                                    theme::badge_pill(
                                        ui,
                                        &format!(
                                            "{} off{cfg_note}",
                                            count(lo.off.len(), "mod", "mods")
                                        ),
                                        p.text_secondary,
                                        p.bg_deep,
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            if theme::icon_button(
                                                ui,
                                                p,
                                                Icon::Trash,
                                                28.0,
                                                &format!("Delete {}", lo.name),
                                                &format!("Delete loadout '{}'", lo.name),
                                                false,
                                                true,
                                                true,
                                            )
                                            .clicked()
                                            {
                                                delete_target = Some(lo.name.clone());
                                            }
                                            if ui
                                                .button("Share")
                                                .on_hover_text(format!(
                                                    "Copy a share code for '{}'",
                                                    lo.name
                                                ))
                                                .clicked()
                                            {
                                                share_target = Some(lo.clone());
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(format!(
                                                            "Preview {}",
                                                            lo.name
                                                        ))
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.accent_highlight),
                                                    )
                                                    .fill(p.accent_soft)
                                                    .stroke(Stroke::new(1.0, p.accent)),
                                                )
                                                .clicked()
                                            {
                                                preview_target = Some(lo.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(5.0);
                    }
                }

                if let Some(ref preview) = self.loadout_preview {
                    ui.add_space(8.0);
                    let known = self.mod_names();
                    let all_names = |ids: &[String]| {
                        ids.iter().map(|id| known.of(id)).collect::<Vec<_>>().join(", ")
                    };
                    let top = ui.cursor().min;
                    if std::mem::take(&mut self.scroll_to_preview) {
                        let place = egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0));
                        ui.scroll_to_rect(place, Some(egui::Align::TOP));
                    }
                    egui::Frame::new()
                        .fill(p.bg_card_selected)
                        .stroke(Stroke::new(1.5, p.accent))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(format!("Preview: {}", preview.name))
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(4.0);
                            if preview.is_empty() {
                                ui.label(if preview.missing_mods.is_empty() {
                                    "Nothing to change. You are already using this loadout."
                                } else {
                                    "Nothing to change for the mods you have."
                                });
                            } else {
                                if !preview.switch_on.is_empty() {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!("Switch on ({})", preview.switch_on.len()),
                                    );
                                    ui.weak(all_names(&preview.switch_on));
                                }
                                if !preview.switch_off.is_empty() {
                                    ui.colored_label(
                                        p.gold,
                                        format!("Switch off ({})", preview.switch_off.len()),
                                    );
                                    ui.weak(all_names(&preview.switch_off));
                                }
                                if preview.order_changed {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!(
                                            "Load order changes ({} mods)",
                                            preview.target_load_order.len()
                                        ),
                                    );
                                }
                                if !preview.config_changes.is_empty() {
                                    ui.colored_label(
                                        p.accent_highlight,
                                        format!(
                                            "Mod settings that change ({}): {}",
                                            preview.config_changes.len(),
                                            all_names(&preview.config_changes)
                                        ),
                                    );
                                }
                            }
                            link_action = self.source_links.render_missing_mods(ui, p, preview);
                            if !preview.version_mismatches.is_empty() {
                                let details: Vec<String> = preview
                                    .version_mismatches
                                    .iter()
                                    .map(|(id, pin, cur)| {
                                        format!("{} (loadout v{pin}, yours v{cur})", known.of(id))
                                    })
                                    .collect();
                                ui.colored_label(
                                    p.gold,
                                    format!("Version differences: {}", details.join(", ")),
                                );
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Apply loadout")
                                                .strong()
                                                .color(p.on_accent),
                                        )
                                        .fill(p.accent),
                                    )
                                    .clicked()
                                {
                                    do_apply = true;
                                }
                                if ui.button("Cancel").clicked() {
                                    clear_preview = true;
                                }
                            });
                        });
                }

                // Compare Two Loadouts side-by-side when 2+ loadouts exist
                if self.loadouts.len() >= 2 {
                    if self.loadout_compare_left >= self.loadouts.len() {
                        self.loadout_compare_left = 0;
                    }
                    if self.loadout_compare_right >= self.loadouts.len() {
                        self.loadout_compare_right = 1.min(self.loadouts.len() - 1);
                    }
                    if self.loadout_compare_left == self.loadout_compare_right {
                        self.loadout_compare_right =
                            (self.loadout_compare_left + 1) % self.loadouts.len();
                    }
                    ui.add_space(10.0);
                    theme::card_frame(p, false, 12)
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Compare two loadouts")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                let left_name = self.loadouts[self.loadout_compare_left].name.clone();
                                egui::ComboBox::from_label("First loadout")
                                    .selected_text(left_name)
                                    .show_ui(ui, |ui| {
                                        for (i, lo) in self.loadouts.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut self.loadout_compare_left,
                                                i,
                                                &lo.name,
                                            );
                                        }
                                    });
                                let right_name =
                                    self.loadouts[self.loadout_compare_right].name.clone();
                                egui::ComboBox::from_label("Second loadout")
                                    .selected_text(right_name)
                                    .show_ui(ui, |ui| {
                                        for (i, lo) in self.loadouts.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut self.loadout_compare_right,
                                                i,
                                                &lo.name,
                                            );
                                        }
                                    });
                            });
                            let installed_ids: Vec<String> = self
                                .report
                                .as_ref()
                                .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                                .unwrap_or_default();
                            let d = diff_loadouts(
                                &self.loadouts[self.loadout_compare_left],
                                &self.loadouts[self.loadout_compare_right],
                                &installed_ids,
                            );
                            // The person's own names, or what the loadout calls a mod that is not here.
                            let (left, right) = (
                                &self.loadouts[self.loadout_compare_left].mod_names,
                                &self.loadouts[self.loadout_compare_right].mod_names,
                            );
                            let known = self.mod_names();
                            let all = |ids: &[String]| {
                                let name = |id: &String| {
                                    let own = known.of(id);
                                    if own != *id {
                                        return own.to_string();
                                    }
                                    left.get(id).or_else(|| right.get(id)).unwrap_or(id).clone()
                                };
                                ids.iter().map(name).collect::<Vec<_>>().join(", ")
                            };
                            ui.add_space(6.0);
                            if d.is_identical() {
                                ui.colored_label(
                                    p.accent_highlight,
                                    "Both loadouts are the same.",
                                );
                            } else {
                                if !d.only_enabled_in_left.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "On only in {}: {}",
                                            d.left_name,
                                            all(&d.only_enabled_in_left)
                                        ))
                                        .size(12.0)
                                        .color(p.accent_highlight),
                                    );
                                }
                                if !d.only_enabled_in_right.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "On only in {}: {}",
                                            d.right_name,
                                            all(&d.only_enabled_in_right)
                                        ))
                                        .size(12.0)
                                        .color(p.gold),
                                    );
                                }
                                if d.order_changed {
                                    ui.label(
                                        RichText::new("The load order is different.")
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                }
                                if !d.config_diffs.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Different settings: {}",
                                            all(&d.config_diffs)
                                        ))
                                        .size(12.0)
                                        .color(p.blue),
                                    );
                                }
                            }
                        });
                }

                // Share / Import & Export section
                ui.add_space(10.0);
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("Share and back up")
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(6.0);
                        if !self.last_share_code.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                let lbl = ui.label("Share code:");
                                let mut ro = self.last_share_code.clone();
                                ui.add(egui::TextEdit::singleline(&mut ro).desired_width(300.0))
                                    .labelled_by(lbl.id);
                                if ui.button("Copy share code").clicked() {
                                    ui.ctx().copy_text(self.last_share_code.clone());
                                    self.push_toast(
                                        false,
                                        "Share code copied.".to_owned(),
                                        None,
                                    );
                                }
                            });
                            ui.add_space(4.0);
                        }
                        ui.horizontal_wrapped(|ui| {
                            let lbl = ui.label("Import share code");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.import_share_code_input)
                                    .desired_width(280.0)
                                    .hint_text("Paste a share code"),
                            )
                            .labelled_by(lbl.id);
                            if ui.button("Add loadout").clicked() {
                                do_import_code = true;
                            }
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button("Copy mod list")
                                .on_hover_text("One mod per line, + for on and - for off")
                                .clicked()
                            {
                                do_copy_list = true;
                            }
                            if ui
                                .button("Open modpack…")
                                .on_hover_text("Look at a friend's modpack (.fmmpack.zip) before anything changes")
                                .clicked()
                            {
                                do_open_pack = true;
                            }
                            if ui
                                .button("Back up settings")
                                .on_hover_text("Saves mod settings, loadouts and load order as a zip in FableExtMods/_backups/")
                                .clicked()
                            {
                                do_backup_zip = true;
                            }
                            let modpack = LibraryRead::Modpack {
                                name: active_match_name
                                    .as_deref()
                                    .unwrap_or("Albion Modpack")
                                    .to_owned(),
                                with_mods: self.modpack_include_mods,
                                with_links: self.source_links.include_in_pack,
                            };
                            let idle = !self.is_reading(&modpack);
                            if ui
                                .add_enabled(idle, egui::Button::new("Export modpack"))
                                .on_hover_text("One file (.fmmpack.zip) with the loadout, a share code, the settings and, if you want, the mods")
                                .clicked()
                            {
                                self.request_read(modpack.clone());
                            }
                            self.show_read_progress(ui, p, &modpack);
                        });
                        ui.add_space(4.0);
                        theme::checkbox(
                            ui,
                            p,
                            &mut self.modpack_include_mods,
                            "Include the mods in the modpack (mods with DLLs are left out for safety)",
                        );
                        theme::checkbox(
                            ui,
                            p,
                            &mut self.source_links.include_in_pack,
                            "Include links to where you got the mods",
                        );
                    });
            });

        if do_copy_list {
            let entries = self.ordered_mod_entries();
            let text = mod_insights::mod_list_text(&entries);
            ui.ctx().copy_text(text);
            self.push_toast(
                false,
                "Mod list copied.".to_owned(),
                None,
            );
        }
        if do_open_pack {
            if let Some(path) = self.platform.pick_mod_archive() {
                self.queue_install_path(path);
            }
        }
        if do_backup_zip {
            match export_config_backup_zip(&mods_dir) {
                Ok(path) => {
                    self.push_toast(
                        false,
                        format!("Backup saved to {}.", path.display()),
                        None,
                    );
                }
                Err(err) => self.push_toast(true, format!("Backup failed: {err}"), None),
            }
        }

        let find_loadout = |app: &Self, name: &str| {
            let name = name.trim();
            app.loadouts
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(name))
                .cloned()
        };

        if do_save {
            let previous = find_loadout(self, &self.loadout_name_input);
            match save_loadout(&mods_dir, &self.loadout_name_input) {
                Ok(saved) => {
                    self.loadout_name_input.clear();
                    self.library_edited();
                    self.loadouts = list_loadouts(&mods_dir);
                    let undo = previous.map(|previous| UndoEntry::Loadout {
                        label: format!("saving over loadout '{}'", previous.name),
                        previous: Box::new(previous),
                        replaced: true,
                    });
                    self.push_toast(false, format!("Saved loadout '{}'.", saved.name), undo);
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if let Some(target) = share_target {
            self.share_loadout(ui.ctx(), target);
        }

        if let Some(action) = link_action {
            self.apply_loadout_link_action(ui.ctx(), action);
        }

        if do_import_code {
            match import_loadout_code(&mods_dir, &self.import_share_code_input) {
                Ok(result) => {
                    let imported = result.loadout;
                    let left_out = self
                        .source_links
                        .note_import(&imported.name, result.dropped_links);
                    let saved_as = match &result.renamed_from {
                        Some(taken) => format!(
                            "You already have a loadout named '{taken}', so this one was saved as '{}'.",
                            imported.name
                        ),
                        None => format!("Added loadout '{}'.", imported.name),
                    };
                    self.import_share_code_input.clear();
                    self.library_edited();
                    self.loadouts = list_loadouts(&mods_dir);
                    self.preview_loadout(&mods_dir, &imported);
                    self.push_toast(
                        false,
                        format!("{saved_as} Check what changes before you apply it.{left_out}"),
                        None,
                    );
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if let Some(target) = preview_target {
            self.preview_loadout(&mods_dir, &target);
        }

        if let Some(name) = delete_target {
            let previous = find_loadout(self, &name);
            match delete_loadout(&mods_dir, &name) {
                Ok(_) => {
                    if self
                        .loadout_preview
                        .as_ref()
                        .is_some_and(|p| p.name.eq_ignore_ascii_case(&name))
                    {
                        self.loadout_preview = None;
                    }
                    self.library_edited();
                    self.loadouts = list_loadouts(&mods_dir);
                    let undo = previous.map(|previous| UndoEntry::Loadout {
                        previous: Box::new(previous),
                        replaced: false,
                        label: format!("deleting loadout '{name}'"),
                    });
                    self.push_toast(false, format!("Deleted loadout '{name}'."), undo);
                }
                Err(err) => {
                    self.push_toast(true, err.to_string(), None);
                }
            }
        }

        if clear_preview {
            self.loadout_preview = None;
        }

        if do_apply {
            if let Some(preview) = self.loadout_preview.take() {
                let installed_ids: Vec<String> = self
                    .report
                    .as_ref()
                    .map(|r| r.mods.iter().map(|m| m.mod_id.clone()).collect())
                    .unwrap_or_default();
                let loadout = Loadout {
                    schema_version: LOADOUT_SCHEMA_VERSION,
                    name: preview.name.clone(),
                    off: preview.target_off,
                    load_order: preview.target_load_order,
                    pinned_versions: preview.pinned_versions,
                    configs: preview.target_configs,
                    mod_names: preview.mod_names,
                    source_links: preview.source_links,
                };
                match apply_full_loadout(&mods_dir, &loadout, &installed_ids) {
                    Ok(snapshot) => {
                        self.last_loadout_undo = Some((preview.name.clone(), snapshot.clone()));
                        history::record_event(
                            &mods_dir,
                            HistoryKind::LoadoutApply,
                            format!("Applied loadout '{}'", preview.name),
                        );
                        close = true;
                        self.push_toast(
                            false,
                            format!(
                                "Now using '{}'. It applies the next time you start the game.",
                                preview.name
                            ),
                            Some(UndoEntry::Setup {
                                previous: Box::new(snapshot),
                                applied: preview.name,
                            }),
                        );
                        self.show_changed_setup();
                    }
                    Err(err) => {
                        self.push_toast(true, err.to_string(), None);
                    }
                }
            }
        }

        if do_undo {
            if let Some((last_name, snapshot)) = self.last_loadout_undo.take() {
                match restore_full_snapshot(&mods_dir, &snapshot) {
                    Ok(()) => {
                        // Undo must not go back to the same setup a second time.
                        self.undo_stack.retain(|entry| {
                            !matches!(entry, UndoEntry::Setup { previous, .. } if **previous == snapshot)
                        });
                        self.loadout_preview = None;
                        close = true;
                        self.push_toast(
                            false,
                            format!("Went back to the setup before '{last_name}'."),
                            None,
                        );
                        self.show_changed_setup();
                    }
                    Err(err) => {
                        self.last_loadout_undo = Some((last_name, snapshot));
                        self.push_toast(true, err.to_string(), None);
                    }
                }
            }
        }

        if close {
            self.active_page = ActivePage::Mods;
            self.loadout_preview = None;
        }
    }
}
