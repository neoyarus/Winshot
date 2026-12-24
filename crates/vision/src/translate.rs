use crate::{Rect, Scan, check_image, on_white};
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use reqwest::{StatusCode, blocking::Client, header::RETRY_AFTER, redirect::Policy};
use serde_json::Value;
use std::{io::Read, time::Duration};

pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("ru", "Russian"),
    ("zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "Chinese (Traditional)"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("ar", "Arabic"),
    ("tr", "Turkish"),
    ("sv", "Swedish"),
    ("da", "Danish"),
    ("fi", "Finnish"),
    ("nb", "Norwegian"),
    ("uk", "Ukrainian"),
    ("cs", "Czech"),
    ("ro", "Romanian"),
    ("hu", "Hungarian"),
    ("sk", "Slovak"),
    ("bg", "Bulgarian"),
    ("hr", "Croatian"),
    ("id", "Indonesian"),
    ("hi", "Hindi"),
    ("th", "Thai"),
    ("vi", "Vietnamese"),
];

const SERVICE: &str = "https://translate.googleapis.com/translate_a/single";
const REQUEST_LIMIT: usize = 6_000;
const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct TranslationOverlay {
    pub text: String,
    /// Unpadded OCR geometry for conversion to a native document's DIP units.
    pub source_bounds: Rect,
    pub bounds: Rect,
    pub background: [u8; 3],
    pub font_size: f32,
}

/// Map an already translated scan back to its source pixels. Keep this
/// separate from the request so preview and export never resend private text.
pub fn translation_overlays(
    image: &RgbaImage,
    scan: &Scan,
    translated: &str,
) -> Result<Vec<TranslationOverlay>> {
    check_image(image)?;
    ensure!(!scan.lines.is_empty(), "No text found in selection.");
    let parts: Vec<_> = translated.split('\n').collect();
    ensure!(
        parts.len() == scan.lines.len(),
        "The translated lines do not match the original selection."
    );
    let mut result = Vec::new();
    for (source, target) in scan.lines.iter().zip(parts) {
        let area = source.bounds.pad(0, image.dimensions());
        if !area.valid() || target.trim().is_empty() {
            continue;
        }
        let mut rgb = [0u64; 3];
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                for (sum, value) in rgb.iter_mut().zip(on_white(image[(x, y)].0)) {
                    *sum += value as u64;
                }
            }
        }
        let bounds = area.pad(1, image.dimensions());
        result.push(TranslationOverlay {
            text: target.trim().into(),
            source_bounds: area,
            bounds,
            background: rgb.map(|channel| (channel / area.area()) as u8),
            font_size: (bounds.height as f32 * 0.65).max(8.0),
        });
    }
    Ok(result)
}

fn parse(body: &[u8]) -> Result<String> {
    ensure!(!body.is_empty(), "No response from translation service.");
    let value: Value =
        serde_json::from_slice(body).context("Could not parse translation response.")?;
    let segments = value
        .get(0)
        .and_then(Value::as_array)
        .context("Could not parse translation response.")?;
    let translated: String = segments
        .iter()
        .filter_map(|segment| segment.get(0)?.as_str())
        .collect();
    ensure!(
        !translated.is_empty(),
        "Translation returned an empty result."
    );
    Ok(translated)
}

fn retry_delay(status: StatusCode, attempt: u32, retry_after: Option<&str>) -> Option<Duration> {
    if !matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
    ) || attempt >= 3
    {
        return None;
    }
    let seconds = retry_after
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(1 << attempt);
    Some(Duration::from_secs(seconds.min(10)))
}

fn one(client: &Client, text: &str, target: &str, active: &impl Fn() -> bool) -> Result<String> {
    for attempt in 0..4 {
        ensure!(active(), "Translation cancelled.");
        let response = client
            .get(SERVICE)
            .query(&[
                ("client", "gtx"),
                ("sl", "auto"),
                ("tl", target),
                ("dt", "t"),
                ("q", text),
            ])
            .send()
            // Network errors must not disclose the private source text via
            // the request URL in a dialog or log file.
            .map_err(reqwest::Error::without_url)
            .context("Could not reach Google Translate.")?;
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|h| h.to_str().ok());
        if let Some(delay) = retry_delay(response.status(), attempt, retry_after) {
            drop(response);
            // A closed window should release the worker promptly even if the
            // service requested a long Retry-After delay.
            let mut remaining = delay;
            while !remaining.is_zero() {
                ensure!(active(), "Translation cancelled.");
                let wait = remaining.min(Duration::from_millis(100));
                std::thread::sleep(wait);
                remaining -= wait;
            }
            continue;
        }
        ensure!(
            response.status().is_success(),
            "Translation failed ({}).",
            response.status()
        );
        let mut bytes = Vec::new();
        response
            .take(RESPONSE_LIMIT + 1)
            .read_to_end(&mut bytes)
            .context("Could not read translation response.")?;
        ensure!(
            bytes.len() as u64 <= RESPONSE_LIMIT,
            "Translation response was too large."
        );
        return parse(&bytes);
    }
    bail!("Translation failed after four attempts.")
}

