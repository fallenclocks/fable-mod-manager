//! Which program Windows opens `nxm://` links with.
//!
//! Vortex and Mod Organizer 2 use the same links. This app takes them over only when the player
//! asks for it, remembers whose they were, and gives them back.
//!
//! Only `HKEY_CURRENT_USER\Software\Classes\nxm` is written, and there only what is needed.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const KEY: &str = r"Software\Classes\nxm";
const COMMAND: &str = r"Software\Classes\nxm\shell\open\command";
const CHOICE: &str = r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\nxm\UserChoice";
/// Between the program and the link. [`crate::online::link_handler::link_argument`] reads it.
const FLAG: &str = "--nxm";
const EXE: &str = "fable-mod-manager.exe";

/// A text in the registry. `expand` tells apart the two kinds Windows has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryText {
    /// The text as it is stored.
    pub text: String,
    /// Whether it may contain names such as `%ProgramFiles%`.
    #[serde(default)]
    pub expand: bool,
}

impl RegistryText {
    fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), expand: false }
    }
}

/// The parts of the registry this needs. An empty value name is the key's own value.
pub trait LinkRegistry: Send {
    /// A text of the current user.
    fn user(&self, key: &str, value: &str) -> Option<RegistryText>;
    /// A text for all users of the PC.
    fn machine(&self, key: &str, value: &str) -> Option<RegistryText>;
    /// Writes a text for the current user.
    fn write(&mut self, key: &str, value: &str, text: &RegistryText) -> Result<(), String>;
    /// Removes a text of the current user. Succeeds when there is none.
    fn remove(&mut self, key: &str, value: &str) -> Result<(), String>;
    /// Removes a key of the current user when nothing is in it.
    fn remove_empty_key(&mut self, key: &str);
}

/// What was there before the app took the links over.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Before {
    command: Option<RegistryText>,
    name: Option<RegistryText>,
    protocol: Option<RegistryText>,
}

/// Who gets the links now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOwner {
    /// Nobody.
    Nobody,
    /// This program.
    ThisApp,
    /// A copy of this app in another folder.
    OtherCopy,
    /// Another program, by its name.
    Other(String),
    /// The player chose a program in Windows' own settings, which no app can change.
    WindowsChoice,
}

/// Reads and changes who gets the links.
pub struct LinkHandler {
    registry: Box<dyn LinkRegistry>,
    exe: PathBuf,
    /// Remembers [`Before`].
    note: PathBuf,
}

impl std::fmt::Debug for LinkHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LinkHandler").field("exe", &self.exe).finish_non_exhaustive()
    }
}

/// The program and its arguments in a registered command.
fn split_command(command: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in command.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            ' ' | '\t' if !quoted => {
                if any || !part.is_empty() {
                    parts.push(std::mem::take(&mut part));
                }
                any = false;
            }
            c => part.push(c),
        }
    }
    if any || !part.is_empty() {
        parts.push(part);
    }
    // `C:\Program Files\x.exe %1` without quotes: the program ends with its ending.
    if let Some(end) = parts.iter().position(|p| p.to_ascii_lowercase().ends_with(".exe")) {
        if end > 0 && !command.trim_start().starts_with('"') {
            let program = parts.drain(..=end).collect::<Vec<_>>().join(" ");
            parts.insert(0, program);
        }
    }
    parts
}

fn file_name(program: &str) -> &str {
    program.rsplit(['\\', '/']).next().unwrap_or(program)
}

fn is_this_app(command: &str) -> bool {
    let parts = split_command(command);
    parts.first().is_some_and(|p| file_name(p).eq_ignore_ascii_case(EXE)) && parts.iter().any(|p| p == FLAG)
}

/// A name the player knows.
fn program_name(command: &str) -> String {
    let parts = split_command(command);
    let file = parts.first().map_or("", |p| file_name(p));
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    match stem.to_ascii_lowercase().as_str() {
        "vortex" => "Vortex".to_owned(),
        "nxmhandler" | "modorganizer" => "Mod Organizer 2".to_owned(),
        "" => "another program".to_owned(),
        _ => super::nexus::shown(stem, 40),
    }
}

