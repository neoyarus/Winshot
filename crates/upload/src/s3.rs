use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

use crate::cancel::{Reporter, Scope};
use crate::encode::{escape_path, hex, unescape};
use crate::payload::{Body, Upload};
use crate::transport::{Request, Transport, send};
use crate::{Error, Result, UploadSettings};

const TIMEOUT: Duration = Duration::from_secs(600);
const MAX_KEY_BYTES: usize = 1024;

pub(crate) struct Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub public_url_base: String,
    pub path_prefix: String,
    pub public_read: bool,
    pub access_key_id: Zeroizing<String>,
    pub secret_access_key: Zeroizing<String>,
}

impl Config {
    /// Fails with `S3NotConfigured` unless endpoint, bucket and both keys are set.
    pub fn new(
        settings: &UploadSettings,
        access_key_id: Option<Zeroizing<String>>,
        secret_access_key: Option<Zeroizing<String>>,
    ) -> Result<Self> {
        let config = Self {
            endpoint: settings.s3_endpoint.trim().into(),
            region: match settings.s3_region.trim() {
                "" => "auto".into(),
                region => region.into(),
            },
            bucket: settings.s3_bucket.trim().into(),
            public_url_base: settings.s3_public_url_base.trim().into(),
            path_prefix: settings.s3_path_prefix.clone(),
            public_read: settings.s3_public_read,
            access_key_id: access_key_id.unwrap_or_default(),
            secret_access_key: secret_access_key.unwrap_or_default(),
        };
        let required: [&str; 4] = [
            &config.endpoint,
            &config.bucket,
            &config.access_key_id,
            &config.secret_access_key,
        ];
        if required.contains(&"") {
            return Err(Error::S3NotConfigured);
        }
        Ok(config)
    }
}

/// Fills in `{year}`, `{month}` and `{day}`. Other text stays as it is.
pub(crate) fn expand_date<Tz: TimeZone>(template: &str, date: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    template
        .replace("{year}", &date.format("%Y").to_string())
        .replace("{month}", &date.format("%m").to_string())
        .replace("{day}", &date.format("%d").to_string())
}

/// Shows what an S3 path prefix expands to today.
pub fn preview_path_prefix(template: &str) -> String {
    expand_date(template, &Local::now())
}

pub(crate) fn upload(
    transport: &dyn Transport,
    config: &Config,
    file: &Upload,
    temp_dir: &Path,
    scope: &Scope,
    report: Reporter,
) -> Result<String> {
    let endpoint = Url::parse(&config.endpoint).map_err(|_| Error::InvalidS3Endpoint)?;
    if !matches!(endpoint.scheme(), "http" | "https")
        || !endpoint.has_host()
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
    {
        return Err(Error::InvalidS3Endpoint);
    }

    let mut key = expand_date(&config.path_prefix, &Local::now());
    if !key.is_empty() && !key.ends_with('/') {
        key.push('/');
    }
    key.push_str(&file.filename.replace(' ', "_"));
    if key.len() > MAX_KEY_BYTES {
        return Err(Error::InvalidFile("The file name is too long".into()));
    }
    let origin = endpoint.origin().ascii_serialization();
    let host = origin
        .split_once("://")
        .map_or("", |(_, host)| host)
        .to_string();
    let path = object_path(&endpoint, &config.bucket, &key);
    // Built by hand: S3 signs the literal path, and URL types collapse "." and ".." segments.
    let url = format!("{origin}{path}");

    let body = Body::prepare(&file.payload, temp_dir, scope)?;
    let now = Utc::now();
    let mut headers = BTreeMap::from([
        ("content-type", file.mime_type.clone()),
        ("host", host),
        ("x-amz-content-sha256", body.sha256(scope)?),
        ("x-amz-date", now.format("%Y%m%dT%H%M%SZ").to_string()),
    ]);
    if config.public_read {
        headers.insert("x-amz-acl", "public-read".into());
    }
    let authorization = sign("PUT", &path, &headers, &now, config);
    let request = Request {
        method: "PUT",
        url: url.clone(),
        headers: headers
            .into_iter()
            .chain([("authorization", authorization)])
            .collect(),
        body: Some((body.reader(scope, Some(report))?, body.length())),
        timeout: TIMEOUT,
    };
    let response = send(transport, scope, request)?;
    if !response.is_success() {
        let xml = String::from_utf8_lossy(&response.body);
        let message = xml
            .split_once("<Message>")
            .and_then(|(_, rest)| rest.split_once("</Message>"))
            .map(|(message, _)| message.to_string())
            .unwrap_or_else(|| format!("HTTP {}", response.status));
        return Err(Error::S3 {
            status: response.status,
            message,
        });
    }
    Ok(match config.public_url_base.trim_end_matches('/') {
        "" => url,
        base => format!("{base}/{}", escape_path(&key)),
    })
}

