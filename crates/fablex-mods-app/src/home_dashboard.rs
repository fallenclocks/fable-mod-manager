//! Editorial **Home Dashboard** (`ActivePage::Home`) inspired by Apple macOS / Steam / Modrinth:
//! - Atmospheric Albion Hero Card with live status, active mod counts, and one-click Play
//! - macOS System Settings-style Storage Breakdown bar by mod type
//! - Favorite / Highlighted Mods quick-launch strip
//! - Crisp Quick Actions grid (`Install Mod`, `Loadouts`, `Data & Conflicts`, `Bisector`, `Preferences`)

use egui::{vec2, Color32, CornerRadius, Margin, RichText, ScrollArea, Sense, Stroke, Ui};

use crate::app::{primary_format_tag, ActivePage, ModsApp};
use crate::inspector::InspectorTab;
use crate::launcher::LaunchMode;
use crate::mod_formats::ModFormatTag;
use crate::mod_insights::format_bytes;
use crate::theme::{self, Icon, Palette};
use crate::ui_panels::ToolsTab;

impl ModsApp {
    pub(crate) fn render_home_dashboard(&mut self, ui: &mut Ui, p: &Palette) {
        let ordered = self.ordered_mod_entries();
        let total = ordered.len();
        let enabled = ordered.iter().filter(|m| !m.player_off).count();
        let conflicts = self.conflict_report.all_conflicts.len();
        let game_running = self.is_game_running();
        let has_ready = self.has_ready_mods_dir();

        let mut nav_to: Option<ActivePage> = None;
        let mut open_tools_tab: Option<ToolsTab> = None;
        let mut launch_req: Option<LaunchMode> = None;
        let mut inspect_mod: Option<(String, Option<InspectorTab>)> = None;
        let mut install_mod_click = false;
        let active_loadout_name = self.active_matching_loadout_name();

        ScrollArea::vertical()
            .id_salt("home_dashboard_scroll")
            .show(ui, |ui| {
                // 1. Atmospheric Albion Hero Banner Card
                let hero_frame = theme::card_frame(p, false, 14).inner_margin(Margin::same(0));
                let hero_resp = hero_frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let inner_pad = Margin::symmetric(20, 14);
                    egui::Frame::new().inner_margin(inner_pad).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (logo_r, _) =
                                ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
                            theme::draw_brand_logo(ui, logo_r);
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(if self.in_sample_mode {
                                            "Albion Practice Library"
                                        } else {
                                            "Fable · Modded Workspace"
                                        })
                                        .size(20.0)
                                        .strong()
                                        .color(p.text_primary),
                                    );
                                    if let Some(ref lo_name) = active_loadout_name {
                                        theme::badge_pill(
                                            ui,
                                            &format!("Loadout: {lo_name}"),
                                            p.accent_highlight,
                                            p.accent_soft,
                                        );
                                    } else if !self.loadouts.is_empty() {
                                        theme::badge_pill(
                                            ui,
                                            "Loadout: Modified",
                                            p.gold,
                                            p.gold_soft,
                                        );
                                    }
                                    if let Some(ref bench) = self.tools.benchmark_report {
                                        theme::badge_pill(
                                            ui,
                                            &format!("Perf: {}", bench.grade),
                                            p.blue,
                                            p.blue_soft,
                                        );
                                    }
                                });
                                let sub = if self.vanilla_unmounted {
                                    "Clean Vanilla Restore active — re-mount anytime to play modded."
                                        .to_owned()
                                } else {
                                    format!(
                                        "{enabled} of {total} mods active · {} on disk · {} file conflict(s)",
                                        format_bytes(self.storage_summary.total_mods_bytes),
                                        conflicts
                                    )
                                };
                                ui.label(RichText::new(sub).size(12.5).color(p.text_secondary));
                            });
                        });

                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            if !self.in_sample_mode
                                && theme::primary_button(
                                    ui,
                                    p,
                                    Some(Icon::Play),
                                    "Launch Modded",
                                    has_ready && !game_running,
                                    "Close Fable or finish setup before launching.",
                                )
                                .clicked()
                            {
                                launch_req = Some(LaunchMode::Modded);
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Browse Mod Library")
                                            .strong()
                                            .color(if self.in_sample_mode {
                                                Color32::WHITE
                                            } else {
                                                p.text_primary
                                            }),
                                    )
                                    .fill(if self.in_sample_mode {
                                        p.accent
                                    } else {
                                        p.bg_input
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                nav_to = Some(ActivePage::Mods);
                            }
                            if has_ready
                                && !game_running
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Add mod archive…")
                                                .color(p.accent_highlight),
                                        )
                                        .fill(p.accent_soft)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                            {
                                install_mod_click = true;
                            }
                            if has_ready
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Performance Benchmark")
                                                .color(p.text_secondary),
                                        )
                                        .fill(p.bg_input)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                            {
                                open_tools_tab = Some(ToolsTab::Benchmark);
                            }
                            if has_ready
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Time Machine History")
                                                .color(p.text_secondary),
                                        )
                                        .fill(p.bg_input)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                            {
                                open_tools_tab = Some(ToolsTab::History);
                            }
                            if has_ready
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Downloads Shelf")
                                                .color(p.text_secondary),
                                        )
                                        .fill(p.bg_input)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(8)),
                                    )
                                    .clicked()
                            {
                                open_tools_tab = Some(ToolsTab::Downloads);
                            }
                        });
                    });
                });

                // Subtle top accent highlight line on the hero card
                let hr = hero_resp.response.rect;
                ui.painter().line_segment(
                    [
                        egui::pos2(hr.left() + 16.0, hr.top() + 1.0),
                        egui::pos2(hr.right() - 16.0, hr.top() + 1.0),
                    ],
                    Stroke::new(2.0, p.accent.linear_multiply(0.65)),
                );

                ui.add_space(10.0);

                // 2. macOS System Settings-style Storage Breakdown Bar
                theme::card_frame(p, false, 12)
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("STORAGE BREAKDOWN")
                                .size(10.5)
                                .strong()
                                .color(p.text_muted),
                        );
                        ui.add_space(6.0);
                        let mut lua_b = 0u64;
                        let mut assets_b = 0u64;
                        let mut patch_b = 0u64;
                        let mut native_b = 0u64;
                        let mut other_b = 0u64;
                        for m in &ordered {
                            let bytes = self
                                .storage_summary
                                .per_mod_bytes
                                .get(&m.mod_id)
                                .copied()
                                .unwrap_or(0);
                            let tags = self
                                .mod_formats
                                .get(&m.mod_id)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            match primary_format_tag(tags) {
                                Some(ModFormatTag::NativeDll) => native_b += bytes,
                                Some(ModFormatTag::Assets) => assets_b += bytes,
                                Some(ModFormatTag::Patch) => patch_b += bytes,
                                Some(ModFormatTag::Lua) => lua_b += bytes,
                                _ => other_b += bytes,
                            }
                        }
                        let segments = [
                            ("Lua Scripts", lua_b, p.blue),
                            ("Assets", assets_b, p.gold),
                            ("Patches", patch_b, p.purple),
                            ("Native DLL", native_b, p.coral),
                            ("Other", other_b, p.accent),
                            (
                                "Staging",
                                self.storage_summary.incoming_bytes,
                                p.text_muted,
                            ),
                        ];
                        let grand_total = self
                            .storage_summary
                            .total_mods_bytes
                            .saturating_add(self.storage_summary.incoming_bytes);
                        theme::paint_storage_bar(ui, p, &segments, &format_bytes(grand_total));
                    });

                ui.add_space(10.0);

                // 3. Pinned Favorites & Featured Mods Grid
                let featured: Vec<_> = {
                    let favs: Vec<_> = ordered
                        .iter()
                        .filter(|m| self.mod_layout.favorites.contains(&m.mod_id))
                        .take(4)
                        .collect();
                    if !favs.is_empty() {
                        favs
                    } else {
                        ordered.iter().take(4).collect()
                    }
                };
                if !featured.is_empty() {
                    let section_title = if self.mod_layout.favorites.is_empty() {
                        "YOUR MODS"
                    } else {
                        "FAVORITE MODS"
                    };
                    ui.label(
                        RichText::new(section_title)
                            .size(10.5)
                            .strong()
                            .color(p.text_muted),
                    );
                    ui.add_space(6.0);
                    let cols_n = if ui.available_width() >= 560.0 { 2 } else { 1 };
                    for chunk in featured.chunks(cols_n) {
                        ui.columns(cols_n, |cols| {
                            for (ci, m) in chunk.iter().enumerate() {
                                let tags = self
                                    .mod_formats
                                    .get(&m.mod_id)
                                    .map(Vec::as_slice)
                                    .unwrap_or(&[]);
                                let primary = primary_format_tag(tags);
                                let resp = theme::card_frame(p, false, 11)
                                    .inner_margin(Margin::symmetric(12, 9))
                                    .show(&mut cols[ci], |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            let (er, _) = ui.allocate_exact_size(
                                                vec2(30.0, 30.0),
                                                Sense::hover(),
                                            );
                                            theme::draw_mod_emblem(
                                                ui.painter(),
                                                er,
                                                p,
                                                primary,
                                                !m.player_off,
                                            );
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(&m.name)
                                                        .size(14.0)
                                                        .strong()
                                                        .color(p.text_primary),
                                                );
                                                let subtitle = m
                                                    .description
                                                    .as_deref()
                                                    .or(m.author.as_deref())
                                                    .unwrap_or(&m.mod_id);
                                                ui.label(
                                                    RichText::new(truncate_one_line(subtitle, 58))
                                                        .size(11.5)
                                                        .color(p.text_secondary),
                                                );
                                            });
                                        });
                                    })
                                    .response
                                    .interact(Sense::click());
                                if resp.clicked() {
                                    inspect_mod = Some((m.mod_id.clone(), None));
                                }
                            }
                        });
                        ui.add_space(5.0);
                    }
                    ui.add_space(6.0);
                }

                // 4. Quick Jump Actions Row
                ui.label(
                    RichText::new("QUICK WORKSPACES")
                        .size(10.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.add_space(6.0);
                let action_cols = if ui.available_width() >= 600.0 { 4 } else { 2 };
                let actions: [(Icon, &str, &str, ActivePage); 4] = [
                    (
                        Icon::Loadouts,
                        "Loadouts & Profiles",
                        "Snapshots & FMM1 codes",
                        ActivePage::Loadouts,
                    ),
                    (
                        Icon::DataTree,
                        "Virtual Data",
                        "Merged VFS & conflicts",
                        ActivePage::DataConflicts,
                    ),
                    (
                        Icon::Bisector,
                        "Crash Bisector",
                        "Isolate CTDs fast",
                        ActivePage::Bisector,
                    ),
                    (
                        Icon::Preferences,
                        "Themes & Accents",
                        "Dark, Light & colors",
                        ActivePage::Preferences,
                    ),
                ];
                for chunk in actions.chunks(action_cols) {
                    ui.columns(action_cols, |cols| {
                        for (ci, (icon, title, sub, page)) in chunk.iter().enumerate() {
                            let r = theme::card_frame(p, false, 11)
                                .inner_margin(Margin::symmetric(11, 9))
                                .show(&mut cols[ci], |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (ic_r, _) = ui.allocate_exact_size(
                                            vec2(15.0, 15.0),
                                            Sense::hover(),
                                        );
                                        theme::draw_icon(
                                            ui.painter(),
                                            ic_r,
                                            *icon,
                                            p.accent_highlight,
                                        );
                                        ui.label(
                                            RichText::new(*title)
                                                .size(13.0)
                                                .strong()
                                                .color(p.text_primary),
                                        );
                                    });
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(*sub).size(11.5).color(p.text_muted),
                                    );
                                })
                                .response
                                .interact(Sense::click());
                            if r.clicked() {
                                nav_to = Some(*page);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
            });

        if install_mod_click {
            if let Some(path) = self.platform.pick_mod_archive() {
                self.queue_install_path(path);
            }
        }
        if let Some(mode) = launch_req {
            self.trigger_launch(mode);
        }
        if let Some((mod_id, tab)) = inspect_mod {
            self.active_page = ActivePage::Mods;
            self.select_mod(mod_id, tab);
            self.compact_inspector_open = true;
        }
        if let Some(page) = nav_to {
            self.navigate_to_page(page);
        }
        if let Some(tab) = open_tools_tab {
            self.tools.tab = tab;
            self.navigate_to_page(ActivePage::Tools);
        }
    }
}

pub(crate) fn truncate_one_line(raw: &str, max_chars: usize) -> String {
    let first = raw.lines().next().unwrap_or(raw).trim();
    if first.chars().count() <= max_chars {
        return first.to_owned();
    }
    let clipped: String = first.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", clipped.trim_end())
}
