//! The pages where the player picks the options of a mod, before the question whether to install it.

use std::collections::BTreeMap;

use egui::{Color32, Response, Sense, Vec2};
use fablex_install::{GroupKind, ModOrigin, OptionKind, OptionsPlan, Prepared, UnpackProgress};

use super::*;
use crate::option_pictures::{self, Picture};
use crate::theme::Weight as _;
use crate::wording::{count, names};

/// Largest size of a picture next to its option, in points.
const PICTURE: Vec2 = Vec2::new(240.0, 135.0);

/// The options of one mod, as far as the player has got with them.
#[derive(Debug)]
pub(super) struct OptionsPrompt {
    /// Away while a worker puts the picked files together.
    plan: Option<Box<OptionsPlan>>,
    /// Index of the page that shows.
    page: usize,
    pictures: BTreeMap<PathBuf, Picture>,
    origin: Option<ModOrigin>,
    /// Height of the tallest page so far. The buttons stay where they are on the next one.
    height: f32,
    /// Why the picked options could not be used. Messages in the bar are behind the dialog.
    problem: Option<String>,
    /// Heading and options of every group with something picked.
    picked: Vec<(String, Vec<String>)>,
    /// Picked files that belong to no mod.
    left_out: Vec<String>,
}

/// An install with everything its question shows.
#[derive(Debug)]
pub(super) struct ReadyPlan {
    plan: InstallPlan,
    diffs: Vec<Option<ModUpdateDiff>>,
}

impl ReadyPlan {
    fn new(mut plan: InstallPlan, origin: Option<&ModOrigin>) -> Self {
        if let Some(origin) = origin {
            downloads::note_origin(&mut plan.payload, origin);
        }
        let diffs = match &plan.payload {
            PlannedPayload::Mods { mods, .. } => {
                mods.iter().map(install_diff::compute_update_diff).collect()
            }
            PlannedPayload::IdTable(_) => Vec::new(),
        };
        Self { plan, diffs }
    }
}

/// What the player sees after an archive has been read.
#[derive(Debug)]
pub(super) enum Ready {
    Question(Box<ReadyPlan>),
    Options(Box<OptionsPrompt>),
}

impl Ready {
    /// The slow part, for the worker that has read the archive.
    pub(super) fn new(
        prepared: Prepared,
        origin: Option<ModOrigin>,
        progress: &UnpackProgress,
    ) -> Self {
        match prepared {
            Prepared::Plan(plan) => Self::Question(Box::new(ReadyPlan::new(*plan, origin.as_ref()))),
            Prepared::Options(plan) => Self::Options(Box::new(OptionsPrompt {
                pictures: option_pictures::load(&plan, progress),
                page: plan.visible_steps().first().copied().unwrap_or(0),
                plan: Some(plan),
                origin,
                height: 0.0,
                problem: None,
                picked: Vec::new(),
                left_out: Vec::new(),
            })),
        }
    }
}

/// Where a click leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    To(usize),
    Continue,
    Cancel,
}

const fn rule(kind: GroupKind) -> &'static str {
    match kind {
        GroupKind::One => "Pick one",
        GroupKind::AtMostOne => "Pick one or none",
        GroupKind::AtLeastOne => "Pick at least one",
        GroupKind::Any => "Pick any you like",
        GroupKind::All => "All of these are installed",
    }
}

/// A few words about an option, and whether they are a warning.
const fn remark(kind: OptionKind) -> Option<(&'static str, bool)> {
    match kind {
        OptionKind::Optional => None,
        OptionKind::Recommended => Some(("Recommended", false)),
        OptionKind::Required => Some(("Always installed", false)),
        OptionKind::NotUsable => Some(("Not available with your mods and choices", false)),
        OptionKind::MayNotWork => Some(("May not work with your mods and choices", true)),
    }
}

fn small(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).size(12.0).color(color)
}

