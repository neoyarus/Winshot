use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};

use super::*;
use crate::payload::Payload;
use crate::secrets::MemorySecretStore;
use crate::testing::{FakeTransport, Seen, parse_form, reply};

const LINK: &str = "https://drive.google.com/file/d/generated-id/view";
const FOLDER: &str = r#"{"files":[{"id":"folder-id"}]}"#;
const IDS: &str = r#"{"ids":["generated-id"]}"#;
const FILES: &str = "/drive/v3/files";
const GENERATE: &str = "/drive/v3/files/generateIds";
const UPLOAD: &str = "/upload/drive/v3/files";

fn drive(server: impl Fn(Seen) -> Result<Response> + Send + Sync + 'static) -> Drive {
    Drive::new(
        Arc::new(FakeTransport(server)),
        Vault(Arc::new(MemorySecretStore::default())),
        Duration::ZERO,
    )
}

fn signed_in(
    expired: bool,
    server: impl Fn(Seen) -> Result<Response> + Send + Sync + 'static,
) -> Drive {
    let drive = drive(server);
    let expiry = now() + if expired { -60.0 } else { 3600.0 };
    let tokens =
        json!({"accessToken": "fixture-access", "refreshToken": "refresh+a&b=c", "expiry": expiry});
    drive
        .0
        .vault
        .set(DRIVE_TOKENS, &tokens.to_string())
        .unwrap();
    drive
}

fn put_with(
    drive: &Drive,
    folder: &str,
    file: Upload,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(f64),
) -> Result<String> {
    drive.upload(folder, file, std::env::temp_dir(), cancel, progress)
}

fn put(drive: &Drive, data: &str) -> Result<String> {
    let file = Upload::bytes(data.as_bytes(), "clip.mp4", "video/mp4");
    put_with(drive, "", file, &CancelToken::new(), &mut |_| {})
}

fn saved(drive: &Drive) -> String {
    drive
        .0
        .vault
        .get(DRIVE_TOKENS)
        .unwrap()
        .map(|json| json.to_string())
        .unwrap_or_default()
}

fn boundary(request: &Seen) -> String {
    let content_type = request.header("content-type").unwrap();
    let (kind, boundary) = content_type.split_once("; boundary=").unwrap();
    assert_eq!(kind, "multipart/related");
    boundary.into()
}

fn metadata(request: &Seen) -> Value {
    let text = request.text();
    let start = text.find("\r\n\r\n").unwrap() + 4;
    let end = start
        + text[start..]
            .find(&format!("\r\n--{}", boundary(request)))
            .unwrap();
    serde_json::from_str(&text[start..end]).unwrap()
}

