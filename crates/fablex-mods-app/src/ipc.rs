//! Safe single-instance local IPC for forwarding archive/folder paths.
//!
//! Uses a loopback TCP listener bound to `127.0.0.1:0` authenticated with a
//! per-session random token stored in `%LOCALAPPDATA%\FableModManager\`, avoiding
//! `unsafe` Win32 named-pipe FFI while keeping zero unsafe code.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
const PORT_FILE: &str = "ipc-port.txt";
const TOKEN_FILE: &str = "ipc-token.txt";

/// Active loopback IPC server owned by the primary manager window.
pub struct IpcServer {
    listener: TcpListener,
    token: String,
    dir: PathBuf,
}

impl fmt::Debug for IpcServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IpcServer")
            .field("addr", &self.listener.local_addr().ok())
            .field("dir", &self.dir)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl IpcServer {
    /// Start listening inside `state_dir` (e.g. `%LOCALAPPDATA%\FableModManager`).
    pub fn start(state_dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&state_dir)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = generate_token();
        fs::write(state_dir.join(PORT_FILE), port.to_string())?;
        fs::write(state_dir.join(TOKEN_FILE), &token)?;
        Ok(Self {
            listener,
            token,
            dir: state_dir,
        })
    }

    /// Non-blocking poll for any forwarded absolute paths.
    #[must_use]
    pub fn poll_paths(&self) -> Vec<PathBuf> {
        let mut received = Vec::new();
        while let Ok((stream, _)) = self.listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));
            let mut buf = String::new();
            if stream
                .take(MAX_PAYLOAD_BYTES as u64)
                .read_to_string(&mut buf)
                .is_err()
            {
                continue;
            }
            if let Some(paths) = parse_message(&buf, &self.token) {
                received.extend(paths);
            }
        }
        received
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.dir.join(PORT_FILE));
        let _ = fs::remove_file(self.dir.join(TOKEN_FILE));
    }
}

/// Attempt to forward `paths` to an already-running instance registered in `state_dir`.
///
/// Returns `Ok(true)` if the running instance accepted the handoff.
pub fn try_send_paths(state_dir: &Path, paths: &[PathBuf]) -> io::Result<bool> {
    if paths.is_empty() {
        return Ok(false);
    }
    let port: u16 = match fs::read_to_string(state_dir.join(PORT_FILE))
        .ok()
        .and_then(|s| s.trim().parse().ok())
    {
        Some(p) => p,
        None => return Ok(false),
    };
    let token = match fs::read_to_string(state_dir.join(TOKEN_FILE)) {
        Ok(t) => t.trim().to_owned(),
        Err(_) => return Ok(false),
    };
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return Ok(false);
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));

    let mut payload = String::from(&token);
    payload.push('\n');
    for path in paths {
        if let Some(s) = path.to_str() {
            if !s.chars().any(char::is_control) && path.is_absolute() {
                payload.push_str(s);
                payload.push('\n');
            }
        }
    }
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "IPC payload exceeds maximum size.",
        ));
    }
    stream.write_all(payload.as_bytes())?;
    stream.flush()?;
    Ok(true)
}

fn parse_message(buf: &str, expected_token: &str) -> Option<Vec<PathBuf>> {
    let mut lines = buf.lines();
    let token = lines.next()?;
    if token != expected_token {
        return None;
    }
    let mut paths = Vec::new();
    for line in lines {
        if line.is_empty() || line.chars().any(char::is_control) {
            continue;
        }
        let path = PathBuf::from(line);
        if path.is_absolute() {
            paths.push(path);
        }
    }
    Some(paths)
}

fn generate_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{:x}", std::process::id(), nanos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "fmm-ipc-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn forwards_authenticated_absolute_paths_and_rejects_bad_tokens() {
        let scratch = Scratch::new();
        let server = IpcServer::start(scratch.0.clone()).unwrap();
        let mod_zip = scratch.0.join("example.zip");

        assert!(
            try_send_paths(&scratch.0, &[mod_zip.clone(), PathBuf::from("relative.zip")]).unwrap()
        );
        let received = server.poll_paths();
        assert_eq!(received, vec![mod_zip]);
        assert!(parse_message("wrong-token\nC:\\foo.zip\n", &server.token).is_none());
    }
}
