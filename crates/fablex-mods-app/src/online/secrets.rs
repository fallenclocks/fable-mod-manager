//! Where the sign-in is kept: Windows Credential Manager, and nowhere else.

use super::web::Secret;

/// Keeps one secret.
pub trait SecretStore: std::fmt::Debug + Send + Sync {
    /// The secret, or `None` when there is none.
    fn load(&self) -> Result<Option<Secret>, String>;
    /// Replaces the secret.
    fn save(&self, secret: &Secret) -> Result<(), String>;
    /// Removes the secret. Succeeds when there is none.
    fn delete(&self) -> Result<(), String>;
}

/// An entry under **Windows Credentials** in Windows Credential Manager. It is encrypted for the
/// Windows account and does not move to other PCs.
#[derive(Debug, Clone)]
pub struct WindowsCredential(String);

/// The most Windows keeps in one entry.
const MAX_SECRET_BYTES: usize = 5 * 512;

impl WindowsCredential {
    /// The entry of this app for Nexus Mods.
    #[must_use]
    pub fn nexus() -> Self {
        Self::named("FableModManager/NexusMods")
    }

    /// An entry of another name.
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self(name.to_owned())
    }
}

impl SecretStore for WindowsCredential {
    fn load(&self) -> Result<Option<Secret>, String> {
        let bytes = crate::win_shell::read_credential(&self.0)?;
        bytes
            .map(|b| String::from_utf8(b).map(Secret::new))
            .transpose()
            .map_err(|_| "The saved Nexus Mods sign-in could not be read.".to_owned())
    }

    fn save(&self, secret: &Secret) -> Result<(), String> {
        if secret.reveal().len() > MAX_SECRET_BYTES {
            return Err("The sign-in is too long for Windows Credential Manager.".to_owned());
        }
        crate::win_shell::write_credential(&self.0, secret.reveal().as_bytes())
    }

    fn delete(&self) -> Result<(), String> {
        crate::win_shell::delete_credential(&self.0)
    }
}

/// Forgets the secret when the app closes. For tests.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct MemorySecret(std::sync::Mutex<Option<Secret>>);

#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used)]
impl SecretStore for MemorySecret {
    fn load(&self) -> Result<Option<Secret>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, secret: &Secret) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(secret.clone());
        Ok(())
    }
    fn delete(&self) -> Result<(), String> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_kept_replaced_and_removed() {
        // An entry of its own, never the one the app uses.
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let store = WindowsCredential::named(&format!("FableModManager/test-{}-{nanos}", std::process::id()));
        struct Tidy(WindowsCredential);
        impl Drop for Tidy {
            fn drop(&mut self) {
                let _ = self.0.delete();
            }
        }
        let _tidy = Tidy(store.clone());
        assert_eq!(store.load(), Ok(None));
        assert_eq!(store.delete(), Ok(()));
        for text in ["one", "zwei \u{e9}", &"x".repeat(MAX_SECRET_BYTES)] {
            store.save(&Secret::new(text)).unwrap();
            assert_eq!(store.load().unwrap().unwrap().reveal(), text);
        }
        assert!(store.save(&Secret::new("x".repeat(MAX_SECRET_BYTES + 1))).is_err());
        store.delete().unwrap();
        assert_eq!(store.load(), Ok(None));
    }
}
