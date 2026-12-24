use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::cancel::{self, CancelToken, Reporter, Scope};
use crate::encode::{base64_url, escape, form, hex, random};
use crate::payload::{Body, Upload};
use crate::secrets::{DRIVE_EMAIL, DRIVE_TOKENS, Vault, lock};
use crate::transport::{Request, Response, Transport, send};
use crate::{Error, Result};

/// Used when no folder name is configured.
pub const DEFAULT_FOLDER_NAME: &str = "winshot";

// Winshot's own Google OAuth client ("Desktop app" type). For installed apps Google treats the client
// secret as non-confidential: it ships inside the app, and RFC 8252 with PKCE protects the flow.
const CLIENT_ID: &str = "1084802141663-ktt5cuolt1h2l3jl62ecjs09cjad8934.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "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";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.file email";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const EMAIL_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
const FILES_URL: &str = "https://www.googleapis.com/drive/v3/files";
const UPLOAD_URL: &str = "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart";
const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const API_TIMEOUT: Duration = Duration::from_secs(60);
const EMAIL_TIMEOUT: Duration = Duration::from_secs(15);
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
const BROWSER_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_BROWSER_REQUEST_BYTES: usize = 64 * 1024;
const ATTEMPTS: u32 = 3;

/// The C# app's saved format.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Tokens {
    #[serde(alias = "accessToken")]
    access_token: Option<String>,
    #[serde(alias = "refreshToken")]
    refresh_token: Option<String>,
    /// Unix time in seconds.
    #[serde(alias = "expiry")]
    expiry: Option<f64>,
}

/// One signed-in session. Signing in or out replaces it, which stops everything the old one started.
#[derive(Default)]
struct Account {
    ended: CancelToken,
    /// Held during a token refresh, so uploads running together share one.
    refresh: Mutex<()>,
    /// The last used folder's name and ID. Held during a lookup for the same reason.
    folder: Mutex<Option<(String, String)>>,
}

#[derive(Clone)]
pub(crate) struct Drive(Arc<Inner>);

struct Inner {
    transport: Arc<dyn Transport>,
    vault: Vault,
    retry_delay: Duration,
    account: Mutex<Arc<Account>>,
}

impl Drive {
    pub fn new(transport: Arc<dyn Transport>, vault: Vault, retry_delay: Duration) -> Self {
        Self(Arc::new(Inner {
            transport,
            vault,
            retry_delay,
            account: Mutex::default(),
        }))
    }

    pub fn is_signed_in(&self) -> bool {
        matches!(self.0.tokens(), Ok(tokens) if has_text(&tokens.refresh_token))
    }

    pub fn email(&self) -> Option<String> {
        let email = self.0.vault.get(DRIVE_EMAIL).ok().flatten()?;
        Some(email.to_string())
    }

    /// Ends the current account. The returned lock also guards the saved tokens.
    fn reset(&self) -> MutexGuard<'_, Arc<Account>> {
        let mut account = lock(&self.0.account);
        account.ended.cancel();
        *account = Arc::default();
        account
    }

    pub fn sign_out(&self) -> Result<()> {
        let _account = self.reset();
        self.0.vault.remove(DRIVE_TOKENS)?;
        self.0.vault.remove(DRIVE_EMAIL)
    }

    pub fn sign_in(
        &self,
        cancel: &CancelToken,
        open_browser: impl FnOnce(&str) -> io::Result<()>,
    ) -> Result<()> {
        let deadline = Instant::now() + SIGN_IN_TIMEOUT;
        let account = self.reset().clone();
        let session = self.session(account, cancel);
        let listener = TcpListener::bind("127.0.0.1:0").map_err(Error::System)?;
        listener.set_nonblocking(true).map_err(Error::System)?;
        let port = listener.local_addr().map_err(Error::System)?.port();
        let redirect = format!("http://127.0.0.1:{port}/");
        let verifier = Zeroizing::new(base64_url(&random::<32>()));
        let state = base64_url(&random::<32>());
        let query = form(&[
            ("client_id", CLIENT_ID),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            (
                "code_challenge",
                &base64_url(&Sha256::digest(verifier.as_bytes())),
            ),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
            ("state", &state),
        ]);
        session.scope.check()?;
        open_browser(&format!("{AUTH_URL}?{query}")).map_err(Error::System)?;

        let scope = session.scope.clone();
        cancel::run(&scope, &mut |_| {}, move |_| {
            let code = receive_code(&listener, &state, deadline, &session.scope)?;
            drop(listener);
            let response = session.request_tokens(&[
                ("code", &code),
                ("redirect_uri", &redirect),
                ("grant_type", "authorization_code"),
                ("code_verifier", &verifier),
            ])?;
            let response = parse(&response)?;
            let access = session.save_tokens(&response, None, true)?;
            // Signed in either way. Settings shows a plain "Signed in" without the address.
            let _ = session.save_email(&access);
            Ok(())
        })
    }

    pub fn upload(
        &self,
        folder: &str,
        file: Upload,
        temp_dir: PathBuf,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(f64),
    ) -> Result<String> {
        if !self.is_signed_in() {
            // Tell a damaged credential file apart from a missing sign-in.
            self.0.tokens()?;
            return Err(Error::NotSignedIn);
        }
        let account = lock(&self.0.account).clone();
        let session = self.session(account, cancel);
        let folder = match folder.trim() {
            "" => DEFAULT_FOLDER_NAME.to_string(),
            name => name.to_string(),
        };
        let scope = session.scope.clone();
        cancel::run(&scope, progress, move |report| {
            session.upload(&folder, &file, &temp_dir, report)
        })
    }

    fn session(&self, account: Arc<Account>, cancel: &CancelToken) -> Session {
        Session {
            drive: self.0.clone(),
            scope: Scope {
                user: cancel.clone(),
                account: Some(account.ended.clone()),
            },
            account,
        }
    }
}

