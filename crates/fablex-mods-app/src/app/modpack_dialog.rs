//! The preview of a friend's modpack, or of a backup of the player's own setup. Nothing changes before the player confirms, and the setup in
//! use stays as it is until they apply the new loadout.

use crate::theme::Weight as _;
use fablex_install::{commit_modpack, AddedModpack, ModpackPlan, PackMod, PackModState};
use fablex_scene::Diagnostic;

use super::install_modals::list_problems;
use super::*;
use crate::source_links_ui::LinkAction;
use crate::wording::{count, names};

/// A modpack waiting for the player's decision.
#[derive(Debug)]
pub(super) struct ModpackPrompt {
    plan: ModpackPlan,
    /// Whether the pack's versions replace the installed ones.
    replace: bool,
}

impl ModpackPrompt {
    pub(super) const fn new(plan: ModpackPlan) -> Self {
        Self { plan, replace: false }
    }

    /// Mods that go into the library.
    fn incoming(&self) -> impl Iterator<Item = &PackMod> {
        self.plan
            .in_state(|state| *state == PackModState::New || (self.replace && can_replace(state)))
    }

    fn problems(&self) -> &[Diagnostic] {
        if self.replace {
            &self.plan.problems_when_replacing
        } else {
            &self.plan.problems
        }
    }
}

const fn can_replace(state: &PackModState) -> bool {
    matches!(state, PackModState::OtherVersion { can_replace: true, .. })
}

/// A part of the preview that can be folded. Not drawn when there is nothing in it.
fn section(ui: &mut Ui, title: &str, many: usize, open: bool, content: impl FnOnce(&mut Ui)) {
    if many > 0 {
        egui::CollapsingHeader::new(RichText::new(format!("{title} ({many})")).semibold())
            .id_salt(("modpack", title))
            .default_open(open)
            .show(ui, content);
    }
}

fn name_and_version(ui: &mut Ui, p: &Palette, item: &PackMod) {
    ui.label(&item.name).on_hover_text(&item.mod_id);
    ui.label(RichText::new(format!("v{}", item.version)).size(12.0).color(p.text_muted));
}

fn note(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(p.text_secondary));
}

/// "Link" button. The full address is in its tooltip and in the question that follows a click.
fn link_button(ui: &mut Ui, item: &PackMod) -> Option<LinkAction> {
    let url = item.link.as_ref()?;
    ui.button("Open link…")
        .on_hover_text(format!("{}: {url}", item.name))
        .clicked()
        .then(|| LinkAction::Open(url.clone()))
}

/// "200 mods: 150 to install, 50 to get yourself".
fn summary(plan: &ModpackPlan) -> String {
    let parts = [
        (plan.in_state(|s| *s == PackModState::New).count(), "to install"),
        (plan.in_state(|s| *s == PackModState::Missing).count(), "to get yourself"),
        (
            plan.in_state(|s| matches!(s, PackModState::OtherVersion { .. })).count(),
            "in another version",
        ),
        (plan.in_state(|s| *s == PackModState::Same).count(), "you already have"),
    ];
    let parts: Vec<String> =
        parts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    let all = count(plan.mods.len(), "mod", "mods");
    if parts.is_empty() { all } else { format!("{all}: {}", parts.join(", ")) }
}

/// What the file is called in the preview.
const fn noun(plan: &ModpackPlan) -> &'static str {
    if plan.is_backup() { "backup" } else { "pack" }
}

/// What else the loadout of the pack brings, as one sentence each.
fn setup_lines(plan: &ModpackPlan, own_mods: usize) -> Vec<String> {
    let what = noun(plan);
    let loadout = plan.loadout();
    let mut lines = Vec::new();
    if !loadout.off.is_empty() {
        let off = loadout.off.len();
        lines.push(format!("{} of the {what} switched off", count(off, "mod", "mods")));
    }
    if !loadout.load_order.is_empty() {
        lines.push(format!("The {what}'s load order"));
    }
    if !loadout.configs.is_empty() {
        let many = loadout.configs.len();
        lines.push(format!("The {what}'s settings for {}", count(many, "mod", "mods")));
    }
    if own_mods > 0 {
        lines.push(format!(
            "{} you have that {} not in the {what}: switched off",
            count(own_mods, "mod", "mods"),
            if own_mods == 1 { "is" } else { "are" }
        ));
    }
    lines
}

/// What was refused, so that nothing is missing without a word.
fn left_out(plan: &ModpackPlan) -> Option<String> {
    let mut parts = Vec::new();
    if !plan.dropped_links.is_empty() {
        parts.push(count(plan.dropped_links.len(), "unsafe link", "unsafe links"));
    }
    if plan.dropped_settings > 0 {
        parts.push(format!(
            "damaged settings of {}",
            count(plan.dropped_settings, "mod", "mods")
        ));
    }
    if plan.damaged_loadouts > 0 {
        parts.push(count(plan.damaged_loadouts, "damaged loadout", "damaged loadouts"));
    }
    (!parts.is_empty()).then(|| format!("Left out: {}.", parts.join(" and ")))
}

