//! Links to where a mod came from: the field in the install dialog, the card in the inspector,
//! the list of missing mods in a loadout preview, and the dialogs for sharing and opening.
//!
//! An address is always shown in full. It is only ever opened by [`ModsApp::render_open_link_modal`],
//! after the player confirms it there. Nothing here contacts an address.

use std::collections::BTreeMap;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Margin, RichText, ScrollArea, Ui};
use fablex_install::{
    encode_loadout_code, links_to_share, set_source_url, DroppedLink, Loadout, LoadoutPreview,
    ModListEntry, PlannedPayload, SourceUrl, SourceUrlError,
};

use crate::app::ModsApp;
use crate::theme::{self, Palette};

/// Rows drawn for missing mods, so a hostile share code cannot freeze the page.
const MISSING_MODS_SHOWN: usize = 200;
const DROPPED_LINKS_SHOWN: usize = 5;

/// Who chose an address, said wherever it can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkOrigin {
    /// Typed by the player for an installed mod.
    Player,
    /// Part of a loadout, which may be somebody else's.
    Loadout,
}

impl LinkOrigin {
    const fn text(self) -> &'static str {
        match self {
            Self::Player => "This is the address saved with your installed mod. This app hasn't checked the site.",
            Self::Loadout => "This address came from the author of the share code or loadout. It hasn't been checked. Only open it if you trust the site.",
        }
    }
}

/// The confirmation shown before an address is opened.
#[derive(Debug)]
struct OpenPrompt {
    url: SourceUrl,
    origin: LinkOrigin,
    copied: bool,
    /// Why opening failed. Toasts are hidden behind dialogs.
    error: Option<String>,
}

/// A loadout with links waiting for the player to decide what goes into its share code.
#[derive(Debug)]
struct ShareDialog {
    loadout: Loadout,
    include_links: bool,
}

/// The link being typed in the inspector.
#[derive(Debug)]
struct LinkEdit {
    mod_id: String,
    text: String,
}

/// What the player asked for in a list or card of links.
#[derive(Debug)]
pub(crate) enum LinkAction {
    /// Ask before opening the address.
    Open(SourceUrl),
    /// Put the address on the clipboard.
    Copy(SourceUrl),
    /// Store (or clear) the link of the inspected mod.
    Save(Option<SourceUrl>),
}

/// State of everything about links.
#[derive(Debug)]
pub(crate) struct SourceLinksState {
    prompt: Option<OpenPrompt>,
    share: Option<ShareDialog>,
    edit: Option<LinkEdit>,
    /// Typed links of the open install dialog, one per mod in the plan.
    install_fields: Vec<String>,
    /// Links left out of the last imported code, with the loadout's name.
    import_note: Option<(String, Vec<DroppedLink>)>,
    /// Whether an exported modpack carries links.
    pub(crate) include_in_pack: bool,
}

impl Default for SourceLinksState {
    fn default() -> Self {
        Self {
            prompt: None,
            share: None,
            edit: None,
            install_fields: Vec::new(),
            import_note: None,
            include_in_pack: true,
        }
    }
}

/// Reads an optional link field: empty means no link.
fn parse_field(text: &str) -> Result<Option<SourceUrl>, SourceUrlError> {
    match text.trim() {
        "" => Ok(None),
        trimmed => SourceUrl::parse(trimmed).map(Some),
    }
}

fn plural_links(n: usize) -> String {
    format!("{n} {}", if n == 1 { "link" } else { "links" })
}

fn small(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).size(12.0).color(color)
}

/// The full address as plain text, wrapped rather than shortened, with the host standing out.
fn address_label(ui: &mut Ui, p: &Palette, url: &SourceUrl) {
    let (scheme, host, tail) = url.parts();
    let mut job = LayoutJob::default();
    for (part, size, color) in [
        (scheme, 12.0, p.text_secondary),
        (host, 13.5, p.text_primary),
        (tail, 12.0, p.text_secondary),
    ] {
        job.append(
            part,
            0.0,
            TextFormat::simple(FontId::proportional(size), color),
        );
    }
    job.wrap.break_anywhere = true;
    ui.add(egui::Label::new(job).wrap());
}

/// Height for a list inside a dialog. Low windows get less, so the buttons stay in view.
fn list_height(ui: &Ui, most: f32) -> f32 {
    (ui.ctx().content_rect().height() - 320.0).clamp(80.0, most)
}