impl Inner {
    fn tokens(&self) -> Result<Tokens> {
        let saved = self.vault.get(DRIVE_TOKENS)?;
        Ok(saved
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }
}

/// One operation, tied to the account it started with.
struct Session {
    drive: Arc<Inner>,
    account: Arc<Account>,
    scope: Scope,
}

impl Session {
    fn upload(
        &self,
        folder_name: &str,
        file: &Upload,
        temp_dir: &std::path::Path,
        report: Reporter,
    ) -> Result<String> {
        let body = Body::prepare(&file.payload, temp_dir, &self.scope)?;
        let folder = self.folder(folder_name)?;
        self.scope.check()?;
        let ids = self.api(
            "GET",
            format!("{FILES_URL}/generateIds?count=1&space=drive"),
            None,
        )?;
        let id = ids
            .get("ids")
            .and_then(|ids| ids.get(0)?.as_str())
            .filter(|id| !id.is_empty())
            .ok_or(Error::UnexpectedResponse("Drive returned no upload ID"))?;
        let metadata = json!({"id": id, "name": file.filename, "parents": [folder]}).to_string();
        let boundary = hex(&random::<16>());
        let body = body.related(&metadata, &file.mime_type, &boundary);
        let link = format!("https://drive.google.com/file/d/{}/view", escape(id));

        let mut rejected = None;
        for attempt in 1..=ATTEMPTS {
            let last = attempt == ATTEMPTS;
            let access = self.access_token(rejected.as_ref())?;
            let request = Request {
                method: "POST",
                url: UPLOAD_URL.into(),
                headers: vec![
                    authorization(&access),
                    (
                        "content-type",
                        format!("multipart/related; boundary={boundary}"),
                    ),
                ],
                body: Some((
                    body.reader(&self.scope, Some(report.clone()))?,
                    body.length(),
                )),
                timeout: UPLOAD_TIMEOUT,
            };
            let response = match send(&*self.drive.transport, &self.scope, request) {
                Err(Error::Network(_)) if !last => {
                    self.scope.sleep(self.drive.retry_delay * attempt)?;
                    continue;
                }
                result => result?,
            };
            self.scope.check()?;
            match response.status {
                401 if !last => {
                    rejected = Some(access);
                    continue;
                }
                // An earlier attempt arrived although its answer was lost.
                409 if attempt > 1 => return Ok(link),
                500.. if !last => {
                    self.scope.sleep(self.drive.retry_delay * attempt)?;
                    continue;
                }
                404 => {
                    let mut cached = lock(&self.account.folder);
                    if cached.as_ref().is_some_and(|(_, id)| *id == folder) {
                        *cached = None;
                    }
                }
                _ => {}
            }
            let result = parse(&response)?;
            if text(&result, "id") != Some(id) {
                return Err(Error::UnexpectedResponse(
                    "Upload returned an unexpected file ID",
                ));
            }
            return Ok(link);
        }
        unreachable!("the last attempt always returns")
    }

