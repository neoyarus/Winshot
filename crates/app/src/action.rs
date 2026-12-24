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
        let key = match self.key_code {
            0x70..=0x87 => format!("F{}", self.key_code - 0x6f),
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
            code => layout_key_name(code).unwrap_or_else(|| format!("Key {code}")),
        };
        winshot_resources::shortcut_display(
            self.modifiers & 2 != 0,
            self.modifiers & 8 != 0,
            self.modifiers & 1 != 0,
            self.modifiers & 4 != 0,
            &key,
        )
    }
}

/// Resolve the unmodified key in the current Windows keyboard layout. This
/// uses a blank key state and flag 4 to leave pending dead keys untouched.
fn layout_key_name(code: u8) -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyNameTextW, GetKeyboardLayout, MAPVK_VK_TO_VSC_EX, MapVirtualKeyExW, ToUnicodeEx,
    };
    let code = u32::from(code);
    let layout = unsafe { GetKeyboardLayout(0) };
    let scan = unsafe { MapVirtualKeyExW(code, MAPVK_VK_TO_VSC_EX, layout) };
    let mut buf = [0u16; 64];
    let n = unsafe {
        ToUnicodeEx(
            code,
            scan & 255,
            [0u8; 256].as_ptr(),
            buf.as_mut_ptr(),
            8,
            4,
            layout,
        )
    };
    if n != 0 && n <= 8 {
        let key = String::from_utf16_lossy(&buf[..n.max(1) as usize]);
        if !key.chars().any(char::is_control) {
            return Some(key.to_uppercase());
        }
    }
    let info = ((scan & 255) << 16) | (u32::from(scan >= 0xe000) << 24);
    let n = unsafe { GetKeyNameTextW(info as i32, buf.as_mut_ptr(), buf.len() as i32) };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Action(Action),
    Args(Vec<String>),
    Open(PathBuf),
    Edit(String),
    CopyHistory(String),
    Translate(String),
    Delay(u32),
    Reopen,
}

/// Only accept the documented protocol commands. Never feed protocol input
/// back into command-line option parsing or the Windows shell.
pub fn argument(raw: &str, url_scheme: bool) -> Option<Request> {
    use Action::*;
    if raw.trim().is_empty() || raw.contains('\0') {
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
        // These are URI components, not an HTML form. A literal plus
        // belongs to the filename and only percent escapes are decoded.
        let value = |key: &str| {
            let query = url.query()?.replace('+', "%2B");
            query
                .split('&')
                .filter(|item| item.contains('='))
                .find_map(|item| {
                    let (k, v) = url::form_urlencoded::parse(item.as_bytes()).next()?;
                    (k == key).then(|| v.into_owned())
                })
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
        .filter(|s| !s.trim().is_empty())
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
    fn original_uri_decoding_keeps_plus_unicode_and_the_first_matching_value() {
        let expected = Request::Open(r"C:\C++\Été + 雪 & 100%.png".into());
        for uri in [
            "winshot://open?%66ile=C%3A%5CC++%5C%C3%89t%C3%A9%20+%20%E9%9B%AA%20%26%20100%25.png",
            "winshot://open?file&file=C%3A%5CC%2B%2B%5CÉté%20+%20雪%20%26%20100%25.png&file=D%3A%5Cother.png",
            "file:///C:/C++/%C3%89t%C3%A9%20+%20%E9%9B%AA%20%26%20100%25.png",
        ] {
            assert_eq!(argument(uri, true), Some(expected.clone()), "{uri}");
        }
        assert_eq!(
            argument("winshot://open?file=&file=C:/other.png", true),
            None
        );
        assert_eq!(
            argument("winshot://open?file=C:/bad%00name.png", true),
            None
        );
        assert_eq!(
            argument("winshot://ocr-translate?target=%20ja%20&target=en", true),
            Some(Request::Translate("ja".into()))
        );
        assert_eq!(argument("   ", true), None);
        assert!(forward_arguments(vec![" ".to_owned()]).is_empty());
        assert_eq!(forward_arguments(vec![]), ["--reopen"]);
    }

    #[test]
    fn shortcuts() {
        assert!(
            Action::Area.defaults()[0]
                .label()
                .starts_with("Ctrl+Shift+")
        );
        assert!(Action::Area.defaults()[2].label().starts_with("Win+Shift+"));
        assert_eq!(Chord::new(0x70, 15).label(), "Ctrl+Win+Alt+Shift+F1");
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
