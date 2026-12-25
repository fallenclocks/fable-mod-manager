//! Who is signed in to Nexus Mods.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::nexus::{Account, Credential, Limits, Nexus, NexusError};
use super::oauth::{self, SignIn, Tokens};
use super::secrets::SecretStore;
use super::web::{Secret, Web};
use super::NexusConfig;
use crate::fableext_setup::CancelFlag;

/// What Windows Credential Manager holds. The name is there too, so the app can say who is signed
/// in without asking Nexus each time it starts.
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    user_id: u64,
    name: String,
    premium: bool,
    #[serde(flatten)]
    how: How,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "with", rename_all = "lowercase")]
enum How {
    Key { key: String },
    Browser { refresh: String },
}

impl Saved {
    fn account(&self) -> Account {
        Account { user_id: self.user_id, name: self.name.clone(), is_premium: self.premium }
    }

    fn of(account: &Account, how: How) -> Self {
        Self { user_id: account.user_id, name: account.name.clone(), premium: account.is_premium, how }
    }
}

/// The sign-in, shared by all downloads.
#[derive(Clone)]
pub(crate) struct NexusSignIn {
    store: Arc<dyn SecretStore>,
    client_id: Option<String>,
    personal_keys: bool,
    now: Arc<Mutex<Now>>,
    /// Held while a pass is renewed: two renewals at once would make one of them useless.
    renewing: Arc<Mutex<()>>,
}

#[derive(Default)]
struct Now {
    /// The pass for requests. It lasts for hours, so it is not saved.
    access: Option<(Secret, SystemTime)>,
    /// Goes up when somebody signs in or out.
    turn: u64,
}

impl NexusSignIn {
    pub(crate) fn new(config: &NexusConfig, store: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            client_id: config.client_id.clone(),
            personal_keys: config.personal_keys,
            now: Arc::default(),
            renewing: Arc::default(),
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn saved(&self) -> Result<Option<Saved>, String> {
        let Some(text) = self.store.load()? else {
            return Ok(None);
        };
        let saved: Option<Saved> = serde_json::from_str(text.reveal()).ok();
        // A key from a test build does nothing in a released one.
        Ok(saved.filter(|s| match s.how {
            How::Key { .. } => self.personal_keys,
            How::Browser { .. } => self.client_id.is_some(),
        }))
    }

    fn save(&self, saved: &Saved) -> Result<(), String> {
        let text = serde_json::to_string(saved).map_err(|_| "The sign-in could not be saved.".to_owned())?;
        self.store.save(&Secret::new(text))
    }

    /// Who is signed in, without contacting anybody.
    pub(crate) fn who(&self) -> Result<Option<Account>, String> {
        Ok(self.saved()?.map(|s| s.account()))
    }

    /// How to sign the next request. This can contact Nexus for a new pass.
    pub(crate) fn credential(&self, web: &dyn Web, cancel: &CancelFlag) -> Result<Credential, NexusError> {
        let _one = self.renewing.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = self.now().turn;
        let mut saved = self.saved().map_err(|_| NexusError::SignIn)?.ok_or(NexusError::SignIn)?;
        let refresh = match &saved.how {
            How::Key { key } => return Ok(Credential::Key(Secret::new(key))),
            How::Browser { refresh } => Secret::new(refresh),
        };
        if let Some((token, _)) = self.now().access.as_ref().filter(|(_, until)| *until > SystemTime::now()) {
            return Ok(Credential::Token(token.clone()));
        }
        let client = self.client_id.as_deref().ok_or(NexusError::SignIn)?;
        let tokens = oauth::renew(web, client, &refresh, cancel)?;
        let mut now = self.now();
        if now.turn != turn {
            // Signed out in the meantime. That must not be undone.
            return Err(NexusError::SignIn);
        }
        saved.how = How::Browser { refresh: tokens.refresh.reveal().to_owned() };
        self.save(&saved).map_err(|why| NexusError::Web(super::web::WebError::Other(why)))?;
        now.access = Some((tokens.access.clone(), tokens.access_until));
        Ok(Credential::Token(tokens.access))
    }

    /// Signs in with a personal key, once Nexus has accepted it.
    pub(crate) fn with_key(
        &self,
        web: &dyn Web,
        limits: &Limits,
        key: &Secret,
        cancel: &CancelFlag,
    ) -> Result<Account, SignInError> {
        let credential = Credential::Key(key.clone());
        let account = Nexus { web, limits, credential, cancel }.account()?;
        self.keep(&account, How::Key { key: key.reveal().to_owned() }, None)?;
        Ok(account)
    }

    /// Waits for the browser and signs in.
    pub(crate) fn with_browser(
        &self,
        web: &dyn Web,
        sign_in: SignIn,
        cancel: &CancelFlag,
    ) -> Result<Account, SignInError> {
        let tokens = sign_in.finish(web, cancel)?;
        let account = oauth::account(web, &tokens.access, cancel)?;
        let how = How::Browser { refresh: tokens.refresh.reveal().to_owned() };
        self.keep(&account, how, Some(tokens))?;
        Ok(account)
    }

    fn keep(&self, account: &Account, how: How, tokens: Option<Tokens>) -> Result<(), SignInError> {
        let mut now = self.now();
        now.turn += 1;
        now.access = None;
        self.save(&Saved::of(account, how)).map_err(SignInError::NotSaved)?;
        now.access = tokens.map(|t| (t.access, t.access_until));
        Ok(())
    }

    /// Removes the sign-in from this PC.
    pub(crate) fn sign_out(&self) -> Result<(), String> {
        let mut now = self.now();
        now.turn += 1;
        now.access = None;
        self.store.delete()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SignInError {
    Nexus(NexusError),
    NotSaved(String),
}

impl From<NexusError> for SignInError {
    fn from(err: NexusError) -> Self {
        Self::Nexus(err)
    }
}
