//! Sign-in through the browser, for when Nexus Mods has registered the app.
//!
//! This is OAuth 2.0 with PKCE and an answer to a port on this PC (RFC 8252), as Nexus's own
//! Vortex does it. The app never sees the password, and there is nothing secret in the app.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant, SystemTime};

use fablex_install::SourceUrl;
use serde::Deserialize;

use super::nexus::{shown, Account, NexusError};
use super::nxm::decode;
use super::web::{encode, read_text, Secret, Site, Web, WebRequest};
use crate::fableext_setup::CancelFlag;
use crate::updater::sha256_bytes;

const AUTHORIZE: &str = "https://users.nexusmods.com/oauth/authorize";
const TOKEN: &str = "https://users.nexusmods.com/oauth/token";
const USER: &str = "https://users.nexusmods.com/oauth/userinfo";

/// How long the page in the browser may stay open.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// What Nexus gives after signing in.
#[derive(Debug, Clone)]
pub(crate) struct Tokens {
    pub(crate) access: Secret,
    pub(crate) access_until: SystemTime,
    pub(crate) refresh: Secret,
}

fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for group in bytes.chunks(3) {
        let n = group.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - group.len()));
        for i in 0..=group.len() {
            out.push(char::from(LETTERS[(n >> (18 - 6 * i)) as usize & 63]));
        }
    }
    out
}

fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Windows gave no random numbers.".to_owned())?;
    Ok(base64url(&bytes))
}

/// A sign-in that waits for the browser.
pub(crate) struct SignIn {
    listener: TcpListener,
    client_id: String,
    redirect: String,
    state: String,
    verifier: Secret,
    /// The page to open.
    pub(crate) page: SourceUrl,
}

impl SignIn {
    pub(crate) fn begin(client_id: &str) -> Result<Self, String> {
        let cannot = |e| format!("The sign-in could not wait for the browser: {e}");
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(cannot)?;
        listener.set_nonblocking(true).map_err(cannot)?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr().map_err(cannot)?.port());
        let (state, verifier) = (random()?, random()?);
        let challenge = base64url(&sha256_bytes(verifier.as_bytes()));
        let page = format!(
            "{AUTHORIZE}?response_type=code&scope={}&code_challenge_method=S256&client_id={}&redirect_uri={}&state={state}&code_challenge={challenge}",
            encode("openid profile"),
            encode(client_id),
            encode(&redirect),
        );
        let page = SourceUrl::parse(&page).map_err(|e| e.to_string())?;
        Ok(Self {
            listener,
            client_id: client_id.to_owned(),
            redirect,
            state,
            verifier: Secret::new(verifier),
            page,
        })
    }

    /// Waits for the answer of the browser and trades it for tokens.
    pub(crate) fn finish(self, web: &dyn Web, cancel: &CancelFlag) -> Result<Tokens, NexusError> {
        let start = Instant::now();
        let code = loop {
            if cancel.is_cancelled() || start.elapsed() > PATIENCE {
                return Err(NexusError::Web(super::web::WebError::Cancelled));
            }
            match self.listener.accept() {
                Ok((stream, _)) => match answer(stream, &self.state) {
                    Some(Ok(code)) => break code,
                    Some(Err(())) => return Err(NexusError::SignIn),
                    // Somebody else at this port.
                    None => {}
                },
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => return Err(NexusError::BadAnswer),
            }
        };
        tokens(
            web,
            cancel,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &self.client_id),
                ("redirect_uri", &self.redirect),
                ("code", code.reveal()),
                ("code_verifier", self.verifier.reveal()),
            ],
        )
    }
}

/// Reads one visit of the browser. `None` when it does not belong to this sign-in.
fn answer(mut stream: TcpStream, state: &str) -> Option<Result<Secret, ()>> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let mut piece = [0u8; 2048];
    while buf.len() < 16 * 1024 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut piece) {
            Ok(n @ 1..) => buf.extend_from_slice(&piece[..n]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let query = text
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("GET /"))
        .and_then(|l| l.split(' ').next())
        .and_then(|l| l.split_once('?'))
        .map_or("", |(_, q)| q);
    let field = |name: &str| {
        query.split('&').find_map(|p| p.split_once('=').filter(|(n, _)| *n == name)).and_then(|(_, v)| decode(v))
    };
    let result = if field("state").as_deref() == Some(state) {
        Some(field("code").filter(|c| !c.is_empty()).map(Secret::new).ok_or(()))
    } else {
        None
    };
    let (status, said) = match result {
        Some(Ok(_)) => ("200 OK", "You are signed in. Go back to Fable Mod Manager."),
        Some(Err(())) => ("200 OK", "You are not signed in. Go back to Fable Mod Manager."),
        None => ("404 Not Found", "Nothing here."),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{said}",
        said.len()
    );
    result
}

