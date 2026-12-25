//! Downloads from Nexus Mods and GitHub.
//!
//! Nothing here runs by itself. Every request follows from something the player did, and without
//! a Nexus account the rest of the app works as if this were not there.

pub(crate) mod account;
pub(crate) mod download;
pub(crate) mod github;
pub mod link_handler;
#[cfg(any(test, feature = "test-support"))]
pub mod mock;
#[cfg(test)]
mod mock_tests;
pub(crate) mod nexus;
pub mod nxm;
pub(crate) mod oauth;
pub mod secrets;
pub(crate) mod updates;
pub mod web;

/// Fable's name in Nexus Mods addresses, the `fable` in `nexusmods.com/fable/mods/1`.
///
/// Nexus Mods has not announced it, so it is unset. This is the only place that has to change.
pub const NEXUS_GAME: Option<&str> = None;

/// The name Nexus Mods gives this app when it is registered. Until then nobody can sign in through
/// the browser.
pub const NEXUS_CLIENT_ID: Option<&str> = None;

/// What the app may do with Nexus Mods.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NexusConfig {
    /// See [`NEXUS_GAME`].
    pub game: Option<String>,
    /// See [`NEXUS_CLIENT_ID`].
    pub client_id: Option<String>,
    /// Whether a personal API key may be entered. Nexus Mods allows that for testing, and not in
    /// an app for the public.
    pub personal_keys: bool,
}

impl NexusConfig {
    /// The settings of a released app.
    #[must_use]
    pub fn released() -> Self {
        Self {
            game: NEXUS_GAME.map(str::to_owned),
            client_id: NEXUS_CLIENT_ID.map(str::to_owned),
            personal_keys: false,
        }
    }

    /// The settings of a build for testers, who sign in with their own key. `game` stands in for
    /// [`NEXUS_GAME`] while that is unset.
    #[must_use]
    pub fn for_testers(game: Option<String>) -> Self {
        let released = Self::released();
        Self {
            game: released.game.or(game.filter(|g| fablex_install::is_nexus_game(g))),
            personal_keys: true,
            ..released
        }
    }

    /// Whether there is any way to sign in.
    #[must_use]
    pub const fn can_sign_in(&self) -> bool {
        self.client_id.is_some() || self.personal_keys
    }
}
