//! Local stand-ins for servers. No test reaches the internet.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use crate::transport::{Request, Response, Transport};
use crate::{Error, Result};

/// A request as a server would see it.
pub(crate) struct Seen {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self
            .headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name));
        let value = found.next().map(|(_, value)| value.as_str());
        assert!(found.next().is_none(), "{name} was sent twice");
        value
    }

    pub fn path(&self) -> &str {
        let rest = self.url.split_once("://").unwrap().1;
        let path = &rest[rest.find('/').unwrap()..];
        path.split('?').next().unwrap()
    }

    pub fn query(&self, name: &str) -> Option<String> {
        parse_form(self.url.split_once('?')?.1, name)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub(crate) fn parse_form(form: &str, name: &str) -> Option<String> {
    url::form_urlencoded::parse(form.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

pub(crate) fn reply(status: u16, body: &str) -> Result<Response> {
    Ok(Response {
        status,
        body: body.as_bytes().to_vec(),
    })
}

/// Answers requests from a closure, after reading the whole body like a server does.
pub(crate) struct FakeTransport<F>(pub F);

impl<F: Fn(Seen) -> Result<Response> + Send + Sync> Transport for FakeTransport<F> {
    fn send(&self, request: Request) -> Result<Response> {
        let mut body = Vec::new();
        if let Some((mut reader, length)) = request.body {
            reader
                .read_to_end(&mut body)
                .map_err(|error| Error::Network(error.to_string()))?;
            assert_eq!(body.len() as u64, length);
        }
        (self.0)(Seen {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body,
        })
    }
}

/// Accepts one real HTTP request on loopback and hands over exactly what arrived.
pub(crate) struct WireServer {
    address: SocketAddr,
    received: Receiver<(String, Vec<u8>)>,
}

impl WireServer {
    pub fn start(reply: &'static str) -> Self {
        Self::serve(reply, true)
    }

    /// Answers after the headers and never reads the body.
    pub fn start_headers_only(reply: &'static str) -> Self {
        Self::serve(reply, false)
    }

    fn serve(reply: &'static str, read_body: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, received) = channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).unwrap(), 0);
            }
            let length = head
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| line.strip_prefix("content-length: ")?.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0; if read_body { length } else { 0 }];
            reader.read_exact(&mut body).unwrap();
            stream.write_all(reply.as_bytes()).unwrap();
            sender.send((head, body)).unwrap();
        });
        Self { address, received }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    pub fn take(&self) -> (String, Vec<u8>) {
        self.received.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    pub fn head(&self) -> String {
        self.take().0
    }
}