/// Said next to the button, because nobody has to scroll to reach it.
fn program_warnings(prompt: &ModpackPrompt) -> Option<String> {
    let native: Vec<&str> =
        prompt.incoming().filter(|m| m.has_native_files).map(|m| m.name.as_str()).collect();
    if !native.is_empty() {
        return Some(format!(
            "Runs its own program code: {}. It can do anything on your PC that the game can. Go on only if you trust the author.",
            names(&native)
        ));
    }
    let idle: Vec<&str> = prompt
        .incoming()
        .filter(|m| !m.program_files.is_empty())
        .map(|m| m.name.as_str())
        .collect();
    (!idle.is_empty()).then(|| {
        format!(
            "Has program files that FableExt does not normally load: {}. They can still do harm if something starts them. Go on only if you trust the author.",
            names(&idle)
        )
    })
}

impl ModsApp {
    pub(super) fn cancel_modpack(&mut self) {
        // Dropping the plan deletes its unpacked files.
        self.release_library_files();
        self.modpack = None;
        self.advance_install_queue();
    }

    pub(super) fn render_modpack_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        // The question about a link takes its place.
        if self.source_links.dialog_open() {
            return;
        }
        let Some(mut prompt) = self.modpack.take() else {
            return;
        };
        let (mut confirm, mut cancel, mut link) = (false, false, None);
        let known = self.mod_names();
        let name = |id: &str| {
            let in_pack = prompt.plan.mods.iter().find(|m| m.mod_id == id);
            in_pack.map_or_else(|| known.of(id).to_owned(), |m| m.name.clone())
        };
        let own_mods = self.report.as_ref().map_or(0, |report| {
            let theirs: BTreeSet<&str> =
                prompt.plan.mods.iter().map(|m| m.mod_id.as_str()).collect();
            report.mods.iter().filter(|m| !theirs.contains(m.mod_id.as_str())).count()
        });
        let mut replace = prompt.replace;

