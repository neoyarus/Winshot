use std::path::Path;
use std::time::Duration;

use crate::cancel::{Reporter, Scope};
use crate::encode::{escape, hex, random};
use crate::payload::{Body, Upload};
use crate::transport::{Request, Transport, send};
use crate::{Error, Result};

/// Public application key shipped by macshot. A personal key in Settings takes precedence.
const DEFAULT_API_KEY: &str = "c2c63d156c6baa11136a464dcd22a404";
const TIMEOUT: Duration = Duration::from_secs(60);
/// imgbb's documented limit.
const MAX_BYTES: u64 = 32 << 20;

pub(crate) struct Links {
    pub view: String,
    pub delete: String,
}

pub(crate) fn upload(
    transport: &dyn Transport,
    api_key: Option<&str>,
    file: &Upload,
    temp_dir: &Path,
    scope: &Scope,
    report: Reporter,
) -> Result<Links> {
    let Some(kind) = file.mime_type.strip_prefix("image/") else {
        return Err(Error::InvalidFile("imgbb only accepts images".into()));
    };
    let body = Body::prepare(&file.payload, temp_dir, scope)?;
    if body.length() > MAX_BYTES {
        return Err(Error::InvalidFile(
            "The image is larger than imgbb's 32 MB limit".into(),
        ));
    }
    let extension = match kind {
        "jpeg" => "jpg",
        "gif" | "webp" | "heic" | "bmp" | "tiff" => kind,
        _ => "png",
    };
    let boundary = hex(&random::<16>());
    // imgbb never learns the local file name, which can hold a window title.
    let body = body.form_image(
        &format!("Screenshot.{extension}"),
        &file.mime_type,
        &boundary,
    );
    let key = api_key
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .unwrap_or(DEFAULT_API_KEY);
    let request = Request {
        method: "POST",
        url: format!("https://api.imgbb.com/1/upload?key={}", escape(key)),
        headers: vec![(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )],
        body: Some((body.reader(scope, Some(report))?, body.length())),
        timeout: TIMEOUT,
    };
    let response = send(transport, scope, request)?;
    let json = response.json().unwrap_or_default();
    let link = |name: &str| Some(json.get("data")?.get(name)?.as_str()?.to_string());
    if response.is_success()
        && json.get("success").and_then(|value| value.as_bool()) == Some(true)
        && let (Some(view), Some(delete)) = (link("url"), link("delete_url"))
    {
        return Ok(Links { view, delete });
    }
    Err(Error::Http {
        status: response.status,
        message: json
            .get("error")
            .and_then(|error| error.get("message")?.as_str())
            .unwrap_or("imgbb returned an unreadable response")
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeTransport, Seen, reply};
    use crate::transport::Response;
    use std::sync::Arc;

    const SUCCESS: &str = r#"{"success":true,"data":{"url":"https://image.example/a.png","delete_url":"https://image.example/delete"}}"#;

    fn post(
        server: impl Fn(Seen) -> Result<Response> + Send + Sync,
        key: Option<&str>,
        data: Vec<u8>,
        mime_type: &str,
    ) -> Result<Links> {
        upload(
            &FakeTransport(server),
            key,
            &Upload::bytes(data, "Private window title.png", mime_type),
            &std::env::temp_dir(),
            &Scope::default(),
            Arc::new(|_| {}),
        )
    }

    #[test]
    fn sends_a_binary_multipart_image() {
        let image = b"\x89PNG\r\n\x1a\n\0binary\xff".to_vec();
        let expected = image.clone();
        let links = post(
            move |request| {
                assert_eq!(request.method, "POST");
                assert_eq!(request.path(), "/1/upload");
                assert_eq!(request.query("key").as_deref(), Some("fixture+key"));
                let content_type = request.header("content-type").unwrap();
                let boundary = content_type
                    .strip_prefix("multipart/form-data; boundary=")
                    .unwrap();
                let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"Screenshot.png\"\r\nContent-Type: image/png\r\n\r\n").into_bytes();
                body.extend_from_slice(&expected);
                body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
                assert_eq!(request.body, body);
                reply(200, SUCCESS)
            },
            Some(" fixture+key "),
            image,
            "image/png",
        )
        .unwrap();
        assert_eq!(links.view, "https://image.example/a.png");
        assert_eq!(links.delete, "https://image.example/delete");
    }

    #[test]
    fn an_empty_key_uses_the_shared_one_and_the_name_follows_the_format() {
        for key in [None, Some(""), Some("  ")] {
            post(
                |request| {
                    assert_eq!(request.query("key").as_deref(), Some(DEFAULT_API_KEY));
                    assert!(request.text().contains("filename=\"Screenshot.jpg\""));
                    reply(200, SUCCESS)
                },
                key,
                vec![1],
                "image/jpeg",
            )
            .unwrap();
        }
    }

    #[test]
    fn failures_carry_imgbbs_message() {
        for (status, body, expected) in [
            (
                400,
                r#"{"error":{"message":"Invalid API key"}}"#,
                "Invalid API key (HTTP 400)",
            ),
            (
                200,
                r#"{"success":true,"data":{"url":"https://a"}}"#,
                "imgbb returned an unreadable response (HTTP 200)",
            ),
            (
                502,
                "<html>",
                "imgbb returned an unreadable response (HTTP 502)",
            ),
        ] {
            let error = post(move |_| reply(status, body), None, vec![1], "image/png")
                .err()
                .unwrap();
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn videos_and_oversized_images_are_never_sent() {
        for (data, mime_type) in [
            (vec![1], "video/mp4"),
            (vec![0; (32 << 20) + 1], "image/png"),
        ] {
            let result = post(|_| panic!("nothing may be sent"), None, data, mime_type);
            assert!(matches!(result, Err(Error::InvalidFile(_))));
        }
    }
}