/// One optional link field. Returns `false` while it holds something that is not a usable address.
fn link_field(ui: &mut Ui, p: &Palette, label: &str, text: &mut String) -> bool {
    let lbl = ui.label(small(label, p.text_secondary));
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(f32::INFINITY)
            .hint_text("https://…"),
    )
    .labelled_by(lbl.id);
    match parse_field(text) {
        Ok(_) => true,
        Err(err) => {
            ui.label(small(
                format!("This link can't be saved: {err}. Fix it or leave the field empty."),
                p.coral,
            ));
            false
        }
    }
}

impl SourceLinksState {
    pub(crate) const fn dialog_open(&self) -> bool {
        self.prompt.is_some() || self.share.is_some()
    }

    /// Closes the open dialog. Nothing is opened or copied.
    pub(crate) fn close_dialog(&mut self) {
        if self.prompt.take().is_none() {
            self.share = None;
        }
    }

    /// Fills the install dialog's fields with the links the plan would keep.
    pub(crate) fn begin_install(&mut self, payload: &PlannedPayload) {
        self.install_fields = match payload {
            PlannedPayload::Mods { mods, .. } => mods
                .iter()
                .map(|m| m.source_url.as_ref().map_or_else(String::new, ToString::to_string))
                .collect(),
            PlannedPayload::IdTable(_) => Vec::new(),
        };
    }

    /// Link field of the `idx`th mod in the install dialog. Returns `false` while it is unusable.
    pub(crate) fn install_field(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        idx: usize,
        mod_name: &str,
    ) -> bool {
        self.install_fields.get_mut(idx).is_none_or(|text| {
            let label = format!("Link to where you got {mod_name} (optional)");
            link_field(ui, p, &label, text)
        })
    }

    /// Copies the typed links into the plan that is about to be installed.
    pub(crate) fn finish_install(&mut self, payload: &mut PlannedPayload) {
        let fields = std::mem::take(&mut self.install_fields);
        if let PlannedPayload::Mods { mods, .. } = payload {
            for (item, text) in mods.iter_mut().zip(fields) {
                if let Ok(url) = parse_field(&text) {
                    item.source_url = url;
                }
            }
        }
    }

    /// Remembers what was left out of an imported code. Returns a sentence for the toast.
    pub(crate) fn note_import(&mut self, name: &str, dropped: Vec<DroppedLink>) -> String {
        let sentence = if dropped.is_empty() {
            String::new()
        } else {
            format!(" {} left out.", plural_links(dropped.len()))
        };
        self.import_note = Some((name.to_owned(), dropped));
        sentence
    }

    /// Mods of a previewed loadout that are not installed, with their links.
    pub(crate) fn render_missing_mods(
        &self,
        ui: &mut Ui,
        p: &Palette,
        preview: &LoadoutPreview,
    ) -> Option<LinkAction> {
        let mut action = None;
        let missing = &preview.missing_mods;
        if !missing.is_empty() {
            ui.add_space(4.0);
            ui.colored_label(p.coral, format!("Mods you don't have ({})", missing.len()));
            if missing.iter().any(|id| preview.source_links.contains_key(id)) {
                ui.label(small(
                    "The links came from the author of the share code or loadout. They haven't been checked.",
                    p.gold,
                ));
            }
            for mod_id in missing.iter().take(MISSING_MODS_SHOWN) {
                ui.add_space(4.0);
                let version = preview.pinned_versions.get(mod_id);
                ui.label(
                    RichText::new(version.map_or_else(
                        || mod_id.clone(),
                        |v| format!("{mod_id} (v{v})"),
                    ))
                    .strong()
                    .color(p.text_primary),
                );
                let Some(url) = preview.source_links.get(mod_id) else {
                    continue;
                };
                address_label(ui, p, url);
                ui.horizontal_wrapped(|ui| {
                    if ui.button(format!("Open link for {mod_id}…")).clicked() {
                        action = Some(LinkAction::Open(url.clone()));
                    }
                    if ui.button(format!("Copy link for {mod_id}")).clicked() {
                        action = Some(LinkAction::Copy(url.clone()));
                    }
                });
            }
            if missing.len() > MISSING_MODS_SHOWN {
                ui.label(small(
                    format!("…and {} more", missing.len() - MISSING_MODS_SHOWN),
                    p.text_secondary,
                ));
            }
        }
        if let Some((_, dropped)) = self
            .import_note
            .as_ref()
            .filter(|(name, dropped)| *name == preview.name && !dropped.is_empty())
        {
            ui.add_space(4.0);
            ui.colored_label(
                p.gold,
                format!("{} in the code left out", plural_links(dropped.len())),
            );
            for link in dropped.iter().take(DROPPED_LINKS_SHOWN) {
                let text = match &link.mod_id {
                    Some(mod_id) => format!("Link for {mod_id}: {}", link.reason),
                    None => format!("A link: {}", link.reason),
                };
                ui.label(small(text, p.text_secondary));
            }
            if dropped.len() > DROPPED_LINKS_SHOWN {
                ui.label(small(
                    format!("…and {} more", dropped.len() - DROPPED_LINKS_SHOWN),
                    p.text_secondary,
                ));
            }
        }
        action
    }

