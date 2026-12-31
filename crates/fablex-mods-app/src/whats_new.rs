//! What changed since the last time: shown once after an update, and again from Settings.
//! The notes are part of the app, so nothing is downloaded for them.

use crate::theme::Weight as _;
use egui::RichText;

use crate::app::ModsApp;
use crate::theme::{self, Palette};

/// One update in the player's words, with the most useful change first.
struct Notes {
    /// Goes up by one with every update that has something to tell.
    number: u32,
    changes: &'static [(&'static str, &'static str)],
}

/// Newest first. Add an entry with the next number when an update changes something players
/// notice.
const NOTES: &[Notes] = &[
    Notes {
        number: 2,
        changes: &[
            (
                "Help after a Fable update",
                "The app can get support for the new game version from GitHub, and list mods that no longer fit it.",
            ),
            (
                "Mods that don't work together",
                "The list shows which of the two FableExt leaves out. File conflicts also finds mods that set the same value or use the same key.",
            ),
            (
                "See what happened last time",
                "If a mod did not load the last time you played, the list says so and its details say why.",
            ),
            (
                "A calmer look",
                "Clearer titles, new icons and more mods on the screen at once. The green is kept for what matters.",
            ),
            (
                "Mods with options",
                "Some mods let you pick parts while you install them. An update starts with what you picked last time.",
            ),
            (
                "A new logo",
                "It belongs with FableExt's and stays sharp in the title bar. The green is a little closer to its teal.",
            ),
            (
                "Change the in-game menu",
                "Settings can change its keys and size, and the picture of your controller lights up when you press a button.",
            ),
        ],
    },
    Notes {
        number: 1,
        changes: &[
            (
                "Your saves are safer",
                "If restoring a save backup is cut off, the app puts your saves back the next time it starts.",
            ),
            (
                "Download from a link",
                "Paste the link of a mod's GitHub release under Add mod > Downloads. You still confirm the install.",
            ),
            (
                "Easier mod settings",
                "Settings have readable names, and changes you did not save are kept when you close the app.",
            ),
            (
                "Larger text",
                "Text size goes up to 150%, and everything fits in small windows.",
            ),
            (
                "Move to a new PC",
                "Settings can back up your whole setup, mods included, and restore it. The file is private.",
            ),
            (
                "Works with the keyboard",
                "Tab goes through the window in order, and the arrow keys and Space work in the mod list.",
            ),
            (
                "More kinds of files",
                "Mods in .7z and .rar files can be added like zips. A large file shows how far it is.",
            ),
            (
                "Old copies",
                "Settings shows how much space old mod versions take, and can move them to the Recycle Bin.",
            ),
        ],
    },
];

/// Whether there is something to show, and to whom to say that it was shown.
#[derive(Default)]
pub(crate) struct WhatsNew {
    /// The newest notes the player has seen. Later ones are in the dialog.
    since: u32,
    waiting: bool,
    pub(crate) open: bool,
    on_shown: Option<Box<dyn FnMut(u32)>>,
}

fn latest() -> u32 {
    NOTES.first().map_or(0, |n| n.number)
}

impl ModsApp {
    /// Shows the notes once if they are newer than `seen`. `None` is a first start, where
    /// everything is new and nothing is shown. `on_shown` gets the number to pass next time.
    pub fn set_whats_new<F>(&mut self, seen: Option<u32>, mut on_shown: F)
    where
        F: FnMut(u32) + 'static,
    {
        let Some(seen) = seen else {
            on_shown(latest());
            return;
        };
        self.whats_new.since = seen;
        self.whats_new.waiting = seen < latest();
        self.whats_new.on_shown = Some(Box::new(on_shown));
    }

    /// Opens the notes when they are due and nothing else needs an answer.
    pub(crate) fn show_whats_new_once(&mut self, something_open: bool) {
        if !self.whats_new.waiting || something_open {
            return;
        }
        self.whats_new.waiting = false;
        self.whats_new.open = true;
        if let Some(shown) = self.whats_new.on_shown.as_mut() {
            shown(latest());
        }
    }

    /// Opens the newest notes again.
    pub(crate) fn open_whats_new(&mut self) {
        self.whats_new.waiting = false;
        self.whats_new.since = latest().saturating_sub(1);
        self.whats_new.open = true;
    }

    pub(crate) fn render_whats_new(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.whats_new.open {
            return;
        }
        let since = self.whats_new.since;
        theme::dialog("What's new", 480.0).show(ctx, |ui| {
            theme::dialog_body(ui, |ui| {
                for notes in NOTES.iter().filter(|n| n.number > since) {
                    for (title, text) in notes.changes {
                        ui.label(RichText::new(*title).semibold().color(p.text_primary));
                        ui.label(RichText::new(*text).color(p.text_secondary));
                        ui.add_space(8.0);
                    }
                }
            });
            theme::dialog_footer(ui, |ui| {
                if theme::primary_button(ui, p, None, "Got it", true, "").clicked() {
                    self.whats_new.open = false;
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_numbered_newest_first_and_short() {
        assert!(!NOTES.is_empty());
        for pair in NOTES.windows(2) {
            assert_eq!(pair[0].number, pair[1].number + 1);
        }
        for notes in NOTES {
            assert!(!notes.changes.is_empty() && notes.changes.len() <= 8);
            for (title, text) in notes.changes {
                assert!(!title.ends_with('.') && title.len() <= 40, "{title}");
                assert!(text.ends_with('.') && text.len() <= 140, "{text}");
            }
        }
    }
}