/// One option. The whole card is a click target. Returns what the player wants it to be.
fn option_card(
    ui: &mut Ui,
    p: &Palette,
    plan: &OptionsPlan,
    (s, g, o): (usize, usize, usize),
    pictures: &mut BTreeMap<PathBuf, Picture>,
) -> Option<bool> {
    let group = &plan.steps()[s].groups[g];
    let option = &group.options[o];
    let picked = plan.is_picked(s, g, o);
    let locked = plan.is_locked(s, g, o);
    let mut control: Option<Response> = None;
    let mut picture = None;
    let shown = option.image.as_ref().and_then(|path| pictures.get_mut(path));
    let card = theme::card_frame(p, picked, 10).inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().icon_width = 18.0;
        ui.spacing_mut().icon_spacing = 10.0;
        // In line with the name, which begins after the box.
        let left = (ui.spacing().icon_width + ui.spacing().icon_spacing) as i8;
        // A long remark goes below the name in a small window, not around the box.
        let below = Margin { left, ..Margin::ZERO };
        let narrow = ui.available_width() < 400.0;
        let remark = remark(plan.kind(s, g, o))
            .map(|(text, warning)| small(text, if warning { p.gold } else { p.text_muted }));
        let mut words = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!locked, |ui| {
                    theme::box_style(ui, p, picked);
                    let name = RichText::new(&option.name).semibold().color(p.text_primary);
                    control = Some(if group.kind == GroupKind::One {
                        ui.add(egui::RadioButton::new(picked, name))
                    } else {
                        ui.add(egui::Checkbox::new(&mut picked.clone(), name))
                    });
                });
                if let Some(remark) = remark.clone().filter(|_| !narrow) {
                    ui.label(remark);
                }
            });
            if let Some(remark) = remark.clone().filter(|_| narrow) {
                egui::Frame::new().inner_margin(below).show(ui, |ui| ui.label(remark));
            }
            if !option.description.is_empty() {
                egui::Frame::new().inner_margin(below).show(ui, |ui| {
                    ui.label(RichText::new(&option.description).size(12.5).color(p.text_secondary));
                });
            }
        };
        let Some(shown) = shown else {
            return words(ui);
        };
        let texture = shown.texture(ui.ctx());
        let mut show = |ui: &mut Ui, room: Vec2| {
            let image = egui::Image::new(&texture).max_size(room).corner_radius(6);
            picture = Some((ui.add(image).rect, texture.clone()));
        };
        if narrow {
            words(ui);
            let room = Vec2::new(PICTURE.x.min(ui.available_width()), PICTURE.y);
            egui::Frame::new()
                .inner_margin(Margin { left, top: 4, ..Margin::ZERO })
                .show(ui, |ui| show(ui, room));
        } else {
            // The picture on the right lets the options below stay in sight.
            let beside = PICTURE * 0.7;
            ui.horizontal_top(|ui| {
                let width = ui.available_width() - beside.x - 12.0;
                ui.vertical(|ui| {
                    ui.set_width(width);
                    words(ui);
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| show(ui, beside));
            });
        }
    });
    // On top of the text and the picture, so that all of the card can be clicked. It is no stop for
    // the Tab key, because the control in it is one.
    let area = ui.interact(card.response.rect, ui.scope_id().with(("option", s, g, o)), Sense::CLICK);
    if let Some((_, texture)) =
        picture.filter(|(rect, _)| area.hover_pos().is_some_and(|at| rect.contains(at)))
    {
        area.clone().on_hover_ui(|ui| {
            let room = (ui.ctx().content_rect().size() * 0.8).min(Vec2::new(640.0, 360.0));
            ui.add(egui::Image::new(&texture).max_size(room));
        });
    }
    let clicked = area.clicked() || control.is_some_and(|c| c.clicked());
    (clicked && !locked).then_some(!picked || group.kind == GroupKind::One)
}

/// What was picked, for the question before the install.
pub(super) fn render_picked(ui: &mut Ui, p: &Palette, prompt: Option<&OptionsPrompt>) {
    let Some(prompt) = prompt else {
        return;
    };
    for (group, options) in &prompt.picked {
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        ui.label(small(format!("{group}: {}", names(&options)), p.text_secondary));
    }
    if !prompt.left_out.is_empty() {
        let text = format!(
            "{} not in a mod folder, so FableExt would not see them. Left out.",
            count(prompt.left_out.len(), "picked file is", "picked files are")
        );
        let shown: Vec<&str> = prompt.left_out.iter().take(20).map(String::as_str).collect();
        ui.label(small(text, p.gold)).on_hover_text(shown.join("\n"));
    }
}