    /// The inspector card for the link of `entry`. Mods without an install record have none.
    pub(crate) fn render_inspector_card(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        entry: &ModListEntry,
    ) -> Option<LinkAction> {
        let marker = entry.install_marker.as_ref()?;
        let current = marker.source_url.as_ref();
        if self.edit.as_ref().is_some_and(|e| e.mod_id != entry.mod_id) {
            self.edit = None;
        }
        let mut action = None;
        ui.add_space(8.0);
        theme::card_frame(p, false, 11)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(edit) = &mut self.edit {
                    let label = "Link to where you got this mod (optional)";
                    let valid = link_field(ui, p, label, &mut edit.text);
                    let mut close = false;
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(valid, egui::Button::new("Save link"))
                            .clicked()
                        {
                            action = parse_field(&edit.text).ok().map(LinkAction::Save);
                            close = true;
                        }
                        if current.is_some() && ui.button("Remove link").clicked() {
                            action = Some(LinkAction::Save(None));
                            close = true;
                        }
                        close |= ui.button("Cancel link edit").clicked();
                    });
                    if close {
                        self.edit = None;
                    }
                    return;
                }
                ui.label(small("Where you got this mod", p.text_secondary).strong());
                if let Some(url) = current {
                    address_label(ui, p, url);
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(url) = current {
                        if ui.button("Open link…").clicked() {
                            action = Some(LinkAction::Open(url.clone()));
                        }
                        if ui.button("Copy link").clicked() {
                            action = Some(LinkAction::Copy(url.clone()));
                        }
                    }
                    let label = if current.is_some() {
                        "Edit link"
                    } else {
                        "Add link"
                    };
                    if ui.button(label).clicked() {
                        self.edit = Some(LinkEdit {
                            mod_id: entry.mod_id.clone(),
                            text: current.map_or_else(String::new, ToString::to_string),
                        });
                    }
                });
            });
        action
    }
}

impl ModsApp {
    /// Carries out what was clicked in the inspector card of `entry`.
    pub(crate) fn apply_inspector_link_action(
        &mut self,
        ctx: &egui::Context,
        entry: &ModListEntry,
        action: LinkAction,
    ) {
        match action {
            LinkAction::Save(url) => {
                let saved = if url.is_some() {
                    "Saved the link."
                } else {
                    "Removed the link."
                };
                match set_source_url(&entry.path, url.clone()) {
                    Ok(()) => {
                        self.push_toast(false, saved.to_owned(), None);
                        self.refresh_mod_link(&entry.mod_id, url);
                    }
                    Err(err) => {
                        self.push_toast(true, format!("Could not save the link: {err}"), None);
                        self.refresh_all();
                    }
                }
            }
            other => self.open_or_copy_link(ctx, other, LinkOrigin::Player),
        }
    }

    /// Carries out what was clicked in the list of missing mods.
    pub(crate) fn apply_loadout_link_action(&mut self, ctx: &egui::Context, action: LinkAction) {
        self.open_or_copy_link(ctx, action, LinkOrigin::Loadout);
    }

    fn open_or_copy_link(&mut self, ctx: &egui::Context, action: LinkAction, origin: LinkOrigin) {
        match action {
            LinkAction::Open(url) => {
                self.source_links.prompt = Some(OpenPrompt {
                    url,
                    origin,
                    copied: false,
                    error: None,
                });
            }
            LinkAction::Copy(url) => {
                ctx.copy_text(url.to_string());
                self.push_toast(false, "Copied the link.".to_owned(), None);
            }
            LinkAction::Save(_) => {}
        }
    }

