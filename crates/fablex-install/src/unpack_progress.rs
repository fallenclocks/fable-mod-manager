//! How far unpacking is, and a way to stop it from another thread.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::error::InstallError;

/// Shared by the thread that unpacks an archive and the one that shows it.
#[derive(Debug, Default)]
pub struct UnpackProgress {
    cancelled: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

impl UnpackProgress {
    /// Asks the work to stop. It leaves nothing behind.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// The part that is unpacked, from 0 to 1. `None` until the size is known.
    #[must_use]
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.load(Ordering::Relaxed);
        let done = self.done.load(Ordering::Relaxed);
        (total > 0).then(|| (done as f64 / total as f64).min(1.0) as f32)
    }

    pub(crate) fn set_total(&self, bytes: u64) {
        self.total.store(bytes, Ordering::Relaxed);
    }

    pub(crate) fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    pub(crate) fn check(&self) -> Result<(), InstallError> {
        if self.is_cancelled() {
            return Err(InstallError::Cancelled);
        }
        Ok(())
    }
}