    /// Finds or creates the folder. Uploads that wait here use the first one's result.
    fn folder(&self, name: &str) -> Result<String> {
        let mut cached = lock(&self.account.folder);
        self.check_account()?;
        if let Some((cached_name, id)) = &*cached
            && cached_name == name
        {
            return Ok(id.clone());
        }
        let escaped = name.replace('\\', "\\\\").replace('\'', "\\'");
        let query = form(&[
            (
                "q",
                &format!("name='{escaped}' and mimeType='{FOLDER_TYPE}' and trashed=false"),
            ),
            ("fields", "files(id)"),
        ]);
        let found = self.api("GET", format!("{FILES_URL}?{query}"), None)?;
        let files =
            found
                .get("files")
                .and_then(Value::as_array)
                .ok_or(Error::UnexpectedResponse(
                    "Folder search returned an invalid response",
                ))?;
        let existing = files
            .first()
            .and_then(|file| file.get("id")?.as_str())
            .filter(|id| !id.is_empty());
        let id = match existing {
            Some(id) => id.to_string(),
            None => {
                let folder = json!({"name": name, "mimeType": FOLDER_TYPE}).to_string();
                let created = self.api("POST", FILES_URL.into(), Some(folder))?;
                text(&created, "id")
                    .ok_or(Error::UnexpectedResponse("Create folder returned no ID"))?
                    .to_string()
            }
        };
        self.check_account()?;
        *cached = Some((name.to_string(), id.clone()));
        Ok(id)
    }

    /// A Drive API call, repeated once with a new token when Google rejects the current one.
    fn api(
        &self,
        method: &'static str,
        url: String,
        body: Option<String>,
    ) -> Result<Map<String, Value>> {
        let mut access = self.access_token(None)?;
        let mut response = self.call(method, &url, body.as_deref(), &access, API_TIMEOUT)?;
        if response.status == 401 {
            access = self.access_token(Some(&access))?;
            response = self.call(method, &url, body.as_deref(), &access, API_TIMEOUT)?;
        }
        self.check_account()?;
        parse(&response)
    }

    fn call(
        &self,
        method: &'static str,
        url: &str,
        body: Option<&str>,
        access: &str,
        timeout: Duration,
    ) -> Result<Response> {
        let scope = self.account_scope();
        let mut headers = vec![authorization(access)];
        let body = match body {
            Some(json) => {
                headers.push(("content-type", "application/json; charset=utf-8".into()));
                let body = Body::from_text(json.into());
                Some((body.reader(&scope, None)?, body.length()))
            }
            None => None,
        };
        let request = Request {
            method,
            url: url.into(),
            headers,
            body,
            timeout,
        };
        send(&*self.drive.transport, &scope, request)
    }

    /// Lookups that other uploads may be waiting for go on when only this caller cancels.
    fn account_scope(&self) -> Scope {
        Scope {
            user: CancelToken::new(),
            account: self.scope.account.clone(),
        }
    }

    fn check_account(&self) -> Result<()> {
        self.account_scope().check()
    }

    /// The saved access token, or a new one when it expired or equals `rejected`.
    fn access_token(&self, rejected: Option<&Zeroizing<String>>) -> Result<Zeroizing<String>> {
        let usable = |tokens: &Tokens| {
            let access = tokens.access_token.as_deref().unwrap_or_default();
            let fresh = tokens.expiry.is_some_and(|expiry| expiry > now());
            (fresh && !access.is_empty() && rejected.is_none_or(|token| token.as_str() != access))
                .then(|| Zeroizing::new(access.to_string()))
        };
        self.check_account()?;
        if let Some(access) = usable(&self.drive.tokens()?) {
            return Ok(access);
        }
        let _refreshing = lock(&self.account.refresh);
        self.check_account()?;
        let tokens = self.drive.tokens()?;
        if let Some(access) = usable(&tokens) {
            return Ok(access);
        }
        let refresh = tokens
            .refresh_token
            .filter(|token| !token.is_empty())
            .map(Zeroizing::new)
            .ok_or(Error::NotSignedIn)?;
        let response =
            self.request_tokens(&[("refresh_token", &refresh), ("grant_type", "refresh_token")])?;
        self.check_account()?;
        let expired = response
            .json()
            .is_some_and(|json| text(&json, "error") == Some("invalid_grant"));
        if expired {
            return Err(Error::SignInExpired);
        }
        self.save_tokens(&parse(&response)?, Some(&refresh), false)
    }

    fn request_tokens(&self, values: &[(&str, &str)]) -> Result<Response> {
        let mut values = values.to_vec();
        values.extend([("client_id", CLIENT_ID), ("client_secret", CLIENT_SECRET)]);
        let scope = self.account_scope();
        let body = Body::from_text(form(&values));
        let request = Request {
            method: "POST",
            url: TOKEN_URL.into(),
            headers: vec![("content-type", "application/x-www-form-urlencoded".into())],
            body: Some((body.reader(&scope, None)?, body.length())),
            timeout: API_TIMEOUT,
        };
        send(&*self.drive.transport, &scope, request)
    }

