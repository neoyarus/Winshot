use std::io::Read;
use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use reqwest::redirect::Policy;

use crate::error::{Result, UpdateError, untrusted};
use crate::updater::Cancel;

/// Where updates come from. The app uses [`HttpTransport`]; tests and `winshot-update-signer stage` serve local files.
pub trait Transport: Send + Sync {
    /// Opens `url`, failing on any answer but success.
    fn get(&self, url: &str) -> Result<Response>;
}

pub struct Response {
    pub body: Box<dyn Read + Send>,
}

impl Response {
    /// Reads a small text answer, failing if it is longer than `limit` bytes.
    pub(crate) fn text(self, limit: u64, cancel: &Cancel) -> Result<String> {
        let mut bytes = Vec::new();
        copy_limited(self.body, limit, cancel, |chunk| {
            bytes.extend_from_slice(chunk);
            Ok(())
        })?;
        String::from_utf8(bytes)
            .map_err(|_| UpdateError::Invalid("The update server's answer isn't text.".into()))
    }
}

/// Hands `source` to `write` in chunks and returns its length, stopping as soon as it passes `limit`.
pub(crate) fn copy_limited(
    mut source: impl Read,
    limit: u64,
    cancel: &Cancel,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<u64> {
    let mut buffer = vec![0; 1 << 16];
    let mut done = 0;
    loop {
        cancel.check()?;
        let read = match source.read(&mut buffer) {
            Ok(0) => return Ok(done),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(UpdateError::Network(format!(
                    "The download was interrupted: {error}"
                )));
            }
        };
        done += read as u64;
        if done > limit {
            return untrusted("The download is larger than expected.");
        }
        write(&buffer[..read])?;
    }
}

/// HTTPS to GitHub, with the system's proxy and certificates.
pub struct HttpTransport(Client);

impl HttpTransport {
    pub fn new() -> Result<Self> {
        Self::build(true)
    }

    fn build(https_only: bool) -> Result<Self> {
        let accept = HeaderValue::from_static(
            "application/vnd.github+json, application/octet-stream;q=0.9, */*;q=0.8",
        );
        Client::builder()
            .user_agent("Winshot")
            .default_headers(HeaderMap::from_iter([(ACCEPT, accept)]))
            .https_only(https_only)
            // For a blocking client this limits each read, so a long download is fine and a stalled one fails.
            .timeout(Duration::from_secs(20))
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() > 5 {
                    attempt.error("too many redirects")
                } else if attempt.url().host_str().is_some_and(is_github_host) {
                    attempt.follow()
                } else {
                    attempt.error("redirected away from GitHub")
                }
            }))
            .build()
            .map(Self)
            .map_err(network)
    }
}

impl Transport for HttpTransport {
    fn get(&self, url: &str) -> Result<Response> {
        let response = self
            .0
            .get(url)
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(network)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(UpdateError::Network(format!(
                "GitHub answered with HTTP {}.",
                response.status()
            )));
        }
        Ok(Response {
            body: Box::new(response),
        })
    }
}

fn is_github_host(host: &str) -> bool {
    matches!(host, "github.com" | "api.github.com") || host.ends_with(".githubusercontent.com")
}

fn network(error: reqwest::Error) -> UpdateError {
    use std::error::Error;
    let mut text = format!("Couldn't reach GitHub: {error}");
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    UpdateError::Network(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    /// Answers one request on this PC with `response`.
    fn serve(response: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() > 0 {
                request.push(byte[0]);
            }
            stream.write_all(response.as_bytes()).unwrap();
        });
        url
    }

    fn get(response: &'static str) -> Result<String> {
        HttpTransport::build(false)?
            .get(&serve(response))?
            .text(100, &Cancel::new())
    }

    #[test]
    fn reads_a_successful_answer() {
        assert_eq!(
            get("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello").unwrap(),
            "hello"
        );
    }

    #[test]
    fn fails_on_errors_partial_answers_truncation_and_foreign_redirects() {
        for response in [
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\n\r\nno",
            "HTTP/1.1 206 Partial Content\r\nContent-Length: 2\r\n\r\nno",
            "HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\ncut off",
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/other\r\nContent-Length: 0\r\n\r\n",
        ] {
            assert!(
                matches!(get(response), Err(UpdateError::Network(_))),
                "{response}"
            );
        }
    }

    #[test]
    fn refuses_plain_http() {
        let url = serve("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello");
        assert!(matches!(
            HttpTransport::new().unwrap().get(&url),
            Err(UpdateError::Network(_))
        ));
    }

    #[test]
    fn github_hosts_are_matched_whole() {
        assert!(is_github_host("release-assets.githubusercontent.com"));
        for host in [
            "evilgithubusercontent.com",
            "github.com.example.com",
            "example.com",
        ] {
            assert!(!is_github_host(host), "{host}");
        }
    }
}