impl OptionsPrompt {
    /// Draws the page and returns what the player asked for.
    fn show(&mut self, ctx: &egui::Context, p: &Palette) -> Option<Move> {
        let plan = self.plan.as_mut()?;
        let pages = plan.visible_steps();
        // Picking something else can take away a later page, never this one.
        let at = pages.iter().position(|s| *s == self.page).unwrap_or(0);
        let step_index = pages.get(at).copied();
        let mut pick = None;
        let mut go = None;
        theme::dialog("Pick your options", 540.0).show(ctx, |ui| {
            // Each page remembers how far it is scrolled.
            ui.push_id(self.page, |ui| {
                theme::dialog_body(ui, |ui| {
                    let room = ui.clip_rect().height();
                    ui.set_min_height(self.height.min(room));
                    let top = ui.cursor().top();
                    ui.horizontal_wrapped(|ui| {
                        if !plan.name().is_empty() {
                            let name = RichText::new(plan.name()).size(16.0).semibold();
                            ui.label(name.color(p.text_primary));
                        }
                        let step = step_index.map_or("", |s| plan.steps()[s].name.as_str());
                        let place = match (pages.len() > 1, step) {
                            (true, "") => format!("Page {} of {}", at + 1, pages.len()),
                            (true, step) => format!("Page {} of {}: {step}", at + 1, pages.len()),
                            (false, step) => step.to_owned(),
                        };
                        if !place.is_empty() {
                            ui.label(small(place, p.text_muted));
                        }
                    });
                    if plan.remembers_choices() && at == 0 {
                        ui.label(small("Your choices from last time are filled in.", p.text_secondary));
                    }
                    let Some(s) = step_index else {
                        ui.label("There is nothing to pick with your mods.");
                        return;
                    };
                    let step = &plan.steps()[s];
                    for (g, group) in step.groups.iter().enumerate() {
                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
                            let name = RichText::new(&group.name).size(14.0).semibold();
                            ui.label(name.color(p.text_primary));
                            let color =
                                if plan.is_unanswered(s, g) { p.gold } else { p.text_muted };
                            ui.label(small(rule(group.kind), color));
                        });
                        for o in 0..group.options.len() {
                            if let Some(on) = option_card(ui, p, plan, (s, g, o), &mut self.pictures) {
                                pick = Some((s, g, o, on));
                            }
                        }
                    }
                    self.height = self.height.max(ui.cursor().top() - top);
                });
            });
            theme::dialog_footer(ui, |ui| {
                if let Some(problem) = &self.problem {
                    ui.colored_label(p.coral, problem);
                }
                let open = step_index.and_then(|s| {
                    let groups = &plan.steps()[s].groups;
                    let g = (0..groups.len()).find(|g| plan.is_unanswered(s, *g))?;
                    Some(format!("Pick at least one under \"{}\".", groups[g].name))
                });
                ui.horizontal_wrapped(|ui| {
                    let next = pages.get(at + 1);
                    let label = if next.is_some() { "Next" } else { "Continue" };
                    let hint = open.as_deref().unwrap_or_default();
                    if theme::primary_button(ui, p, None, label, open.is_none(), hint).clicked() {
                        go = Some(next.map_or(Move::Continue, |s| Move::To(*s)));
                    }
                    if at > 0 && ui.button("Back").clicked() {
                        go = Some(Move::To(pages[at - 1]));
                    }
                    if ui.button("Cancel").clicked() {
                        go = Some(Move::Cancel);
                    }
                    // Beside the buttons, so that they do not move when it comes and goes.
                    if let Some(open) = &open {
                        ui.colored_label(p.gold, "Pick an option first.").on_hover_text(open);
                    }
                });
            });
        });
        if let Some((s, g, o, on)) = pick {
            plan.pick(s, g, o, on);
            self.problem = None;
            ctx.request_repaint();
        }
        go
    }
}

impl ModsApp {
    /// Shows what a worker has got ready: the options of a mod, or the question to install it.
    pub(super) fn show_ready(&mut self, ready: Ready) {
        match ready {
            Ready::Options(prompt) => self.install_options = Some(*prompt),
            Ready::Question(ready) => {
                self.active_install_diffs = ready.diffs;
                self.source_links.begin_install(&ready.plan.payload);
                self.active_install_plan = Some(ready.plan);
            }
        }
    }

    pub(super) fn cancel_install_options(&mut self) {
        // Dropping the options deletes the unpacked files.
        self.release_library_files();
        self.install_options = None;
        self.advance_install_queue();
    }

    /// Back from the question to the options, with everything still picked.
    pub(super) fn change_install_options(&mut self) {
        self.release_library_files();
        self.active_install_plan = None;
        self.active_install_diffs.clear();
    }

    pub(super) fn render_install_options(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.active_install_plan.is_some() || self.is_changing_library() {
            return;
        }
        let Some(prompt) = &mut self.install_options else {
            return;
        };
        match prompt.show(ctx, p) {
            Some(Move::To(page)) => {
                prompt.page = page;
                ctx.request_repaint();
            }
            Some(Move::Continue) => self.use_picked_options(),
            Some(Move::Cancel) => self.cancel_install_options(),
            None => {}
        }
    }

    /// Puts the picked files together and asks whether to install them.
    fn use_picked_options(&mut self) {
        let Some(prompt) = &mut self.install_options else {
            return;
        };
        let Some(options) = prompt.plan.take() else {
            return;
        };
        prompt.problem = None;
        let origin = prompt.origin.clone();
        let mods_dir = self.mods_dir.clone();
        self.unpack_in_library("Getting your options ready…".to_owned(), move |progress| {
            let ready = options.plan(progress).map(|(plan, left_out)| {
                (Box::new(ReadyPlan::new(plan, origin.as_ref())), left_out)
            });
            let picked = options
                .chosen()
                .groups
                .into_iter()
                .filter(|g| !g.options.is_empty())
                .map(|g| (g.group, g.options))
                .collect();
            Box::new(move |app| {
                // Gone when another folder was opened meanwhile.
                let Some(prompt) = app.install_options.as_mut().filter(|_| app.mods_dir == mods_dir)
                else {
                    return;
                };
                prompt.plan = Some(options);
                match ready {
                    Ok((ready, left_out)) => {
                        prompt.picked = picked;
                        prompt.left_out = left_out;
                        app.show_ready(Ready::Question(ready));
                    }
                    Err(InstallError::Cancelled) => {}
                    Err(err) => prompt.problem = Some(err.to_string()),
                }
            })
        });
    }
}

#[cfg(test)]
#[path = "install_options_tests.rs"]
mod tests;