/// The link among the arguments the app was started with.
///
/// `None` when it was not started for a link. With anything else next to the link, somebody tried
/// to pass more than a link, and the result is an error.
pub fn link_argument(args: &[String]) -> Option<Result<super::nxm::NxmLink, super::nxm::BadLink>> {
    args.iter().any(|a| a == FLAG || super::nxm::NxmLink::looks_like_one(a)).then(|| match args {
        [flag, link] if flag == FLAG => super::nxm::NxmLink::parse(link),
        [link] => super::nxm::NxmLink::parse(link),
        _ => Err(super::nxm::BadLink),
    })
}

impl LinkHandler {
    /// `exe` is this program, and `state_dir` where the app keeps its own files.
    #[must_use]
    pub fn new(registry: Box<dyn LinkRegistry>, exe: PathBuf, state_dir: &Path) -> Self {
        Self { registry, exe, note: state_dir.join("nxm-links-before.json") }
    }

    fn our_command(&self) -> String {
        format!("\"{}\" {FLAG} \"%1\"", self.exe.display())
    }

    fn before(&self) -> Option<Before> {
        serde_json::from_str(&std::fs::read_to_string(&self.note).ok()?).ok()
    }

    /// Who gets the links now.
    #[must_use]
    pub fn owner(&self) -> LinkOwner {
        if self.registry.user(CHOICE, "ProgId").is_some_and(|c| !c.text.eq_ignore_ascii_case("nxm")) {
            return LinkOwner::WindowsChoice;
        }
        let command = self.registry.user(COMMAND, "").or_else(|| self.registry.machine(COMMAND, ""));
        match command {
            None => LinkOwner::Nobody,
            Some(c) if c.text == self.our_command() => LinkOwner::ThisApp,
            Some(c) if is_this_app(&c.text) => LinkOwner::OtherCopy,
            Some(c) => LinkOwner::Other(program_name(&c.text)),
        }
    }

    /// Whom the links go back to, by name.
    #[must_use]
    pub fn previous_owner(&self) -> Option<String> {
        self.previous_command().map(|c| program_name(&c))
    }

    fn previous_command(&self) -> Option<String> {
        let others = |c: &RegistryText| !is_this_app(&c.text);
        // Whoever has them now, then whoever had them, then the one for all users of the PC.
        let command = self
            .registry
            .user(COMMAND, "")
            .filter(others)
            .or_else(|| self.before().and_then(|b| b.command).filter(others))
            .or_else(|| self.registry.machine(COMMAND, "").filter(others))?;
        Some(command.text)
    }