/// Gets a new pass for requests, and the token for the next time.
pub(crate) fn renew(
    web: &dyn Web,
    client_id: &str,
    refresh: &Secret,
    cancel: &CancelFlag,
) -> Result<Tokens, NexusError> {
    let fields =
        [("grant_type", "refresh_token"), ("client_id", client_id), ("refresh_token", refresh.reveal())];
    tokens(web, cancel, &fields)
}

fn tokens(web: &dyn Web, cancel: &CancelFlag, fields: &[(&str, &str)]) -> Result<Tokens, NexusError> {
    #[derive(Deserialize)]
    struct Reply {
        access_token: String,
        refresh_token: String,
        #[serde(default)]
        expires_in: u64,
    }
    let request = WebRequest::get(Site::NexusAccounts, TOKEN)?.form(fields);
    let (head, body) = read_text(web, &request, cancel)?;
    match head.status {
        200 => {}
        400 | 401 | 403 => return Err(NexusError::SignIn),
        status => return Err(NexusError::Server(status)),
    }
    let reply: Reply = serde_json::from_str(&body).map_err(|_| NexusError::BadAnswer)?;
    if reply.access_token.is_empty() || reply.refresh_token.is_empty() {
        return Err(NexusError::BadAnswer);
    }
    Ok(Tokens {
        access: Secret::new(reply.access_token),
        // A minute early, so that it does not end on the way.
        access_until: SystemTime::now()
            + Duration::from_secs(reply.expires_in.clamp(60, 30 * 24 * 3600) - 60),
        refresh: Secret::new(reply.refresh_token),
    })
}

/// Whose tokens these are.
pub(crate) fn account(web: &dyn Web, access: &Secret, cancel: &CancelFlag) -> Result<Account, NexusError> {
    #[derive(Deserialize)]
    struct User {
        sub: String,
        name: String,
        #[serde(default)]
        membership_roles: Vec<String>,
    }
    let bearer = Secret::new(format!("Bearer {}", access.reveal()));
    let request = WebRequest::get(Site::NexusAccounts, USER)?.header("Authorization", &bearer)?;
    let (head, body) = read_text(web, &request, cancel)?;
    match head.status {
        200 => {}
        401 | 403 => return Err(NexusError::SignIn),
        status => return Err(NexusError::Server(status)),
    }
    let user: User = serde_json::from_str(&body).map_err(|_| NexusError::BadAnswer)?;
    Ok(Account {
        user_id: user.sub.parse().map_err(|_| NexusError::BadAnswer)?,
        name: shown(&user.name, 60),
        is_premium: user.membership_roles.iter().any(|r| matches!(r.as_str(), "premium" | "lifetimepremium")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_the_one_from_the_standard() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            base64url(&sha256_bytes(verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!((base64url(b"a").as_str(), base64url(b"ab").as_str()), ("YQ", "YWI"));
        assert_eq!(random().unwrap().len(), 43);
        assert_ne!(random(), random());
    }

    #[test]
    fn an_answer_for_somebody_else_is_ignored() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let visit = |line: &str| {
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            write!(client, "{line}\r\nHost: x\r\n\r\n").unwrap();
            let got = answer(listener.accept().unwrap().0, "right").map(|r| r.map(|c| c.reveal().to_owned()));
            let mut said = String::new();
            client.read_to_string(&mut said).unwrap();
            assert_eq!(said.starts_with("HTTP/1.1 200"), got.is_some());
            got
        };
        assert_eq!(visit("GET /?code=a%2Fb&state=right HTTP/1.1"), Some(Ok("a/b".to_owned())));
        assert_eq!(visit("GET /?error=access_denied&state=right HTTP/1.1"), Some(Err(())));
        for other in ["GET /?code=a&state=wrong HTTP/1.1", "GET /?code=a HTTP/1.1", "POST /?code=a&state=right HTTP/1.1", ""] {
            assert_eq!(visit(other), None, "{other}");
        }
    }
}