        let what = noun(&prompt.plan);
        let title = if prompt.plan.is_backup() {
            "Restore this backup?"
        } else {
            "Open this modpack?"
        };
        theme::dialog(title, 500.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                let plan = &prompt.plan;
                ui.label(RichText::new(&plan.name).size(16.0).semibold().color(p.text_primary));
                note(ui, p, &summary(plan));
                let file = plan.source_path().file_name().unwrap_or_default().to_string_lossy();
                ui.label(RichText::new(format!("From: {file}")).size(12.0).color(p.text_muted))
                    .on_hover_text(plan.source_path().display().to_string());
                ui.add_space(4.0);

                let missing: Vec<&PackMod> =
                    plan.in_state(|s| *s == PackModState::Missing).collect();
                section(ui, &format!("Not in the {what}"), missing.len(), true, |ui| {
                    let links = missing.iter().any(|m| m.link.is_some());
                    note(ui, p, if plan.is_backup() {
                        "Get these yourself. The backup does not hold them."
                    } else if links {
                        "Get these yourself. The links come from the pack's author, and nobody has checked them."
                    } else {
                        "Get these yourself. The pack has no links to them."
                    });
                    for item in &missing {
                        ui.horizontal_wrapped(|ui| {
                            name_and_version(ui, p, item);
                            link = link_button(ui, item).or(link.take());
                        });
                    }
                });

                let others: Vec<&PackMod> = plan
                    .in_state(|s| matches!(s, PackModState::OtherVersion { .. }))
                    .collect();
                let replaceable = others.iter().filter(|m| can_replace(&m.state)).count();
                section(ui, "You have another version", others.len(), true, |ui| {
                    if replaceable > 0 {
                        let label = if replaceable == others.len() {
                            format!("Replace mine with the versions in the {what}")
                        } else {
                            format!("Replace {replaceable} of mine with the versions in the {what}")
                        };
                        theme::checkbox(ui, p, &mut replace, label);
                    }
                    for item in &others {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(&item.name).on_hover_text(&item.mod_id);
                            let yours = match &item.state {
                                PackModState::OtherVersion { installed: Some(v), .. } => {
                                    format!("yours v{v}")
                                }
                                _ => "yours can't be read".to_owned(),
                            };
                            note(ui, p, &format!("{yours}, the {what}'s v{}", item.version));
                            if !can_replace(&item.state) {
                                note(ui, p, "· yours stays");
                                link = link_button(ui, item).or(link.take());
                            }
                        });
                    }
                });

                let new: Vec<&PackMod> = plan.in_state(|s| *s == PackModState::New).collect();
                section(ui, "Will be installed", new.len(), true, |ui| {
                    note(ui, p, "They come in switched off.");
                    for item in &new {
                        ui.horizontal_wrapped(|ui| name_and_version(ui, p, item));
                        render_program_files(ui, p, &item.program_files);
                    }
                });

                let same: Vec<&PackMod> = plan.in_state(|s| *s == PackModState::Same).collect();
                section(ui, "You already have", same.len(), false, |ui| {
                    for item in &same {
                        ui.horizontal_wrapped(|ui| name_and_version(ui, p, item));
                    }
                });

                let setup = setup_lines(plan, own_mods);
                if !setup.is_empty() {
                    ui.add_space(4.0);
                    theme::stressed(ui, "When you apply the loadout");
                    for line in setup {
                        ui.label(format!("• {line}"));
                    }
                }
                if plan.saved_loadouts() > 0 {
                    let many = count(plan.saved_loadouts(), "saved loadout", "saved loadouts");
                    ui.add_space(4.0);
                    ui.label(format!("Also brings back {many}. Yours stay."));
                }
                if let Some(text) = left_out(plan) {
                    ui.add_space(4.0);
                    ui.colored_label(p.gold, text);
                }
                let problems = prompt.problems();
                if !problems.is_empty() {
                    ui.add_space(4.0);
                    let found = count(problems.len(), "problem", "problems");
                    ui.colored_label(p.gold, format!("{found} with this setup:"));
                    list_problems(ui, problems, &name);
                }
            });
            theme::dialog_footer(ui, |ui| {
                if let Some(text) = program_warnings(&prompt) {
                    ui.colored_label(p.gold, text);
                }
                note(ui, p, if replace {
                    "Replaced versions go to the Recycle Bin. Switches, order and settings change only when you apply the loadout."
                } else {
                    "Your setup stays as it is until you apply the new loadout."
                });
                ui.horizontal(|ui| {
                    let label = match prompt.incoming().count() {
                        0 => "Add loadout".to_owned(),
                        n => format!("Install {} and add loadout", count(n, "mod", "mods")),
                    };
                    confirm = theme::primary_button(ui, p, None, &label, true, "").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        });

        prompt.replace = replace;
        self.modpack = Some(prompt);
        if let Some(action) = link {
            self.apply_loadout_link_action(ctx, action);
        } else if cancel {
            self.cancel_modpack();
        } else if confirm {
            self.add_modpack();
        }
    }

    /// Installs the mods of the pack and saves its loadout, then shows what the loadout changes.
    fn add_modpack(&mut self) {
        let (Some(prompt), Some(mods_dir)) = (self.modpack.take(), self.mods_dir.clone()) else {
            return;
        };
        let read = self.library_reader();
        self.write_library(format!("Adding {}…", prompt.plan.name), move || {
            let ModpackPrompt { mut plan, replace } = prompt;
            let what = if plan.is_backup() { "backup" } else { "modpack" };
            let dropped = std::mem::take(&mut plan.dropped_links);
            let added = commit_modpack(plan, replace, CommitOptions::default());
            if let Ok(added) = &added {
                let text = match added.installed.len() {
                    0 => format!("Added the {what} loadout '{}'", added.loadout.name),
                    n => format!(
                        "Added the {what} '{}' with {}",
                        added.loadout.name,
                        count(n, "mod", "mods")
                    ),
                };
                history::record_event(&mods_dir, HistoryKind::Install, text);
            }
            let read = read();
            Box::new(move |app| {
                app.show_changed_library(read);
                match added {
                    Ok(added) => {
                        app.source_links.note_import(&added.loadout.name, dropped);
                        app.show_added_modpack(&mods_dir, &added);
                    }
                    Err(err) => app.push_toast(true, err.to_string(), None),
                }
                app.advance_install_queue();
            })
        });
    }

    fn show_added_modpack(&mut self, mods_dir: &Path, added: &AddedModpack) {
        let name = &added.loadout.name;
        let mut text = match &added.renamed_from {
            Some(taken) => format!(
                "You already have a loadout named '{taken}', so this one was saved as '{name}'."
            ),
            None => format!("Added loadout '{name}'."),
        };
        let new = added.installed.iter().filter(|m| m.replaced_version.is_none()).count();
        if new > 0 {
            text += &format!(" {} installed, off for now.", count(new, "mod", "mods"));
        }
        text += " Check what changes, then apply it.";
        let warnings: Vec<&str> =
            added.installed.iter().filter_map(|m| m.warning.as_deref()).collect();
        for warning in &warnings {
            text += &format!(" {warning}");
        }
        self.kept_copies.rescan();
        self.navigate_to_page(ActivePage::Loadouts);
        self.library_edited();
        self.loadouts = fablex_install::list_loadouts(mods_dir);
        self.preview_loadout(mods_dir, &added.loadout);
        self.push_toast(!warnings.is_empty(), text, None);
    }

    /// Shows what applying `loadout` would change, on the Loadouts page.
    pub(crate) fn preview_loadout(&mut self, mods_dir: &Path, loadout: &Loadout) {
        let installed: Vec<String> = self
            .report
            .iter()
            .flat_map(|r| &r.mods)
            .map(|m| m.mod_id.clone())
            .collect();
        self.loadout_preview = Some(preview_loadout(mods_dir, loadout, &installed));
        self.scroll_to_preview = true;
    }
}
