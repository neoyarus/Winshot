use chrono::{DateTime, Local};
use std::path::PathBuf;
use unicode_segmentation::UnicodeSegmentation;

pub const DEFAULT_TEMPLATE: &str = "Screenshot {date} at {time}";
pub const DEFAULT_RECORDING_TEMPLATE: &str = "Recording {date} at {time}";
const COMPONENT_BYTES: usize = 200;

/// Capture metadata for Winshot's filename templates. Substitutions are literal
/// text. Only forward slashes in the template create subdirectories.
#[derive(Debug, Clone)]
pub struct NameContext<'a> {
    pub app: &'a str,
    pub window: &'a str,
    pub index: Option<u32>,
    pub date: DateTime<Local>,
    pub no_app_template: &'a str,
    pub fallback: &'a str,
}

impl Default for NameContext<'_> {
    fn default() -> Self {
        Self {
            app: "",
            window: "",
            index: None,
            date: Local::now(),
            no_app_template: "",
            fallback: DEFAULT_TEMPLATE,
        }
    }
}

impl NameContext<'_> {
    /// The fixed example shown while editing filename templates in Settings.
    pub fn preview(recording: bool) -> Self {
        use chrono::TimeZone;
        Self {
            app: "Safari",
            window: if recording { "" } else { "Example Window" },
            index: Some(1),
            date: Local
                .with_ymd_and_hms(2026, 4, 17, 14, 22, 5)
                .earliest()
                .unwrap_or_else(Local::now),
            no_app_template: "",
            fallback: if recording {
                DEFAULT_RECORDING_TEMPLATE
            } else {
                DEFAULT_TEMPLATE
            },
        }
    }

    fn app_name(&self) -> &str {
        let name = self.app.trim();
        if name.eq_ignore_ascii_case("winshot") {
            ""
        } else {
            name
        }
    }

    /// A single safe path component, without an extension.
    pub fn filename(&self, template: &str) -> String {
        for source in [template, self.fallback] {
            let component = self.render(source);
            if !component.is_empty() {
                return component;
            }
        }
        "Untitled".to_owned()
    }

    /// A relative path without an extension.
    pub fn relative_path(&self, template: &str) -> PathBuf {
        let mut source = if template.trim().is_empty() {
            self.fallback
        } else {
            template
        };
        if self.app_name().is_empty()
            && source.contains("{app}")
            && !self.no_app_template.trim().is_empty()
        {
            source = self.no_app_template;
        }
        let path: PathBuf = source
            .split('/')
            .map(|part| self.render(part))
            .filter(|part| !part.is_empty())
            .collect();
        if path.as_os_str().is_empty() {
            self.filename(self.fallback).into()
        } else {
            path
        }
    }

    fn render(&self, mut source: &str) -> String {
        let mut result = String::new();
        let date = |format: &str| self.date.format(format).to_string();
        while let Some((before, rest)) = source.split_once('{') {
            let Some((token, tail)) = rest.split_once('}') else {
                break;
            };
            result.push_str(before);
            source = tail;
            match token {
                "app" => result.push_str(self.app_name()),
                "window" => result.push_str(self.window.trim()),
                "index" => {
                    if let Some(value) = self.index {
                        result.push_str(&value.to_string());
                    }
                }
                "random" => {
                    const CHARS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
                    for _ in 0..8 {
                        result.push(CHARS[fastrand::usize(..CHARS.len())] as char);
                    }
                }
                "unix" => result.push_str(&self.date.timestamp().to_string()),
                "date" => result.push_str(&date("%Y-%m-%d")),
                "time" => result.push_str(&date("%H-%M-%S")),
                "timestamp" => result.push_str(&date("%Y-%m-%d_%H-%M-%S")),
                "yyyy" => result.push_str(&date("%Y")),
                "MM" => result.push_str(&date("%m")),
                "dd" => result.push_str(&date("%d")),
                "HH" => result.push_str(&date("%H")),
                "mm" => result.push_str(&date("%M")),
                "ss" => result.push_str(&date("%S")),
                "ms" => result.push_str(&date("%3f")),
                _ => {
                    result.push('{');
                    result.push_str(token);
                    result.push('}');
                }
            }
        }
        result.push_str(source);
        sanitize(&result)
    }
}

/// Format a single filename stem using the current local time.
pub fn format_filename(template: &str) -> String {
    NameContext::default().filename(template)
}