    /// Makes this program the one that opens the links.
    pub fn take(&mut self) -> Result<(), String> {
        let user = |key, value| self.registry.user(key, value);
        let command = user(COMMAND, "");
        // A copy of this app may have taken them before. What was there before that still counts.
        if !command.as_ref().is_some_and(|c| is_this_app(&c.text)) {
            let before = Before { command, name: user(KEY, ""), protocol: user(KEY, "URL Protocol") };
            let text = serde_json::to_string_pretty(&before).map_err(|e| e.to_string())?;
            // First the note, so there is always a way back.
            if let Some(dir) = self.note.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&self.note, text)
                .map_err(|e| format!("Could not remember who opens the links now, so nothing was changed: {e}"))?;
        }
        let (ours, name) = (RegistryText::plain(self.our_command()), RegistryText::plain("URL:NXM Protocol"));
        self.registry.write(KEY, "", &name)?;
        self.registry.write(KEY, "URL Protocol", &RegistryText::plain(""))?;
        self.registry.write(COMMAND, "", &ours)
    }

    /// Gives the links back to whoever had them. When another program has taken them since, it
    /// keeps them.
    pub fn give_back(&mut self) -> Result<(), String> {
        if self.registry.user(COMMAND, "").is_some_and(|c| is_this_app(&c.text)) {
            let before = self.before().unwrap_or_default();
            for (key, value, old) in
                [(COMMAND, "", before.command), (KEY, "URL Protocol", before.protocol), (KEY, "", before.name)]
            {
                match old {
                    Some(old) => self.registry.write(key, value, &old)?,
                    None => self.registry.remove(key, value)?,
                }
            }
            for key in [COMMAND, r"Software\Classes\nxm\shell\open", r"Software\Classes\nxm\shell", KEY] {
                self.registry.remove_empty_key(key);
            }
        }
        let _ = std::fs::remove_file(&self.note);
        Ok(())
    }

    /// The program that had the links before, and how to start it for `link`. The link was written
    /// by [`NxmLink::to_link`](super::nxm::NxmLink::to_link), so it is one argument.
    #[must_use]
    pub fn pass_on(&self, link: &str) -> Option<(String, PathBuf, Vec<String>)> {
        let command = self.previous_command()?;
        let mut parts = split_command(&command);
        if parts.is_empty() || !parts.iter().any(|p| p.contains("%1")) {
            return None;
        }
        let program = PathBuf::from(parts.remove(0));
        let is_exe = program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !program.is_absolute() || !is_exe || !program.is_file() {
            return None;
        }
        let args = parts.iter().map(|p| p.replace("%1", link)).collect();
        Some((program_name(&command), program, args))
    }
}

/// The real registry. Everything of the current user is under `root`, which is empty except in
/// tests.
#[derive(Debug, Clone, Default)]
pub struct WindowsLinkRegistry {
    root: String,
}

impl WindowsLinkRegistry {
    fn at(&self, key: &str) -> String {
        format!("{}{key}", self.root)
    }
}

impl LinkRegistry for WindowsLinkRegistry {
    fn user(&self, key: &str, value: &str) -> Option<RegistryText> {
        crate::win_shell::read_registry_text(crate::win_shell::RegistryRoot::CurrentUser, &self.at(key), value)
    }

    fn machine(&self, key: &str, value: &str) -> Option<RegistryText> {
        crate::win_shell::read_registry_text(crate::win_shell::RegistryRoot::LocalMachine, key, value)
    }

    fn write(&mut self, key: &str, value: &str, text: &RegistryText) -> Result<(), String> {
        crate::win_shell::write_user_registry_text(&self.at(key), value, text)
    }

    fn remove(&mut self, key: &str, value: &str) -> Result<(), String> {
        crate::win_shell::remove_user_registry_value(&self.at(key), value)
    }

    fn remove_empty_key(&mut self, key: &str) {
        crate::win_shell::remove_empty_user_registry_key(&self.at(key));
    }
}

/// A registry in memory. For tests.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Default)]
pub struct MemoryRegistry(pub std::sync::Arc<std::sync::Mutex<MemoryTexts>>);

/// By whether it is for the current user only, key and value name.
#[cfg(any(test, feature = "test-support"))]
pub type MemoryTexts = std::collections::BTreeMap<(bool, String, String), RegistryText>;

#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used)]
impl LinkRegistry for MemoryRegistry {
    fn user(&self, key: &str, value: &str) -> Option<RegistryText> {
        self.0.lock().unwrap().get(&(true, key.to_owned(), value.to_owned())).cloned()
    }
    fn machine(&self, key: &str, value: &str) -> Option<RegistryText> {
        self.0.lock().unwrap().get(&(false, key.to_owned(), value.to_owned())).cloned()
    }
    fn write(&mut self, key: &str, value: &str, text: &RegistryText) -> Result<(), String> {
        self.0.lock().unwrap().insert((true, key.to_owned(), value.to_owned()), text.clone());
        Ok(())
    }
    fn remove(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(&(true, key.to_owned(), value.to_owned()));
        Ok(())
    }
    fn remove_empty_key(&mut self, _: &str) {}
}

#[cfg(test)]
#[path = "link_handler_tests.rs"]
mod tests;
