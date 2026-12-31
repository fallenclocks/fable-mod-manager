//! The five sidebar destinations and which page belongs to which.

use super::*;

/// One of the five sidebar destinations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Home,
    Mods,
    Loadouts,
    Fix,
    Settings,
}

impl Section {
    /// All destinations in sidebar order.
    pub(crate) const ALL: [Self; 5] = [
        Self::Home,
        Self::Mods,
        Self::Loadouts,
        Self::Fix,
        Self::Settings,
    ];

    /// Name shown in the sidebar and in "Back to …" links.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Mods => "Mods",
            Self::Loadouts => "Loadouts",
            Self::Fix => "Fix a problem",
            Self::Settings => "Settings",
        }
    }

    /// Page that opens when the destination is chosen.
    pub(crate) const fn page(self) -> ActivePage {
        match self {
            Self::Home => ActivePage::Home,
            Self::Mods => ActivePage::Mods,
            Self::Loadouts => ActivePage::Loadouts,
            Self::Fix => ActivePage::FixProblem,
            Self::Settings => ActivePage::Preferences,
        }
    }

    pub(super) const fn icon(self) -> Icon {
        match self {
            Self::Home => Icon::Home,
            Self::Mods => Icon::Mods,
            Self::Loadouts => Icon::Loadouts,
            Self::Fix => Icon::Help,
            Self::Settings => Icon::Gear,
        }
    }

    pub(super) const fn tooltip(self) -> &'static str {
        match self {
            Self::Home => "Setup steps and an overview of your game",
            Self::Mods => "Switch mods on or off and change their order",
            Self::Loadouts => "Save, switch and share sets of mods",
            Self::Fix => "Find out why the game or a mod is not working",
            Self::Settings => "Appearance, updates, launching and storage",
        }
    }
}

impl ToolsTab {
    /// The picture in front of its name.
    pub(crate) const fn icon(self) -> Icon {
        match self {
            Self::CleanVanilla => Icon::Power,
            Self::SaveGuard => Icon::Save,
            Self::History => Icon::History,
            Self::SupportBundle => Icon::Document,
            Self::Security => Icon::Shield,
            Self::Benchmark => Icon::Gauge,
            Self::RuntimeF10 => Icon::Gamepad,
            Self::Downloads => Icon::Updates,
            _ => Icon::Tools,
        }
    }

    /// Every tool, for lists and the command palette.
    pub(crate) const ALL: [Self; 10] = [
        Self::SaveGuard,
        Self::Benchmark,
        Self::Downloads,
        Self::History,
        Self::Security,
        Self::ModCreator,
        Self::CleanVanilla,
        Self::ImportProfile,
        Self::RuntimeF10,
        Self::SupportBundle,
    ];

    /// Destination this tool is listed under.
    pub(crate) const fn section(self) -> Section {
        match self {
            Self::Downloads | Self::ImportProfile | Self::ModCreator => Section::Mods,
            Self::SaveGuard
            | Self::Benchmark
            | Self::History
            | Self::Security
            | Self::CleanVanilla
            | Self::RuntimeF10
            | Self::SupportBundle => Section::Fix,
        }
    }

    /// Page title.
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::SaveGuard => "Saves",
            Self::Benchmark => "Load times",
            Self::Downloads => "Downloads",
            Self::History => "Change history",
            Self::Security => "Mod safety",
            Self::ModCreator => "Create a mod",
            Self::CleanVanilla => "Turn all mods off",
            Self::ImportProfile => "Import from MO2 or Vortex",
            Self::RuntimeF10 => "In-game menu (F10)",
            Self::SupportBundle => "Support report",
        }
    }

    /// One-line explanation shown under the title and in lists of tools.
    pub(crate) const fn summary(self) -> &'static str {
        match self {
            Self::SaveGuard => "Check which mods a save needs, and keep copies of your saves.",
            Self::Benchmark => "Measure how long your mod files take to read on this PC.",
            Self::Downloads => "Get mods from a link, and install mods you have already downloaded.",
            Self::History => "See what changed, and go back to an earlier setup.",
            Self::Security => "See what each mod can access and whether its files changed.",
            Self::ModCreator => "Make a starter folder for your own mod.",
            Self::CleanVanilla => "Play the original game. Your mods and settings are kept.",
            Self::ImportProfile => "Copy switches and load order from another mod manager.",
            Self::RuntimeF10 => "Choose what the menu inside the game shows.",
            Self::SupportBundle => "Make a text file to share when you ask for help.",
        }
    }
}

impl ModsApp {
    /// Sidebar destination of the page on screen.
    pub(crate) const fn active_section(&self) -> Section {
        match self.active_page {
            ActivePage::Home => Section::Home,
            ActivePage::Mods => Section::Mods,
            ActivePage::Loadouts => Section::Loadouts,
            ActivePage::FixProblem
            | ActivePage::DataConflicts
            | ActivePage::Logs
            | ActivePage::Bisector
            | ActivePage::Doctor => Section::Fix,
            ActivePage::Updates | ActivePage::Preferences => Section::Settings,
            ActivePage::Tools => self.tools.tab.section(),
        }
    }

    /// Opens one tool as its own page.
    pub(crate) fn open_tool(&mut self, tab: ToolsTab) {
        self.tools.tab = tab;
        self.navigate_to_page(ActivePage::Tools);
    }

    /// Closes the dialog on top. Returns `false` when no dialog was open.
    pub(super) fn close_top_dialog(&mut self) -> bool {
        if self.is_waiting_for_jobs() {
            // Work on files cannot be stopped half way.
        } else if self.full_message.is_some() {
            self.full_message = None;
        } else if self.online.confirm_take.is_some() {
            self.online.confirm_take = None;
        } else if self.kept_copies.open {
            self.kept_copies.open = false;
        } else if self.tools.save_backups.recovered_open {
            self.tools.save_backups.recovered_open = false;
        } else if self.shortcuts_overlay_open {
            self.shortcuts_overlay_open = false;
        } else if self.whats_new.open {
            self.whats_new.open = false;
        } else if self.active_file_preview.is_some() {
            self.active_file_preview = None;
        } else if self.active_diff_view.is_some() {
            self.active_diff_view = None;
        } else if self.command_palette_open {
            self.command_palette_open = false;
        } else if self.confirm_vanilla_restore_open {
            self.confirm_vanilla_restore_open = false;
        } else if self.tools.confirm_clear_history {
            self.tools.confirm_clear_history = false;
        } else if self.launch_options_open {
            self.launch_options_open = false;
        } else if self.pending_disable_guard.is_some() {
            self.pending_disable_guard = None;
        } else if self.pending_remove.is_some() {
            self.pending_remove = None;
        } else if self.active_install_plan.is_some() {
            self.cancel_install_plan();
        } else if self.install_options.is_some() {
            self.cancel_install_options();
        } else if self.source_links.dialog_open() {
            self.source_links.close_dialog();
        } else if self.modpack.is_some() {
            self.cancel_modpack();
        } else if self.tools.save_backups.dialog_open() {
            self.tools.save_backups.close_dialog();
        } else if self.game_menu.is_open() {
            self.game_menu.close();
        } else if self.old_copies.dialog_open() {
            self.close_old_copies();
        } else if self.game_fit.open {
            self.game_fit = game_fit_dialog::GameFitUi::default();
        } else if self.game_support.open {
            self.close_game_support();
        } else if self.last_session_open {
            self.last_session_open = false;
        } else if self.fableext.open {
            // The setup window handles Escape itself: it stays open while files are replaced.
        } else {
            return false;
        }
        true
    }
}
