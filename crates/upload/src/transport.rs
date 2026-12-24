use std::time::Duration;

use ureq::config::AutoHeaderValue;
use ureq::http;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::cancel::Scope;
use crate::payload::BodyReader;
use crate::proxy;
use crate::{Error, Result};

const MAX_RESPONSE_BYTES: u64 = 4 << 20;
/// Larger bodies wait for the server to accept the headers, so a rejection arrives instead of a broken connection.
const EXPECT_CONTINUE_BYTES: u64 = 1 << 20;

pub(crate) struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<(BodyReader, u64)>,
    pub timeout: Duration,
}

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        serde_json::from_slice(&self.body).ok()
    }
}

/// Sends one request without following redirects. Any HTTP status is a success here.
pub(crate) trait Transport: Send + Sync {
    fn send(&self, request: Request) -> Result<Response>;
}

pub(crate) struct HttpTransport(ureq::Agent);

impl HttpTransport {
    pub fn new() -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        Self(
            ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(0)
                .proxy(None)
                .user_agent(AutoHeaderValue::None)
                .build()
                .into(),
        )
    }
}

impl Transport for HttpTransport {
    fn send(&self, request: Request) -> Result<Response> {
        let proxy = proxy::for_url(&request.url);
        let mut builder = http::Request::builder()
            .method(request.method)
            .uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        let body = match request.body {
            Some((reader, length)) => {
                builder = builder.header("content-length", length);
                if length > EXPECT_CONTINUE_BYTES {
                    builder = builder.header("expect", "100-continue");
                }
                ureq::SendBody::from_owned_reader(reader)
            }
            None => ureq::SendBody::none(),
        };
        let prepared = builder
            .body(body)
            .map_err(|_| Error::Network("The request is not valid".into()))?;
        let prepared = self
            .0
            .configure_request(prepared)
            .proxy(proxy)
            .timeout_global(Some(request.timeout))
            .build();
        let mut response = self.0.run(prepared).map_err(network_error)?;
        Ok(Response {
            status: response.status().as_u16(),
            body: response
                .body_mut()
                .with_config()
                .limit(MAX_RESPONSE_BYTES)
                .read_to_vec()
                .map_err(network_error)?,
        })
    }
}

/// Leaves out errors that would quote the URL, which can hold an API key.
fn network_error(error: ureq::Error) -> Error {
    Error::Network(match error {
        ureq::Error::Io(error) => error.to_string(),
        ureq::Error::Timeout(_) => "The connection timed out".into(),
        ureq::Error::HostNotFound => "The server could not be found".into(),
        ureq::Error::ConnectionFailed => "Could not connect to the server".into(),
        ureq::Error::ConnectProxyFailed(_) => "The proxy refused the connection".into(),
        ureq::Error::NativeTls(error) => error.to_string(),
        ureq::Error::Tls(error) => error.into(),
        _ => "The server's response was not valid".into(),
    })
}

/// Sends a request, and reports cancellation in place of the network error it causes.
pub(crate) fn send(transport: &dyn Transport, scope: &Scope, request: Request) -> Result<Response> {
    scope.check()?;
    let result = transport.send(request);
    if result.is_err() {
        scope.check()?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::{Body, Payload};
    use crate::testing::WireServer;
    use std::path::Path;

    fn request(url: String) -> Request {
        Request {
            method: "GET",
            url,
            headers: Vec::new(),
            body: None,
            timeout: Duration::from_secs(5),
        }
    }

    #[test]
    fn redirects_and_errors_are_returned_as_they_are() {
        for (reply, status) in [
            (
                "HTTP/1.1 307 Moved\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                307,
            ),
            (
                "HTTP/1.1 503 Busy\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                503,
            ),
        ] {
            let server = WireServer::start(reply);
            let response = HttpTransport::new()
                .send(request(server.url("/a")))
                .unwrap();
            assert_eq!((response.status, &*response.body), (status, &b"hi"[..]));
        }
    }

    #[test]
    fn a_rejected_large_upload_reports_the_servers_answer() {
        let server = WireServer::start_headers_only(
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\nConnection: close\r\n\r\ndenied",
        );
        let scope = Scope::default();
        let body = Body::prepare(
            &Payload::Bytes(vec![7; 8 << 20].into()),
            Path::new("."),
            &scope,
        )
        .unwrap();
        let mut put = request(server.url("/large"));
        put.method = "PUT";
        put.body = Some((body.reader(&scope, None).unwrap(), body.length()));
        let response = HttpTransport::new().send(put).unwrap();
        assert_eq!((response.status, &*response.body), (403, &b"denied"[..]));
        assert!(
            server
                .head()
                .to_ascii_lowercase()
                .contains("expect: 100-continue")
        );
    }

    /// Reaches the TLS handshake, which fails if ureq's TLS features and settings do not match.
    #[test]
    fn https_starts_a_tls_handshake() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut hello = [0; 3];
            let (mut stream, _) = listener.accept().unwrap();
            std::io::Read::read_exact(&mut stream, &mut hello).unwrap();
            hello
        });
        let result = HttpTransport::new().send(request(url));
        assert!(matches!(result, Err(Error::Network(_))));
        assert_eq!(server.join().unwrap()[..2], [0x16, 0x03]);
    }

    #[test]
    fn network_errors_do_not_quote_the_url() {
        let address = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap()
        };
        for url in [
            format!("http://{address}/?key=private-key"),
            "not a url?key=private-key".into(),
        ] {
            let error = HttpTransport::new().send(request(url)).err().unwrap();
            assert!(matches!(error, Error::Network(_)));
            assert!(!format!("{error} {error:?}").contains("private-key"));
        }
    }
}
