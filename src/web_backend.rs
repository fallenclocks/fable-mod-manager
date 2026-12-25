//! Carries out the requests of [`fablex_mods_app::online`] with Windows' own `curl.exe`, like
//! [`crate::auto_update`].
//!
//! Addresses, headers and forms can hold keys. They go to curl through its standard input, so they
//! are never on a command line, where other programs could read them.

#![cfg(windows)]

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::time::Duration;

use fablex_mods_app::fableext_setup::CancelFlag;
use fablex_mods_app::online::web::{Receiver, Web, WebError, WebHead, WebRequest};

use crate::auto_update::{GitHubUpdateBackend, CREATE_NO_WINDOW};

const MAX_HEAD_BYTES: usize = 64 * 1024;

/// Sends requests with `curl.exe`.
#[derive(Debug, Clone, Default)]
pub struct CurlWeb {
    /// Sends everything to this port of this PC instead, without HTTPS.
    #[cfg(test)]
    pub(crate) test_port: Option<u16>,
}

impl CurlWeb {
    #[cfg(test)]
    fn address(&self, url: &str) -> String {
        match self.test_port {
            Some(port) => url.replacen("https://", &format!("http://127.0.0.1:{port}/"), 1),
            None => url.to_owned(),
        }
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self)]
    fn address(&self, url: &str) -> String {
        url.to_owned()
    }

    #[cfg(test)]
    fn protocol(&self) -> &'static str {
        if self.test_port.is_some() { "=http" } else { "=https" }
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self)]
    const fn protocol(&self) -> &'static str {
        "=https"
    }

    fn args(&self, request: &WebRequest) -> Vec<&'static str> {
        let mut args = vec![
            // First, so a personal .curlrc cannot loosen anything below.
            "--disable",
            "--silent",
            "--show-error",
            "--globoff",
            "--include",
            "--suppress-connect-headers",
            "--proto",
            self.protocol(),
            "--tlsv1.2",
            "--connect-timeout",
            "20",
        ];
        if request.is_file() {
            // No limit on the time as long as something arrives.
            args.extend(["--speed-limit", "1", "--speed-time", "60"]);
        } else {
            args.extend(["--max-time", "40"]);
        }
        args.extend(["--config", "-"]);
        args
    }

    fn config(&self, request: &WebRequest) -> String {
        let quoted = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut out = format!("url = \"{}\"\n", quoted(&self.address(request.url().reveal())));
        out.push_str(&format!("user-agent = \"FableModManager/{}\"\n", env!("CARGO_PKG_VERSION")));
        for (name, value) in request.headers() {
            out.push_str(&format!("header = \"{name}: {}\"\n", quoted(value.reveal())));
        }
        if let Some(form) = request.posted_form() {
            out.push_str(&format!("data-raw = \"{}\"\n", quoted(form.reveal())));
        }
        if request.from_byte() > 0 {
            out.push_str(&format!("range = \"{}-\"\n", request.from_byte()));
        }
        out
    }
}

/// Ends the program when it is no longer needed.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Status and headers at the start of `bytes`, and how long they are. `None` while incomplete.
fn read_head(bytes: &[u8]) -> Option<(WebHead, usize)> {
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let text = String::from_utf8_lossy(&bytes[..end]);
    let mut lines = text.lines();
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Some((WebHead { status, headers }, end))
}

fn problem(code: Option<i32>) -> WebError {
    match code {
        // Certificates that don't fit the site can mean that somebody reads along.
        Some(35 | 51 | 58 | 60 | 77 | 83) => WebError::Other(
            "No safe connection could be made. A security program or the network may be in the way."
                .to_owned(),
        ),
        Some(1..=3 | 26 | 27 | 43) => {
            WebError::Other("Windows' curl.exe could not send the request.".to_owned())
        }
        _ => WebError::Offline,
    }
}

impl Web for CurlWeb {
    fn send(
        &self,
        request: &WebRequest,
        cancel: &CancelFlag,
        to: &mut dyn Receiver,
    ) -> Result<(), WebError> {
        let started = Command::new(GitHubUpdateBackend::curl_binary())
            .creation_flags(CREATE_NO_WINDOW)
            .args(self.args(request))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut curl = Running(
            started.map_err(|e| WebError::Other(format!("Could not start Windows' curl.exe: {e}")))?,
        );
        if let Some(mut stdin) = curl.0.stdin.take() {
            // When curl has already ended, its exit code says why.
            let _ = stdin.write_all(self.config(request).as_bytes());
        }
        let (tx, pieces) = sync_channel::<Vec<u8>>(8);
        let mut stdout = curl.0.stdout.take().ok_or(WebError::Offline)?;
        std::thread::spawn(move || {
            let mut buf = vec![0; 64 * 1024];
            while let Ok(n @ 1..) = stdout.read(&mut buf) {
                if tx.send(buf[..n].to_vec()).is_err() {
                    return;
                }
            }
        });

        let mut start = Vec::new();
        let mut has_head = false;
        loop {
            if cancel.is_cancelled() {
                return Err(WebError::Cancelled);
            }
            let piece = match pieces.recv_timeout(Duration::from_millis(100)) {
                Ok(piece) => piece,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if has_head {
                to.data(&piece)?;
                continue;
            }
            start.extend(piece);
            while let Some((head, end)) = read_head(&start) {
                start.drain(..end);
                // 1xx only announces the real answer.
                if head.status >= 200 {
                    to.head(&head)?;
                    has_head = true;
                    if !start.is_empty() {
                        to.data(&std::mem::take(&mut start))?;
                    }
                    break;
                }
            }
            if start.len() > MAX_HEAD_BYTES {
                return Err(WebError::TooBig);
            }
        }
        let status = curl.0.wait().map_err(|_| WebError::Offline)?;
        if !status.success() {
            return Err(problem(status.code()));
        }
        if has_head { Ok(()) } else { Err(WebError::Offline) }
    }
}

#[cfg(test)]
#[path = "web_backend_tests.rs"]
mod tests;
