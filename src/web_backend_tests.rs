//! The real `curl.exe` against the stand-in for Nexus Mods and GitHub, on a port of this PC.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use fablex_mods_app::online::mock::{Asked, MockSites, Trouble, GOOD_KEY};
use fablex_mods_app::online::web::{Secret, Site};

use super::*;

/// Answers requests until the test ends.
fn serve(sites: MockSites) -> CurlWeb {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let sites = sites.clone();
            std::thread::spawn(move || answer(&sites, stream));
        }
    });
    CurlWeb { test_port: Some(port) }
}

fn answer(sites: &MockSites, mut stream: TcpStream) {
    let mut lines = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    lines.read_line(&mut first).unwrap();
    let mut asked = Asked {
        url: first.split(' ').nth(1).unwrap().trim_start_matches('/').to_owned(),
        ..Asked::default()
    };
    let mut length = 0;
    loop {
        let mut line = String::new();
        lines.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim().split_once(": ") else { break };
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "content-length" => length = value.parse().unwrap(),
            "range" => {
                asked.from_byte = value.trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap();
            }
            _ => {}
        }
        asked.headers.push((name, value.to_owned()));
    }
    if length > 0 {
        let mut form = vec![0; length];
        lines.read_exact(&mut form).unwrap();
        asked.form = Some(String::from_utf8(form).unwrap());
    }
    let stops = asked.url.contains("nexus-cdn") && sites.state().trouble == Trouble::BreaksOff;
    let (status, headers, body) = sites.answer(&asked);
    let _ = write!(stream, "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (name, value) in headers.into_iter().filter(|(n, _)| n != "content-length") {
        let _ = write!(stream, "{name}: {value}\r\n");
    }
    let _ = write!(stream, "\r\n");
    let end = if stops { body.len() / 2 } else { body.len() };
    let _ = stream.write_all(&body[..end]);
}

#[derive(Default)]
struct Got(Option<WebHead>, Vec<u8>);

impl Receiver for Got {
    fn head(&mut self, head: &WebHead) -> Result<(), WebError> {
        assert!(self.0.is_none() && self.1.is_empty());
        self.0 = Some(head.clone());
        Ok(())
    }
    fn data(&mut self, bytes: &[u8]) -> Result<(), WebError> {
        self.1.extend_from_slice(bytes);
        Ok(())
    }
}

fn send(web: &CurlWeb, request: &WebRequest) -> (Result<(), WebError>, u16, Vec<u8>) {
    let mut got = Got::default();
    let result = web.send(request, &CancelFlag::default(), &mut got);
    (result, got.0.map_or(0, |h| h.status), got.1)
}

fn signed(path: &str, key: &str) -> WebRequest {
    WebRequest::get(Site::NexusApi, &format!("https://api.nexusmods.com/v1/{path}"))
        .and_then(|r| r.header("Application-Name", &Secret::new("Fable Mod Manager")))
        .and_then(|r| r.header("Application-Version", &Secret::new(env!("CARGO_PKG_VERSION"))))
        .and_then(|r| r.header("apikey", &Secret::new(key)))
        .unwrap()
}

#[test]
fn headers_forms_and_answers_go_through_curl_unchanged() {
    let sites = MockSites::new();
    let web = serve(sites.clone());
    let (result, status, body) = send(&web, &signed("users/validate.json", GOOD_KEY));
    assert_eq!((result, status), (Ok(()), 200));
    assert!(String::from_utf8(body).unwrap().contains("Tester"));
    // Quotes and backslashes cannot end the header or add a setting for curl.
    let evil = format!("{GOOD_KEY}\" \\ output = C:/x");
    assert_eq!(send(&web, &signed("users/validate.json", &evil)).1, 401);
    let token = WebRequest::get(Site::NexusAccounts, "https://users.nexusmods.com/oauth/token").unwrap();
    let fields = [("grant_type", "authorization_code"), ("client_id", "test-client"), ("code", "@C:/x")];
    assert_eq!(send(&web, &token.form(&fields)).1, 400);
}

#[test]
fn a_redirect_is_reported_and_not_followed() {
    let sites = MockSites::new();
    let web = serve(sites.clone());
    let ask = WebRequest::get(Site::GitHubFiles, "https://github.com/me/roads/x[1].zip").unwrap();
    let (result, status, body) = send(&web, &ask);
    assert_eq!((result, status, body.as_slice()), (Ok(()), 302, b"moved".as_slice()));
    assert_eq!(sites.state().asked.len(), 1);
}

#[test]
fn a_broken_connection_and_a_missing_one_are_told_apart_from_answers() {
    let sites = MockSites::new();
    sites.add_file(1, 2, "1", &[5; 300_000]);
    let web = serve(sites.clone());
    let file = WebRequest::get(Site::NexusFiles, "https://files.nexus-cdn.com/1/2/a.zip").unwrap();
    let (result, status, body) = send(&web, &file);
    assert_eq!((result, status, body.len()), (Ok(()), 200, 300_000));
    sites.state().trouble = Trouble::BreaksOff;
    let (result, _, body) = send(&web, &file);
    assert_eq!((result, body.len()), (Err(WebError::Offline), 150_000));
    let nobody = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    assert_eq!(send(&CurlWeb { test_port: Some(nobody) }, &file).0, Err(WebError::Offline));
}

#[test]
fn cancelling_ends_a_request_that_never_answers() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let web = CurlWeb { test_port: Some(listener.local_addr().unwrap().port()) };
    let cancel = CancelFlag::default();
    let stop = cancel.clone();
    std::thread::spawn(move || {
        let _held = listener.accept();
        stop.cancel();
        std::thread::sleep(Duration::from_secs(30));
    });
    let start = std::time::Instant::now();
    let result = web.send(&signed("users/validate.json", GOOD_KEY), &cancel, &mut Got::default());
    assert_eq!(result, Err(WebError::Cancelled));
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn no_secret_is_on_the_command_line_and_only_https_is_allowed() {
    let web = CurlWeb::default();
    let args = web.args(&signed("users/validate.json?key=pass", GOOD_KEY));
    assert_eq!(args[0], "--disable");
    let proto = args.iter().position(|a| *a == "--proto").unwrap();
    assert_eq!(args[proto + 1], "=https");
    assert!(!args.iter().any(|a| a.contains(GOOD_KEY) || a.contains("pass") || a.contains("--location")));
}