#[test]
fn uploads_go_to_the_configured_folder_or_lowercase_winshot() {
    for (configured, expected, escaped) in [
        ("", "winshot", "winshot"),
        ("   ", "winshot", "winshot"),
        (" Shots ", "Shots", "Shots"),
        (r"Bo's \ pics", r"Bo's \ pics", r"Bo\'s \\ pics"),
    ] {
        let drive = signed_in(false, move |request| {
            match (request.method, request.path()) {
                ("GET", FILES) => {
                    assert_eq!(
                        request.query("q").unwrap(),
                        format!("name='{escaped}' and mimeType='{FOLDER_TYPE}' and trashed=false")
                    );
                    reply(200, r#"{"files":[]}"#)
                }
                ("POST", FILES) => {
                    let body: Value = serde_json::from_slice(&request.body).unwrap();
                    assert_eq!(body, json!({"name": expected, "mimeType": FOLDER_TYPE}));
                    reply(200, r#"{"id":"folder-id"}"#)
                }
                ("GET", GENERATE) => reply(200, IDS),
                ("POST", UPLOAD) => {
                    assert_eq!(request.query("uploadType").as_deref(), Some("multipart"));
                    assert_eq!(
                        metadata(&request),
                        json!({"id": "generated-id", "name": "shot \"1\".png", "parents": ["folder-id"]})
                    );
                    assert!(
                        request
                            .text()
                            .contains("Content-Type: image/png\r\n\r\npng\r\n")
                    );
                    reply(200, r#"{"id":"generated-id"}"#)
                }
                other => panic!("{other:?}"),
            }
        });
        let file = Upload::bytes(&b"png"[..], "shot \"1\".png", "image/png");
        assert_eq!(
            put_with(&drive, configured, file, &CancelToken::new(), &mut |_| {}).unwrap(),
            LINK
        );
    }
}

#[test]
fn a_retry_keeps_owned_bytes_and_the_generated_id_after_the_source_is_deleted() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("source.mp4");
    std::fs::write(&path, "original video bytes").unwrap();
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let (seen, source) = (attempts.clone(), path.clone());
    let drive = signed_in(false, move |request| match request.path() {
        FILES => reply(200, FOLDER),
        GENERATE => reply(200, IDS),
        UPLOAD => {
            assert!(request.text().contains("original video bytes"));
            assert!(request.text().contains("generated-id"));
            let mut seen = seen.lock().unwrap();
            seen.push(request.body);
            if seen.len() == 1 {
                std::fs::remove_file(&source).unwrap();
                return Err(Error::Network("fixture lost response".into()));
            }
            reply(409, "")
        }
        other => panic!("{other}"),
    });
    let file = Upload::file(&path);
    assert!(matches!(file.payload, Payload::File(_)));
    let temp = scratch.path().join("temp");
    let link = drive.upload("", file, temp.clone(), &CancelToken::new(), &mut |_| {});
    assert_eq!(link.unwrap(), LINK);
    let attempts = attempts.lock().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0], attempts[1]);
}

