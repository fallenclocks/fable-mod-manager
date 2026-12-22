//! One piece of work on a thread of its own, collected by the window's thread frame by frame.

use std::panic::{catch_unwind, AssertUnwindSafe};

use super::*;
use crate::scan::panic_text;

/// Work that is running, or has ended and not been collected. The thread is never joined, so
/// dropping this forgets the result and closing the app waits for nothing.
pub(super) struct Job<T>(mpsc::Receiver<Result<T, String>>);

impl<T: Send + 'static> Job<T> {
    /// Starts `work` and asks `ctx` for a frame when it ends, however it ends.
    pub(super) fn start(
        name: &str,
        ctx: &egui::Context,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, done) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(work))
                    .map_err(|panic| panic_text(panic.as_ref()));
                let _ = tx.send(result);
                ctx.request_repaint();
            })
            .map_err(|err| err.to_string())?;
        Ok(Self(done))
    }

    /// The result once there is one. Do not call again after that.
    pub(super) fn poll(&self) -> Option<Result<T, String>> {
        match self.0.try_recv() {
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(STOPPED.to_owned())),
            Ok(result) => Some(result),
        }
    }

    /// Waits for the result on the calling thread.
    pub(super) fn wait(self) -> Result<T, String> {
        self.0.recv().unwrap_or_else(|_| Err(STOPPED.to_owned()))
    }

    /// Waits at most `timeout`. Gives the job back when it is still running.
    pub(super) fn wait_at_most(self, timeout: Duration) -> Result<Result<T, String>, Self> {
        match self.0.recv_timeout(timeout) {
            Err(mpsc::RecvTimeoutError::Timeout) => Err(self),
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Err(STOPPED.to_owned())),
            Ok(result) => Ok(result),
        }
    }
}

/// Shown when a thread ended without an answer.
const STOPPED: &str = "it stopped unexpectedly";