/// Sanitize a component for Windows, truncating at a whole grapheme and leaving
/// room for the extension and a collision suffix.
pub fn sanitize(value: &str) -> String {
    let clean: String = value
        .chars()
        .filter_map(|ch| match ch {
            '/' | '\\' | ':' | '|' | '\0' | '<' | '>' | '"' | '?' | '*' => Some('-'),
            ch if ch.is_control() => None,
            _ => Some(ch),
        })
        .collect();
    let name = fit(clean.trim(), COMPONENT_BYTES);
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let port = device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"));
    if matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || port.is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
    {
        format!("_{}", fit(name, COMPONENT_BYTES - 1))
    } else {
        name.to_owned()
    }
}

fn fit(value: &str, max: usize) -> &str {
    let end = value
        .grapheme_indices(true)
        .find(|(i, g)| i + g.len() > max)
        .map_or(value.len(), |(i, _)| i);
    value[..end].trim_end_matches(|c: char| c == '.' || c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn settings_preview_uses_the_original_example_for_both_output_types() {
        let screenshot = NameContext::preview(false);
        let recording = NameContext::preview(true);
        assert_eq!(screenshot.filename(""), "Screenshot 2026-04-17 at 14-22-05");
        assert_eq!(recording.filename(""), "Recording 2026-04-17 at 14-22-05");
        assert_eq!(
            screenshot.filename("{app} {index} {window}"),
            "Safari 1 Example Window"
        );
        assert_eq!(recording.filename("{app} {index} {window}"), "Safari 1");
    }

    #[test]
    fn tokens_are_expanded_once() {
        let date = Local.with_ymd_and_hms(2026, 4, 20, 13, 14, 15).unwrap()
            + chrono::Duration::milliseconds(271);
        let info = NameContext {
            date,
            app: " Editor ",
            window: "work/{date}|{random}",
            index: Some(4),
            ..Default::default()
        };
        assert_eq!(info.filename(""), "Screenshot 2026-04-20 at 13-14-15");
        assert_eq!(
            info.filename(DEFAULT_RECORDING_TEMPLATE),
            "Recording 2026-04-20 at 13-14-15"
        );
        assert_eq!(info.filename("{timestamp} {unix} {yyyy} {MM} {dd} {HH} {mm} {ss} {ms} {app} {index} {window} {Date}"),
            format!("2026-04-20_13-14-15 {} 2026 04 20 13 14 15 271 Editor 4 work-{{date}}-{{random}} {{Date}}", date.timestamp()));
        assert_eq!(info.filename("unfinished {"), "unfinished {");
        assert_eq!(
            info.relative_path("/../{yyyy}/./{MM}//{app}-{window}/"),
            PathBuf::from("2026")
                .join("04")
                .join("Editor-work-{date}-{random}")
        );
        let no_app = NameContext {
            app: " WINshot ",
            no_app_template: "no-app/{dd}",
            ..info
        };
        assert_eq!(
            no_app.relative_path("{app}/{window}"),
            PathBuf::from("no-app").join("20")
        );
        assert_eq!(
            no_app.relative_path("../.."),
            PathBuf::from("Screenshot 2026-04-20 at 13-14-15")
        );
        assert_eq!(
            NameContext {
                fallback: ".",
                ..no_app
            }
            .filename(" . . "),
            "Untitled"
        );
        let random = format_filename("{random} {random}");
        let (first, second) = random.split_once(' ').unwrap();
        assert!(first.len() == 8 && second.len() == 8 && first != second);
        assert!(
            first
                .chars()
                .chain(second.chars())
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        );
    }

    #[test]
    fn handles_unsafe_windows_names_and_whole_graphemes() {
        for (input, expected) in [
            (
                " c:/Windows\\?\\System* <data>|.   ",
                "c--Windows---System- -data--",
            ),
            ("re\nmov\te\u{1}\u{82}\0me", "remove-me"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("COM¹.dat", "_COM¹.dat"),
            ("LPT9", "_LPT9"),
            ("Lpt² .foo", "_Lpt² .foo"),
            ("COM0", "COM0"),
            ("..", ""),
            ("  . .  ", ""),
            ("read:secret", "read-secret"),
        ] {
            assert_eq!(sanitize(input), expected);
        }
        let prefix = "é".repeat(98);
        assert_eq!(sanitize(&format!("{prefix}👩🏽‍💻")), prefix);
        assert_eq!(fit("name. more", 6), "name");
    }
}