    /// Copies a share code for `loadout`, first asking about its links if it has any.
    pub(crate) fn share_loadout(&mut self, ctx: &egui::Context, mut loadout: Loadout) {
        loadout.source_links = match &self.mods_dir {
            Some(mods_dir) => links_to_share(mods_dir, &loadout),
            None => BTreeMap::new(),
        };
        if loadout.source_links.is_empty() {
            self.copy_share_code(ctx, &loadout);
        } else {
            self.source_links.share = Some(ShareDialog {
                loadout,
                include_links: true,
            });
        }
    }

    fn copy_share_code(&mut self, ctx: &egui::Context, loadout: &Loadout) {
        match encode_loadout_code(loadout) {
            Ok(code) => {
                ctx.copy_text(code.clone());
                self.last_share_code = code;
                let links = match loadout.source_links.len() {
                    0 => String::new(),
                    n => format!(" with {}", plural_links(n)),
                };
                self.push_toast(
                    false,
                    format!(
                        "Share code for '{}'{links} copied.",
                        loadout.name
                    ),
                    None,
                );
            }
            Err(err) => self.push_toast(true, err.to_string(), None),
        }
    }

    /// Shows which links a share code would carry before it is copied.
    pub(crate) fn render_share_links_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(dialog) = &mut self.source_links.share else {
            return;
        };
        let mut do_copy = false;
        let mut do_cancel = false;
        egui::Window::new("Share this loadout?")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_width(480.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    let links = &dialog.loadout.source_links;
                    ui.label(format!(
                        "The share code for '{}' can tell others where to get these mods. Anyone with the code can read the links, so leave them out if one is private.",
                        dialog.loadout.name
                    ));
                    ui.add_space(6.0);
                    ScrollArea::vertical()
                        .id_salt("share_links_list")
                        .max_height(list_height(ui, 240.0))
                        .show(ui, |ui| {
                            for (mod_id, url) in links {
                                ui.label(RichText::new(mod_id).strong().color(p.text_primary));
                                address_label(ui, p, url);
                                ui.add_space(4.0);
                            }
                        });
                    theme::checkbox(
                        ui,
                        p,
                        &mut dialog.include_links,
                        format!("Include {}", plural_links(links.len())),
                    );
                });
                theme::dialog_footer(ui, |ui| {
                    ui.horizontal(|ui| {
                        let label = if dialog.include_links {
                            "Copy code with links"
                        } else {
                            "Copy code without links"
                        };
                        do_copy = theme::primary_button(ui, p, None, label, true, "").clicked();
                        do_cancel = ui.button("Cancel sharing").clicked();
                    });
                });
            });
        if do_copy {
            if let Some(mut dialog) = self.source_links.share.take() {
                if !dialog.include_links {
                    dialog.loadout.source_links.clear();
                }
                self.copy_share_code(ctx, &dialog.loadout);
            }
        } else if do_cancel {
            self.source_links.share = None;
        }
    }

    /// Asks before opening an address, and opens it only when the player confirms.
    pub(crate) fn render_open_link_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(prompt) = &mut self.source_links.prompt else {
            return;
        };
        let mut do_open = false;
        let mut do_cancel = false;
        egui::Window::new("Open this address in your browser?")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .default_width(480.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                theme::dialog_body(ui, |ui| {
                    ui.label(
                        RichText::new(format!("Site: {}", prompt.url.host()))
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ScrollArea::vertical()
                        .id_salt("open_link_address")
                        .max_height(list_height(ui, 180.0))
                        .show(ui, |ui| address_label(ui, p, &prompt.url));
                });
                theme::dialog_footer(ui, |ui| {
                    ui.colored_label(p.gold, prompt.origin.text());
                    if prompt.copied {
                        ui.label(small("Address copied.", p.text_secondary));
                    }
                    if let Some(error) = &prompt.error {
                        ui.colored_label(p.coral, error);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        do_open = ui.button("Open in browser").clicked();
                        if ui.button("Copy address").clicked() {
                            ui.ctx().copy_text(prompt.url.to_string());
                            prompt.copied = true;
                        }
                        do_cancel = ui.button("Don't open").clicked();
                    });
                });
            });
        if do_open {
            match self.platform.open_web_address(&prompt.url) {
                Ok(()) => self.source_links.prompt = None,
                Err(err) => prompt.error = Some(err),
            }
        } else if do_cancel {
            self.source_links.prompt = None;
        }
    }
}