/// The escaped path-style address: endpoint path, bucket, key.
fn object_path(endpoint: &Url, bucket: &str, key: &str) -> String {
    let decoded = unescape(endpoint.path());
    let base = decoded.trim_matches('/');
    let slash = if base.is_empty() { "" } else { "/" };
    escape_path(&format!("{slash}{base}/{bucket}/{key}"))
}

fn hmac(key: &[u8], value: &str) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(value.as_bytes());
    mac.finalize().into_bytes().into()
}

/// The AWS Signature Version 4 `Authorization` header. `headers` must include `x-amz-content-sha256`.
fn sign(
    method: &str,
    path: &str,
    headers: &BTreeMap<&'static str, String>,
    date: &DateTime<Utc>,
    config: &Config,
) -> String {
    let day = date.format("%Y%m%d").to_string();
    let names = headers.keys().copied().collect::<Vec<_>>().join(";");
    let lines: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let digest = &headers["x-amz-content-sha256"];
    let canonical = format!("{method}\n{path}\n\n{lines}\n{names}\n{digest}");
    let scope = format!("{day}/{}/s3/aws4_request", config.region);
    let text = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        date.format("%Y%m%dT%H%M%SZ"),
        hex(&Sha256::digest(canonical))
    );
    let secret = Zeroizing::new(format!("AWS4{}", *config.secret_access_key));
    let key = [&day, &config.region, "s3", "aws4_request"]
        .into_iter()
        .fold(Zeroizing::new(secret.as_bytes().to_vec()), |key, part| {
            Zeroizing::new(hmac(&key, part).to_vec())
        });
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
        *config.access_key_id,
        hex(&hmac(&key, &text))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeTransport, Seen, WireServer, reply};
    use crate::transport::{HttpTransport, Response};
    use std::sync::{Arc, Mutex};

    fn settings() -> UploadSettings {
        UploadSettings {
            s3_endpoint: "https://upload.example".into(),
            s3_region: "us-east-1".into(),
            s3_bucket: "shots".into(),
            ..UploadSettings::default()
        }
    }

    fn config(settings: &UploadSettings) -> Config {
        let secret = |value: &str| Some(Zeroizing::new(value.to_string()));
        Config::new(settings, secret("fixture-key"), secret("fixture-secret")).unwrap()
    }

    fn put(transport: &dyn Transport, settings: &UploadSettings, file: Upload) -> Result<String> {
        upload(
            transport,
            &config(settings),
            &file,
            &std::env::temp_dir(),
            &Scope::default(),
            Arc::new(|_| {}),
        )
    }

    #[test]
    fn all_required_fields_must_be_set_and_an_empty_region_falls_back() {
        let secret = |value: &str| Some(Zeroizing::new(value.to_string()));
        for (endpoint, bucket, id, key) in [
            ("", "b", "i", "k"),
            ("https://e", " ", "i", "k"),
            ("https://e", "b", "", "k"),
            ("https://e", "b", "i", ""),
        ] {
            let settings = UploadSettings {
                s3_endpoint: endpoint.into(),
                s3_bucket: bucket.into(),
                ..settings()
            };
            assert!(matches!(
                Config::new(&settings, secret(id), secret(key)),
                Err(Error::S3NotConfigured)
            ));
        }
        assert!(matches!(
            Config::new(&settings(), None, None),
            Err(Error::S3NotConfigured)
        ));
        for (region, expected) in [("  ", "auto"), (" eu-west-2 ", "eu-west-2")] {
            let settings = UploadSettings {
                s3_region: region.into(),
                ..settings()
            };
            assert_eq!(config(&settings).region, expected);
        }
    }

    #[test]
    fn dates_use_the_given_zone_and_other_placeholders_stay() {
        let west = chrono::FixedOffset::west_opt(2 * 3600).unwrap();
        let at = |year, month, day, hour| {
            Utc.with_ymd_and_hms(year, month, day, hour, 0, 0)
                .unwrap()
                .with_timezone(&west)
        };
        assert_eq!(
            expand_date("root//{year}/{month}/{day}/{unknown}/", &at(2024, 3, 1, 1)),
            "root//2024/02/29/{unknown}/"
        );
        assert_eq!(
            expand_date("{year}/{month}/{day}", &at(2024, 1, 1, 0)),
            "2023/12/31"
        );
        assert_eq!(
            expand_date("  /literal// ", &at(2024, 3, 1, 1)),
            "  /literal// "
        );
    }

    /// The "PUT Object" example from Amazon's Signature Version 4 documentation.
    #[test]
    fn signature_matches_amazons_published_example() {
        let config = Config {
            access_key_id: Zeroizing::new("AKIAIOSFODNN7EXAMPLE".into()),
            secret_access_key: Zeroizing::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into()),
            ..config(&settings())
        };
        let headers = BTreeMap::from([
            ("date", "Fri, 24 May 2013 00:00:00 GMT".to_string()),
            ("host", "examplebucket.s3.amazonaws.com".into()),
            (
                "x-amz-content-sha256",
                hex(&Sha256::digest("Welcome to Amazon S3.")),
            ),
            ("x-amz-date", "20130524T000000Z".into()),
            ("x-amz-storage-class", "REDUCED_REDUNDANCY".into()),
        ]);
        let date = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        assert_eq!(
            sign("PUT", "/test%24file.text", &headers, &date, &config),
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class, Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
        );
    }

    #[test]
    fn signs_the_exact_escaped_proxy_path_and_body() {
        const PATH: &str = "/proxy%20path/shots/folder%2Bname//./a%2Bb%25%3F.mp4";
        for public_read in [false, true] {
            let settings = UploadSettings {
                s3_endpoint: "https://upload.example:9443/proxy path".into(),
                s3_public_url_base: "https://cdn.example".into(),
                s3_path_prefix: "folder+name//.".into(),
                s3_public_read: public_read,
                ..settings()
            };
            let expected = config(&settings);
            let server = FakeTransport(move |request: Seen| -> Result<Response> {
                assert_eq!(request.body, b"owned bytes");
                assert_eq!(request.method, "PUT");
                assert_eq!(request.url, format!("https://upload.example:9443{PATH}"));
                assert_eq!(request.header("host"), Some("upload.example:9443"));
                assert_eq!(
                    request.header("content-type"),
                    Some("video/mp4;charset=utf-8")
                );
                assert_eq!(
                    request.header("x-amz-content-sha256").unwrap(),
                    hex(&Sha256::digest("owned bytes"))
                );
                assert_eq!(
                    request.header("x-amz-acl"),
                    public_read.then_some("public-read")
                );
                let date = chrono::NaiveDateTime::parse_from_str(
                    request.header("x-amz-date").unwrap(),
                    "%Y%m%dT%H%M%SZ",
                )
                .unwrap()
                .and_utc();
                assert!((Utc::now() - date).num_seconds().abs() < 60);
                let signed: BTreeMap<_, _> = request
                    .headers
                    .iter()
                    .filter(|(name, _)| *name != "authorization")
                    .cloned()
                    .collect();
                assert_eq!(
                    request.header("authorization").unwrap(),
                    sign("PUT", PATH, &signed, &date, &expected)
                );
                reply(200, "")
            });
            let file = Upload::bytes(&b"owned bytes"[..], "a+b%?.mp4", "video/mp4;charset=utf-8");
            assert_eq!(
                put(&server, &settings, file).unwrap(),
                "https://cdn.example/folder%2Bname//./a%2Bb%25%3F.mp4"
            );
        }
    }

    #[test]
    fn date_prefix_is_identical_in_the_request_and_the_public_link() {
        for suffix in ["", "/"] {
            let received = Arc::new(Mutex::new(String::new()));
            let sink = received.clone();
            let server = FakeTransport(move |request: Seen| {
                *sink.lock().unwrap() = request.path().into();
                reply(200, "")
            });
            let settings = UploadSettings {
                s3_public_url_base: "https://cdn.example/".into(),
                s3_path_prefix: format!("folder+name/{{year}}/{{month}}/{{day}}{suffix}"),
                ..settings()
            };
            let link = put(
                &server,
                &settings,
                Upload::bytes(&b"date"[..], "my clip.mp4", "video/mp4"),
            )
            .unwrap();
            let path = received.lock().unwrap().clone();
            let key = path.strip_prefix("/shots").unwrap();
            assert_eq!(link, format!("https://cdn.example{key}"));
            let parts: Vec<_> = key.split('/').collect();
            assert_eq!((parts[1], parts[5]), ("folder%2Bname", "my_clip.mp4"));
            assert_eq!([parts[2].len(), parts[3].len(), parts[4].len()], [4, 2, 2]);
        }
    }

    #[test]
    fn the_literal_object_path_reaches_the_wire() {
        let server =
            WireServer::start("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let settings = UploadSettings {
            s3_endpoint: server.url("/proxy"),
            s3_path_prefix: "a//.".into(),
            ..settings()
        };
        let link = put(
            &HttpTransport::new(),
            &settings,
            Upload::bytes(&b"fixture-bytes"[..], "b+c%?.png", "image/png"),
        )
        .unwrap();
        assert_eq!(link, server.url("/proxy/shots/a//./b%2Bc%25%3F.png"));
        let (head, body) = server.take();
        assert!(head.starts_with("PUT /proxy/shots/a//./b%2Bc%25%3F.png HTTP/1.1\r\n"));
        let head = head.to_ascii_lowercase();
        assert_eq!(head.matches("\r\nhost: ").count(), 1);
        assert_eq!(head.matches("\r\ncontent-type: image/png\r\n").count(), 1);
        assert_eq!(head.matches("\r\ncontent-length: 13\r\n").count(), 1);
        assert!(!head.contains("transfer-encoding"));
        assert!(!head.contains("user-agent"));
        assert_eq!(body, b"fixture-bytes");
    }

    #[test]
    fn server_errors_show_the_message() {
        for (body, expected) in [
            (
                "<Error><Code>X</Code><Message>Access Denied</Message></Error>",
                "S3 error (403): Access Denied",
            ),
            ("<Message>unfinished", "S3 error (403): HTTP 403"),
            ("", "S3 error (403): HTTP 403"),
        ] {
            let error = put(
                &FakeTransport(move |_: Seen| reply(403, body)),
                &settings(),
                Upload::bytes(&b"x"[..], "x.png", "image/png"),
            )
            .unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn unusable_endpoints_and_keys_never_send_a_request() {
        let server = FakeTransport(|_: Seen| -> Result<Response> { panic!("nothing may be sent") });
        for endpoint in [
            "upload.example",
            "ftp://upload.example",
            "https://user:pass@upload.example",
            "https://user@upload.example",
            "https://upload.example?x=1",
            "https://upload.example/#part",
        ] {
            let settings = UploadSettings {
                s3_endpoint: endpoint.into(),
                ..settings()
            };
            let file = Upload::bytes(&b"x"[..], "x.png", "image/png");
            assert!(
                matches!(put(&server, &settings, file), Err(Error::InvalidS3Endpoint)),
                "{endpoint}"
            );
        }
        let settings = UploadSettings {
            s3_path_prefix: "p".repeat(1020),
            ..settings()
        };
        assert!(matches!(
            put(
                &server,
                &settings,
                Upload::bytes(&b"x"[..], "x.png", "image/png")
            ),
            Err(Error::InvalidFile(_))
        ));
    }
}