    fn save_tokens(
        &self,
        response: &Map<String, Value>,
        previous_refresh: Option<&str>,
        signing_in: bool,
    ) -> Result<Zeroizing<String>> {
        let access = text(response, "access_token").filter(|token| !token.is_empty());
        let refresh = text(response, "refresh_token")
            .filter(|token| !token.is_empty())
            .or(previous_refresh);
        let (Some(access), Some(refresh)) = (access, refresh) else {
            return Err(Error::UnexpectedResponse("Invalid authentication response"));
        };
        let lifetime = response
            .get("expires_in")
            .and_then(Value::as_f64)
            .unwrap_or(3600.0);
        let tokens = Tokens {
            access_token: Some(access.into()),
            refresh_token: Some(refresh.into()),
            expiry: Some(now() + lifetime - 60.0),
        };
        let json = Zeroizing::new(serde_json::to_string(&tokens).expect("tokens are plain text"));
        // Signing out takes the same lock, so an ended account can never write its tokens back.
        let _current = lock(&self.drive.account);
        if signing_in {
            self.scope.check()?;
            self.drive.vault.remove(DRIVE_EMAIL)?;
        } else {
            self.check_account()?;
        }
        self.drive.vault.set(DRIVE_TOKENS, &json)?;
        Ok(Zeroizing::new(access.into()))
    }

    fn save_email(&self, access: &str) -> Result<()> {
        let response = parse(&self.call("GET", EMAIL_URL, None, access, EMAIL_TIMEOUT)?)?;
        let _current = lock(&self.drive.account);
        self.check_account()?;
        match text(&response, "email") {
            Some(email) => self.drive.vault.set(DRIVE_EMAIL, email),
            None => Ok(()),
        }
    }
}

fn has_text(value: &Option<String>) -> bool {
    value.as_ref().is_some_and(|value| !value.is_empty())
}

fn text<'a>(data: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    data.get(key)?.as_str()
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

fn authorization(access: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {access}"))
}

fn parse(response: &Response) -> Result<Map<String, Value>> {
    let json = response.json();
    if response.is_success()
        && let Some(json) = &json
        && !json.contains_key("error")
    {
        return Ok(json.clone());
    }
    // The Drive API nests its message, the token endpoint puts it next to the error code.
    let json = json.unwrap_or_default();
    let message = json
        .get("error")
        .and_then(|error| error.get("message")?.as_str())
        .or_else(|| text(&json, "error_description"))
        .unwrap_or("Invalid server response");
    Err(Error::Http {
        status: response.status,
        message: message.into(),
    })
}

/// Waits for Google to send the browser back with a code. Requests without the right state are refused.
fn receive_code(
    listener: &TcpListener,
    state: &str,
    deadline: Instant,
    scope: &Scope,
) -> Result<Zeroizing<String>> {
    loop {
        scope.check()?;
        if Instant::now() >= deadline {
            return Err(Error::SignInTimedOut);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(result) = answer_browser(stream, state) {
                    return result;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                scope.sleep(Duration::from_millis(20))?;
            }
            // A browser that hung up before being accepted.
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
            Err(error) => return Err(Error::System(error)),
        }
    }
}

fn answer_browser(mut stream: TcpStream, state: &str) -> Option<Result<Zeroizing<String>>> {
    stream.set_nonblocking(false).ok()?;
    let line = read_request_line(&mut stream)?;
    let mut parts = line.split(' ');
    let query = match (parts.next(), parts.next(), parts.next()) {
        (Some("GET"), Some(target), Some(_)) => target.strip_prefix("/?").unwrap_or_default(),
        _ => "",
    };
    let value = |name: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let outcome = if value("state").as_deref() != Some(state) {
        None
    } else if let Some(code) = value("code").filter(|code| !code.is_empty()) {
        Some(Ok(Zeroizing::new(code)))
    } else {
        value("error").map(|_| Err(Error::SignInDeclined))
    };
    let (status, body) = match outcome {
        Some(_) => ("200 OK", "Google Drive"),
        None => ("400 Bad Request", ""),
    };
    // The answer is a courtesy. A browser that already closed the tab does not undo the sign-in.
    let _ = stream.set_write_timeout(Some(BROWSER_REQUEST_TIMEOUT));
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    outcome
}

/// Reads the whole header, since closing a socket with unread input would discard the answer.
fn read_request_line(stream: &mut TcpStream) -> Option<String> {
    let deadline = Instant::now() + BROWSER_REQUEST_TIMEOUT;
    let mut received = Vec::new();
    let mut buffer = [0; 4096];
    while received.len() < MAX_BROWSER_REQUEST_BYTES
        && !received.windows(4).any(|part| part == b"\r\n\r\n")
    {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => received.extend_from_slice(&buffer[..count]),
        }
    }
    let end = received.iter().position(|&byte| byte == b'\n')?;
    let line = std::str::from_utf8(&received[..end]).ok()?;
    Some(line.trim_end_matches('\r').to_string())
}

#[cfg(test)]
#[path = "drive_tests.rs"]
mod tests;