#[test]
fn server_errors_are_retried_three_times_and_a_first_conflict_is_an_error() {
    for (status, expected_attempts) in [(503, 3), (409, 1), (403, 1), (404, 1)] {
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let drive = signed_in(false, move |request| match request.path() {
            FILES => reply(200, FOLDER),
            GENERATE => reply(200, IDS),
            _ => {
                count.fetch_add(1, Ordering::SeqCst);
                reply(status, r#"{"error":{"message":"fixture reason"}}"#)
            }
        });
        let error = put(&drive, "video").unwrap_err();
        assert_eq!(error.to_string(), format!("fixture reason (HTTP {status})"));
        assert_eq!(attempts.load(Ordering::SeqCst), expected_attempts);
    }
}

#[test]
fn a_missing_folder_is_looked_up_again_next_time() {
    let searches = Arc::new(AtomicUsize::new(0));
    let count = searches.clone();
    let drive = signed_in(false, move |request| match request.path() {
        FILES => {
            count.fetch_add(1, Ordering::SeqCst);
            reply(200, FOLDER)
        }
        GENERATE => reply(200, IDS),
        _ if count.load(Ordering::SeqCst) == 1 && request.text().contains("gone") => reply(404, ""),
        _ => reply(200, r#"{"id":"generated-id"}"#),
    });
    put(&drive, "first").unwrap();
    assert!(put(&drive, "gone").is_err());
    put(&drive, "again").unwrap();
    put(&drive, "cached").unwrap();
    assert_eq!(searches.load(Ordering::SeqCst), 2);
}

#[test]
fn refresh_escapes_reserved_characters_and_a_failed_one_saves_nothing() {
    let drive = signed_in(true, |request| {
        assert_eq!(request.url, TOKEN_URL);
        assert_eq!(
            request.header("content-type"),
            Some("application/x-www-form-urlencoded")
        );
        assert!(request.text().contains("refresh_token=refresh%2Ba%26b%3Dc"));
        reply(401, r#"{"access_token":"must-not-be-saved"}"#)
    });
    assert!(matches!(
        put(&drive, "video"),
        Err(Error::Http { status: 401, .. })
    ));
    assert!(!saved(&drive).contains("must-not-be-saved"));
}

#[test]
fn a_revoked_sign_in_asks_to_sign_in_again() {
    let drive = signed_in(true, |_| {
        reply(
            400,
            r#"{"error":"invalid_grant","error_description":"Token has been revoked."}"#,
        )
    });
    assert!(matches!(put(&drive, "video"), Err(Error::SignInExpired)));
}

#[test]
fn a_rejected_upload_token_is_refreshed_and_the_same_body_sent_again() {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let refreshes = Arc::new(AtomicUsize::new(0));
    let (seen, count) = (attempts.clone(), refreshes.clone());
    let drive = signed_in(false, move |request| match request.path() {
        "/token" => {
            count.fetch_add(1, Ordering::SeqCst);
            reply(200, r#"{"access_token":"renewed-token","expires_in":3600}"#)
        }
        FILES => reply(200, FOLDER),
        GENERATE => reply(200, IDS),
        _ => {
            let mut seen = seen.lock().unwrap();
            let (token, answer) = if seen.is_empty() {
                ("Bearer fixture-access", reply(401, ""))
            } else {
                (
                    "Bearer renewed-token",
                    reply(200, r#"{"id":"generated-id"}"#),
                )
            };
            assert_eq!(request.header("authorization"), Some(token));
            seen.push(request.body);
            answer
        }
    });
    assert_eq!(put(&drive, "same bytes").unwrap(), LINK);
    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    let attempts = attempts.lock().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0], attempts[1]);
    assert!(saved(&drive).contains("renewed-token"));
    assert!(saved(&drive).contains("refresh+a&b=c"));
    let raw = drive.0.vault.0.load(DRIVE_TOKENS).unwrap().unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("renewed-token"));
}

#[test]
fn a_token_rejected_before_the_upload_is_refreshed_too() {
    let drive = signed_in(false, |request| match request.path() {
        "/token" => reply(200, r#"{"access_token":"renewed-token"}"#),
        _ if request.header("authorization") == Some("Bearer fixture-access") => reply(401, ""),
        FILES => reply(200, FOLDER),
        GENERATE => reply(200, IDS),
        _ => reply(200, r#"{"id":"generated-id"}"#),
    });
    assert_eq!(put(&drive, "video").unwrap(), LINK);
}

/// A server that reports each request and then waits until told to answer.
fn blocked(
    expired: bool,
    answer: &'static str,
) -> (Drive, Receiver<String>, std::sync::mpsc::Sender<()>) {
    let (entered, entries) = channel();
    let (release, gate) = channel::<()>();
    let gate = Mutex::new(gate);
    let drive = signed_in(expired, move |request| {
        entered.send(request.path().to_string()).unwrap();
        let _ = gate.lock().unwrap().recv();
        reply(200, answer)
    });
    (drive, entries, release)
}

#[test]
fn signing_out_during_a_lookup_or_refresh_stops_the_upload_for_good() {
    for (expired, path, answer) in [
        (
            true,
            "/token",
            r#"{"access_token":"obsolete-access","expires_in":3600}"#,
        ),
        (false, FILES, r#"{"files":[{"id":"old-account-folder"}]}"#),
    ] {
        let (drive, entries, release) = blocked(expired, answer);
        let uploading = drive.clone();
        let upload = std::thread::spawn(move || put(&uploading, "video"));
        let wait = Duration::from_secs(5);
        assert_eq!(entries.recv_timeout(wait).unwrap(), path);
        drive.sign_out().unwrap();
        assert!(matches!(upload.join().unwrap(), Err(Error::AccountChanged)));
        release.send(()).unwrap();
        // No second request, and the late answer is not saved.
        assert!(entries.recv_timeout(Duration::from_millis(200)).is_err());
        assert!(!drive.is_signed_in());
        assert_eq!(saved(&drive), "");
    }
}

#[test]
fn cancelling_returns_at_once_while_the_server_is_silent() {
    let (drive, entries, release) = blocked(false, FOLDER);
    let cancel = CancelToken::new();
    let (uploading, token) = (drive.clone(), cancel.clone());
    let upload = std::thread::spawn(move || {
        let file = Upload::bytes(&b"video"[..], "clip.mp4", "video/mp4");
        put_with(&uploading, "", file, &token, &mut |_| {})
    });
    let wait = Duration::from_secs(5);
    entries.recv_timeout(wait).unwrap();
    cancel.cancel();
    assert!(matches!(upload.join().unwrap(), Err(Error::Cancelled)));
    release.send(()).unwrap();
    assert!(entries.recv_timeout(Duration::from_millis(200)).is_err());
    assert!(drive.is_signed_in());
}

#[test]
fn concurrent_uploads_share_one_refresh_and_folder_but_keep_their_own_bodies() {
    #[derive(Default)]
    struct Counts {
        refreshes: AtomicUsize,
        searches: AtomicUsize,
        creates: AtomicUsize,
        ids: AtomicUsize,
    }
    let counts = Arc::new(Counts::default());
    let count = counts.clone();
    let drive = signed_in(true, move |request| {
        // Gives the other upload time to arrive at the same step.
        std::thread::sleep(Duration::from_millis(20));
        match (request.method, request.path()) {
            (_, "/token") => {
                count.refreshes.fetch_add(1, Ordering::SeqCst);
                reply(200, r#"{"access_token":"renewed-token","expires_in":3600}"#)
            }
            ("GET", FILES) => {
                count.searches.fetch_add(1, Ordering::SeqCst);
                reply(200, r#"{"files":[]}"#)
            }
            ("POST", FILES) => {
                count.creates.fetch_add(1, Ordering::SeqCst);
                reply(200, r#"{"id":"folder-id"}"#)
            }
            (_, GENERATE) => {
                let id = count.ids.fetch_add(1, Ordering::SeqCst);
                reply(200, &json!({"ids": [format!("id-{id}")]}).to_string())
            }
            _ => {
                let data = metadata(&request);
                assert_eq!(data["parents"][0], "folder-id");
                let name = data["name"].as_str().unwrap();
                assert!(request.text().contains(&format!("bytes of {name}")));
                reply(200, &json!({"id": data["id"]}).to_string())
            }
        }
    });
    let uploads: Vec<_> = ["first.mp4", "second.mp4"]
        .into_iter()
        .map(|name| {
            let drive = drive.clone();
            std::thread::spawn(move || {
                let data = format!("bytes of {name}").into_bytes();
                let mut progress = Vec::new();
                let link = put_with(
                    &drive,
                    "",
                    Upload::bytes(data, name, "video/mp4"),
                    &CancelToken::new(),
                    &mut |value| progress.push(value),
                )
                .unwrap();
                assert_eq!(progress, [1.0]);
                link
            })
        })
        .collect();
    let links: Vec<_> = uploads
        .into_iter()
        .map(|upload| upload.join().unwrap())
        .collect();
    assert_ne!(links[0], links[1]);
    assert_eq!(counts.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(counts.searches.load(Ordering::SeqCst), 1);
    assert_eq!(counts.creates.load(Ordering::SeqCst), 1);
}

/// Plays the browser: opens an address on the loopback listener and returns the raw answer.
fn browse(redirect: &str, target: &str) -> String {
    let address = redirect
        .strip_prefix("http://")
        .unwrap()
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(address).unwrap();
    let cookies = "x".repeat(10_000);
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: {address}\r\nCookie: {cookies}\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn sign_in_checks_state_and_exchanges_the_matching_pkce_verifier() {
    let (sender, token_request) = channel();
    let drive = drive(move |request| {
        if request.url == EMAIL_URL {
            assert_eq!(
                request.header("authorization"),
                Some("Bearer fixture-access")
            );
            return reply(200, r#"{"email":"fixture@example.org"}"#);
        }
        assert_eq!(request.url, TOKEN_URL);
        sender.send(request.text()).unwrap();
        reply(
            200,
            r#"{"access_token":"fixture-access","refresh_token":"private","expires_in":3600}"#,
        )
    });
    let (opened, address) = channel();
    let browser = std::thread::spawn(move || {
        let address: String = address.recv().unwrap();
        let (base, query) = address.split_once('?').unwrap();
        assert_eq!(base, AUTH_URL);
        let value = |name| parse_form(query, name).unwrap();
        assert_eq!(value("client_id"), CLIENT_ID);
        assert_eq!(value("response_type"), "code");
        assert_eq!(value("access_type"), "offline");
        assert_eq!(value("prompt"), "consent");
        assert_eq!(value("code_challenge_method"), "S256");
        assert_eq!(value("scope"), SCOPE);
        let redirect = value("redirect_uri");
        assert!(redirect.starts_with("http://127.0.0.1:") && redirect.ends_with('/'));
        for target in ["/?code=wrong&state=invalid", "/favicon.ico", "/?code=wrong"] {
            assert!(browse(&redirect, target).starts_with("HTTP/1.1 400 "));
        }
        let answer = browse(
            &redirect,
            &format!("/?code=fixture%2Bcode&state={}", value("state")),
        );
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(answer.ends_with("\r\n\r\nGoogle Drive"));
        (redirect, value("code_challenge"))
    });
    drive
        .sign_in(&CancelToken::new(), |url| {
            opened.send(url.to_string()).unwrap();
            Ok(())
        })
        .unwrap();
    let (redirect, challenge) = browser.join().unwrap();
    let form = token_request.recv().unwrap();
    let value = |name| parse_form(&form, name).unwrap();
    assert_eq!(value("code"), "fixture+code");
    assert_eq!(value("redirect_uri"), redirect);
    assert_eq!(value("grant_type"), "authorization_code");
    assert_eq!(value("client_secret"), CLIENT_SECRET);
    assert_eq!(
        base64_url(&Sha256::digest(value("code_verifier"))),
        challenge
    );
    assert!(drive.is_signed_in());
    assert!(saved(&drive).contains("private"));
    assert_eq!(drive.email().as_deref(), Some("fixture@example.org"));
    drive.sign_out().unwrap();
    assert!(!drive.is_signed_in());
    assert_eq!(drive.email(), None);
}

#[test]
fn declined_sign_in_keeps_the_existing_one() {
    let drive = signed_in(false, |_| panic!("nothing may be sent"));
    let mut browser = None;
    let result = drive.sign_in(&CancelToken::new(), |url| {
        let query = url.split_once('?').unwrap().1;
        let redirect = parse_form(query, "redirect_uri").unwrap();
        let state = parse_form(query, "state").unwrap();
        browser = Some(std::thread::spawn(move || {
            browse(&redirect, &format!("/?error=access_denied&state={state}"))
        }));
        Ok(())
    });
    assert!(matches!(result, Err(Error::SignInDeclined)));
    assert!(browser.unwrap().join().unwrap().starts_with("HTTP/1.1 200"));
    assert!(drive.is_signed_in());
}

#[test]
fn sign_in_can_be_cancelled_replaced_or_fail_to_open_a_browser() {
    let drive = drive(|_| panic!("nothing may be sent"));
    let cancel = CancelToken::new();
    let result = drive.sign_in(&cancel, |_| {
        cancel.cancel();
        Ok(())
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    let result = drive.sign_in(&CancelToken::new(), |_| drive_sign_out(&drive));
    assert!(matches!(result, Err(Error::AccountChanged)));
    let result = drive.sign_in(&CancelToken::new(), |_| Err(io::Error::other("no browser")));
    assert!(matches!(result, Err(Error::System(_))));
    assert!(!drive.is_signed_in());
}

fn drive_sign_out(drive: &Drive) -> io::Result<()> {
    drive.sign_out().map_err(io::Error::other)
}

#[test]
fn waiting_for_the_browser_ends_at_the_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let result = receive_code(&listener, "state", Instant::now(), &Scope::default());
    assert!(matches!(result, Err(Error::SignInTimedOut)));
}
