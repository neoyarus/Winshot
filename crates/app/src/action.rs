use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use url::Url;

/// Values correspond to the original hotkey slots. The first thirteen are
/// user-bindable. Commands from the URL handler have a smaller allowlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Action {
    Area = 1,
    Screen,
    Record,
    RecordScreen,
    History,
    Ocr,
    Quick,
    Scroll,
    Clipboard,
    Last,
    Pin,
    ClearHistory,
    Gif,
    OpenImage,
    OpenVideo,
    Recordings,
    Settings,
    Update,
    Stop,
    Quit,
}

impl Action {
    pub const BINDABLE: [Self; 13] = [
        Self::Area,
        Self::Screen,
        Self::Record,
        Self::RecordScreen,
        Self::History,
        Self::Ocr,
        Self::Quick,
        Self::Scroll,
        Self::Clipboard,
        Self::Last,
        Self::Pin,
        Self::ClearHistory,
        Self::Gif,
    ];
    pub const CAPTURES: [Self; 6] = [
        Self::Area,
        Self::Screen,
        Self::Ocr,
        Self::Quick,
        Self::Last,
        Self::Scroll,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Area => "Capture Area",
            Self::Screen => "Capture Screen",
            Self::Record => "Record Area",
            Self::RecordScreen => "Record Screen",
            Self::History => "Show History Panel",
            Self::Ocr => "Capture OCR & QR",
            Self::Quick => "Quick Capture",
            Self::Scroll => "Scroll Capture",
            Self::Clipboard => "Open from Clipboard",
            Self::Last => "Capture Last Area",
            Self::Pin => "Pin from Clipboard",
            Self::ClearHistory => "Clear History",
            Self::Gif => "Record GIF",
            Self::OpenImage => "Open Image...",
            Self::OpenVideo => "Open Video...",
            Self::Recordings => "Show Recordings in Finder",
            Self::Settings => "Settings...",
            Self::Update => "Check for Updates...",
            Self::Stop => "Stop Recording",
            Self::Quit => "Quit macshot",
        }
    }

    pub fn menu_key(self) -> &'static str {
        match self {
            Self::Area => "captureArea",
            Self::Screen => "captureScreen",
            Self::Ocr => "captureOCR",
            Self::Quick => "quickCapture",
            Self::Last => "captureLastArea",
            Self::Scroll => "scrollCapture",
            _ => "",
        }
    }

    pub fn prefix(self) -> &'static str {
        match self {
            Self::Area => "hotkey",
            Self::Screen => "hotkeyFullScreen",
            Self::Record => "hotkeyRecord",
            Self::RecordScreen => "hotkeyRecordFullScreen",
            Self::History => "hotkeyHistory",
            Self::Ocr => "hotkeyOCR",
            Self::Quick => "hotkeyQuickCapture",
            Self::Scroll => "hotkeyScrollCapture",
            Self::Clipboard => "hotkeyOpenClipboard",
            Self::Last => "hotkeyCaptureLastArea",
            Self::Pin => "hotkeyPinClipboard",
            Self::ClearHistory => "hotkeyClearHistory",
            Self::Gif => "hotkeyRecordGIF",
            _ => unreachable!("not a shortcut slot"),
        }
    }

    pub fn defaults(self) -> Vec<Chord> {
        let key = match self {
            Self::Area => b'X',
            Self::Screen => b'F',
            Self::Record => b'R',
            Self::History => b'H',
            Self::Ocr => b'T',
            Self::Quick => b'S',
            _ => return vec![],
        };
        let mut keys = vec![Chord::new(key, 6)];
        if self == Self::Area {
            keys.extend([Chord::new(0x2c, 0), Chord::new(b'S', 12)]);
        }
        keys
    }

    pub fn is_record(self) -> bool {
        matches!(self, Self::Record | Self::RecordScreen | Self::Gif)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chord {
    pub key_code: u8,
    pub modifiers: u8,
}
impl Chord {
    pub const fn new(key_code: u8, modifiers: u8) -> Self {
        Self {
            key_code,
            modifiers,
        }
    }
    pub fn valid(self) -> bool {
        !matches!(self.key_code,0|255|0x10..=0x12|0x5b|0x5c|0xa0..=0xa5)
            && self.modifiers < 16
            && (self.modifiers != 0 || matches!(self.key_code, 0x2c | 0x70..=0x87))
    }
    pub fn label(self) -> String {
        let mut key = String::new();
        for (mask, name) in [(2, "Ctrl+"), (1, "Alt+"), (4, "Shift+"), (8, "Win+")] {
            if self.modifiers & mask != 0 {
                key.push_str(name);
            }
        }
        key.push_str(&match self.key_code {
            0x70..=0x87 => format!("F{}", self.key_code - 0x6f),
            b'A'..=b'Z' | b'0'..=b'9' => (self.key_code as char).to_string(),
            0x2c => "PrtScn".into(),
            0x20 => "Space".into(),
            0x0d => "Enter".into(),
            0x09 => "Tab".into(),
            0x08 => "Backspace".into(),
            0x2e => "Delete".into(),
            0x1b => "Esc".into(),
            0x25 => "←".into(),
            0x27 => "→".into(),
            0x26 => "↑".into(),
            0x28 => "↓".into(),
            0x21 => "PgUp".into(),
            0x22 => "PgDn".into(),
            0x23 => "End".into(),
            0x24 => "Home".into(),
            0xbc => ",".into(),
            0xbe => ".".into(),
            0xbf => "/".into(),
            0xba => ";".into(),
            0xdb => "[".into(),
            0xdd => "]".into(),
            0xdc => "\\".into(),
            0xbd => "-".into(),
            0xbb => "=".into(),
            0xc0 => "§".into(),
            0xde => "'".into(),
            code => format!("Key {code}"),
        });
        key
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Action(Action),
    Args(Vec<String>),
    Open(PathBuf),
    Edit(String),
    Translate(String),
    Delay(u32),
    Reopen,
}

/// Only accept the documented protocol commands. Never feed protocol input
/// back into command-line option parsing or the Windows shell.
pub fn argument(raw: &str, url_scheme: bool) -> Option<Request> {
    use Action::*;
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    if raw == "--reopen" {
        return Some(Request::Reopen);
    }
    if let Some(name) = raw.strip_prefix("--") {
        return match name {
            "capture" => Some(Request::Action(Area)),
            "fullscreen" => Some(Request::Action(Screen)),
            "settings" => Some(Request::Action(Settings)),
            "history" => Some(Request::Action(History)),
            "record" => Some(Request::Action(Record)),
            "stop-recording" => Some(Request::Action(Stop)),
            _ => None,
        };
    }
    if raw
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("winshot:"))
    {
        if !url_scheme {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
            return None;
        }
        let value = |key: &str| {
            url.query_pairs()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.into_owned())
                .filter(|s| !s.is_empty() && !s.contains('\0'))
        };
        return Some(Request::Action(
            match url.host_str()?.to_ascii_lowercase().as_str() {
                "capture" => Area,
                "capture-fullscreen" => Screen,
                "capture-last" => Last,
                "quick-capture" => Quick,
                "ocr" => Ocr,
                "record" => Record,
                "record-fullscreen" => RecordScreen,
                "scroll-capture" => Scroll,
                "history" => History,
                "settings" => Settings,
                "stop-recording" => Stop,
                "ocr-translate" => {
                    return Some(Request::Translate(
                        value("target").unwrap_or_default().trim().to_owned(),
                    ));
                }
                "open" => {
                    let path = PathBuf::from(value("file")?);
                    return local_file(&path).then_some(Request::Open(path));
                }
                "edit" => {
                    let id = value("id")?;
                    return valid_id(&id).then_some(Request::Edit(id));
                }
                _ => return None,
            },
        ));
    }
    if raw
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        let path = Url::parse(raw).ok()?.to_file_path().ok()?;
        return local_file(&path).then_some(Request::Open(path));
    }
    Some(Request::Open(PathBuf::from(raw)))
}