/// Translate the given text using Google's public translation endpoint. This
/// is the sole networked operation in the library. Never invoked by OCR.
pub fn translate(text: &str, target: &str) -> Result<String> {
    translate_while(text, target, || true)
}

/// Stop before the next request if the window or translation was dismissed.
/// Already running HTTP operations remain limited by the client timeout.
pub fn translate_while(text: &str, target: &str, active: impl Fn() -> bool) -> Result<String> {
    if text.trim().is_empty() {
        return Ok(text.to_owned());
    }
    ensure!(
        LANGUAGES.iter().any(|(code, _)| *code == target),
        "Unsupported translation language."
    );
    ensure!(active(), "Translation cancelled.");
    let client = Client::builder()
        .user_agent("Mozilla/5.0")
        .https_only(true)
        .redirect(Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?;
    batch(text, |query| one(&client, query, target, &active))
}

// URL form escaping encodes everything except alphanumerics, * - . _ and space.
// Calculate the byte cost of Unicode fragments without splitting a UTF-8 scalar.
fn cost(c: char) -> usize {
    if c.is_ascii_alphanumeric() || matches!(c, '*' | '-' | '.' | '_' | ' ') {
        1
    } else {
        c.len_utf8() * 3
    }
}

fn split_long(mut text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    while !text.is_empty() {
        let mut length = 0;
        let mut word_break = None;
        let mut end = text.len();
        for (byte, c) in text.char_indices() {
            length += cost(c);
            if length > REQUEST_LIMIT {
                end = word_break.unwrap_or(byte);
                break;
            }
            if c.is_whitespace() {
                word_break = Some(byte + c.len_utf8());
            }
        }
        parts.push(&text[..end]);
        text = &text[end..];
    }
    parts
}

fn single_line(reply: String) -> String {
    if !reply.contains(['\n', '\r']) {
        return reply;
    }
    reply
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn batch(text: &str, mut request: impl FnMut(&str) -> Result<String>) -> Result<String> {
    let mut lines: Vec<_> = text
        .split('\n')
        .map(|s| s.trim_end_matches('\r').to_owned())
        .collect();
    let indices: Vec<_> = (0..lines.len())
        .filter(|&i| !lines[i].trim().is_empty())
        .collect();
    let mut remaining = indices.as_slice();
    while let Some(&first) = remaining.first() {
        let mut length = 0;
        let mut count = 0;
        for &i in remaining {
            length +=
                lines[i].trim().chars().map(cost).sum::<usize>() + if count > 0 { 3 } else { 0 };
            if length > REQUEST_LIMIT {
                break;
            }
            count += 1;
        }
        if count == 0 {
            let mut translated = String::new();
            for segment in split_long(lines[first].trim()) {
                translated.push_str(single_line(request(segment.trim())?).trim());
                if segment.ends_with(char::is_whitespace) {
                    translated.push(' ');
                }
            }
            lines[first] = translated;
            remaining = &remaining[1..];
            continue;
        }
        let chunk = &remaining[..count];
        remaining = &remaining[count..];
        if count > 1 {
            let joined = chunk
                .iter()
                .map(|&i| lines[i].trim())
                .collect::<Vec<_>>()
                .join("\n");
            let result = request(&joined)?;
            let split: Vec<_> = result.lines().collect();
            if split.len() == count {
                for (&i, translated) in chunk.iter().zip(split) {
                    lines[i] = translated.trim().into();
                }
                continue;
            }
        }
        // A merged or split reply cannot safely be attached to source boxes.
        for &i in chunk {
            lines[i] = single_line(request(lines[i].trim())?);
        }
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlays_preserve_line_order_and_sample_local_backgrounds() {
        let image = RgbaImage::from_fn(100, 80, |_, y| {
            image::Rgba(if y < 30 {
                [9, 20, 75, 255]
            } else {
                [8, 8, 8, 0]
            })
        });
        let scan = Scan {
            lines: vec![
                crate::Line {
                    text: "Hello".into(),
                    words: vec![],
                    bounds: Rect::new(0, 0, 40, 9),
                },
                crate::Line {
                    text: "world".into(),
                    words: vec![],
                    bounds: Rect::new(10, 60, 100, 20),
                },
            ],
            ..Default::default()
        };
        let overlays = translation_overlays(&image, &scan, "Hola\nmundo").unwrap();
        assert_eq!(overlays[0].background, [9, 20, 75]);
        assert_eq!(overlays[0].bounds, Rect::new(0, 0, 41, 10));
        assert_eq!(overlays[0].font_size, 8.);
        assert_eq!(overlays[1].text, "mundo");
        assert_eq!(overlays[1].background, [255; 3]);
        assert_eq!(overlays[1].bounds, Rect::new(9, 59, 91, 21));
        assert!(translation_overlays(&image, &scan, "merged").is_err());
        assert_eq!(
            translation_overlays(&image, &scan, "Hola\n").unwrap().len(),
            1
        );
    }

    #[test]
    fn a_wrapped_reply_stays_with_its_own_source_box() {
        let result = batch("hello\nworld", |query| {
            Ok(match query {
                "hello\nworld" => "merged",
                "hello" => "Buenos\r\ndías",
                "world" => "mundo\n",
                _ => unreachable!(),
            }
            .into())
        })
        .unwrap();
        assert_eq!(result, "Buenos días\nmundo");
    }

    #[test]
    fn cancelled_translation_stops_before_creating_a_client() {
        let error = translate_while("example", "fr", || false).unwrap_err();
        assert_eq!(error.to_string(), "Translation cancelled.");
    }

    #[test]
    fn parse_all_segments_and_reject_malformed_responses() {
        let body = br#"[[["Bonjour ","Hello"],["et au revoir","goodbye"]],null,"en"]"#;
        assert_eq!(parse(body).unwrap(), "Bonjour et au revoir");
        for broken in ["", "{}", "[]", "[[]]", "[[[]]]", "{} bad"] {
            assert!(parse(broken.as_bytes()).is_err());
        }
    }

    #[test]
    fn group_lines_and_keep_whitespace() {
        let mut calls = 0;
        let result = batch(
            "Hello & goodbye\n \n\tGood morning \nHow are you?\n",
            |request| {
                calls += 1;
                assert_eq!(request, "Hello & goodbye\nGood morning\nHow are you?");
                Ok("Hola y adiós\nBuenos días\n¿Cómo estás?".into())
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(result, "Hola y adiós\n \nBuenos días\n¿Cómo estás?\n");
        assert_eq!(translate(" \t\n", "en").unwrap(), " \t\n");
        assert!(translate("hello", "zz&x=test").is_err());
    }

    #[test]
    fn merged_reply_triggers_individual_retries() {
        let result = batch("Hello\nGood morning", |request| {
            Ok(match request {
                "Hello\nGood morning" => "Hola, buenos días",
                "Hello" => "Hola",
                _ => "Buenos días",
            }
            .into())
        })
        .unwrap();
        assert_eq!(result, "Hola\nBuenos días");
    }

    #[test]
    fn escaped_length_limit_applies_to_very_long_unicode_lines() {
        let source = format!("{}\n\n{}", "😀語".repeat(2200), "word ".repeat(2200));
        let result = batch(&source, |s| {
            assert!(!s.is_empty() && s.chars().map(cost).sum::<usize>() <= REQUEST_LIMIT);
            Ok(s.into())
        })
        .unwrap();
        assert_eq!(result, source.trim_end());
    }

    #[test]
    fn throttling_respects_backoff_and_ceiling() {
        let delays = (0..4)
            .map(|n| retry_delay(StatusCode::TOO_MANY_REQUESTS, n, None).map(|d| d.as_secs()))
            .collect::<Vec<_>>();
        assert_eq!(delays, [Some(1), Some(2), Some(4), None]);
        assert_eq!(
            retry_delay(StatusCode::SERVICE_UNAVAILABLE, 2, Some("90")),
            Some(Duration::from_secs(10))
        );
        assert_eq!(retry_delay(StatusCode::BAD_REQUEST, 1, None), None);
    }
}