fn local_file(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    path.is_absolute()
        && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn forward_arguments(args: Vec<String>) -> Vec<String> {
    if args.is_empty() {
        return vec!["--reopen".into()];
    }
    args.into_iter()
        .map(|s| {
            if s.starts_with("--")
                || s.get(..8)
                    .is_some_and(|p| p.eq_ignore_ascii_case("winshot:"))
                || s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:"))
            {
                s
            } else {
                std::path::absolute(&s)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or(s)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn url_allowlist() {
        assert_eq!(
            argument("winshot://capture-last", true),
            Some(Request::Action(Action::Last))
        );
        assert_eq!(
            argument("WINSHOT://ocr-translate?target=%20fr%20", true),
            Some(Request::Translate("fr".into()))
        );
        assert_eq!(
            argument("winshot://open?file=C%3A%5Cmy%20photo.png", true),
            Some(Request::Open(r"C:\my photo.png".into()))
        );
        for s in [
            "winshot://open?file=--settings",
            "winshot://open?file=\\\\files\\unc\\x.png",
            "winshot://quit",
            "winshot://edit?id=../bad",
            "winshot://user@record",
            "winshot://clear-history",
        ] {
            assert_eq!(argument(s, true), None, "{s}");
        }
        assert_eq!(argument("winshot://record", false), None);
    }
    #[test]
    fn shortcuts() {
        assert_eq!(Action::Area.defaults()[0].label(), "Ctrl+Shift+X");
        assert_eq!(Action::Area.defaults()[2].label(), "Shift+Win+S");
        assert!(Chord::new(0x2c, 0).valid());
        assert!(Chord::new(0x87, 0).valid());
        assert_eq!(Chord::new(0x87, 0).label(), "F24");
        for k in [
            Chord::new(b'A', 0),
            Chord::new(0x88, 0),
            Chord::new(0, 6),
            Chord::new(0xa2, 4),
            Chord::new(b'K', 17),
        ] {
            assert!(!k.valid());
        }
    }
}
