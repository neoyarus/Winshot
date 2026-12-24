//! Rich text as the C# app stores it: RTF, with the exact runs repeated in a destination other readers skip.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::model::{RichText, TextAlign, TextRun, TextStyle};

const MARKER: &str = r"{\*\winshotruns ";
pub(crate) const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StoredText {
    alignment: i64,
    runs: Vec<StoredRun>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
#[derive(Default)]
struct StoredRun {
    text: Option<String>,
    font_family: Option<String>,
    font_size: Option<f64>,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    foreground: Option<String>,
}

pub(crate) fn write(rich: &RichText) -> Vec<u8> {
    let mut fonts: Vec<&str> = vec!["Segoe UI"];
    let mut colors: Vec<Color> = Vec::new();
    let mut body = String::new();
    for TextRun { text, style } in &rich.runs {
        let family = style.font_family.as_deref().unwrap_or("Segoe UI");
        let font = index_of(&mut fonts, family);
        let color = index_of(&mut colors, style.color.unwrap_or(Color::BLACK)) + 1;
        // Canvas units are 1/96 inch and RTF counts half points.
        let size = (style.font_size.unwrap_or(20.0) * 1.5).round();
        body += &format!(r"{{\f{font}\fs{size}\cf{color}");
        for (on, word) in
            [(style.bold, r"\b"), (style.italic, r"\i"), (style.underline, r"\ul"), (style.strikethrough, r"\strike")]
        {
            if on {
                body += word;
            }
        }
        body.push(' ');
        for unit in text.replace("\r\n", "\n").encode_utf16() {
            match unit {
                0x5C | 0x7B | 0x7D => body.extend(['\\', unit as u8 as char]),
                0x0A | 0x0D => body += r"\line ",
                0x20..0x7F => body.push(unit as u8 as char),
                _ => body += &format!(r"\u{}?", unit as i16),
            }
        }
        body.push('}');
    }
    let fonts: String = fonts
        .iter()
        .enumerate()
        .map(|(i, f)| format!(r"{{\f{i}\fnil {};}}", f.replace(|c: char| !c.is_ascii() || r"\{};".contains(c), "")))
        .collect();
    let colors: String = colors.iter().map(|c| format!(r"\red{}\green{}\blue{};", c.r, c.g, c.b)).collect();
    let align = [r"\ql", r"\qr", r"\qc", r"\qj"][rich.align as usize];
    let stored = StoredText {
        alignment: rich.align as i64,
        runs: rich
            .runs
            .iter()
            .map(|TextRun { text, style }| StoredRun {
                text: Some(text.clone()),
                font_family: style.font_family.as_deref().map(str::to_owned),
                font_size: style.font_size,
                bold: style.bold,
                italic: style.italic,
                underline: style.underline,
                strikethrough: style.strikethrough,
                foreground: style.color.map(Color::hex_argb),
            })
            .collect(),
    };
    let stored = BASE64.encode(serde_json::to_vec(&stored).expect("runs are plain data"));
    format!(
        r"{{\rtf1\ansi\deff0{{\fonttbl{fonts}}}{{\colortbl;{colors}}}\uc1\pard{align} {body}\par{MARKER}{stored}}}}}"
    )
    .into_bytes()
}

fn index_of<T: PartialEq>(list: &mut Vec<T>, item: T) -> usize {
    list.iter().position(|x| *x == item).unwrap_or_else(|| {
        list.push(item);
        list.len() - 1
    })
}

pub(crate) fn read(rtf: &[u8]) -> Option<RichText> {
    if rtf.len() > MAX_BYTES || !rtf.starts_with(br"{\rtf") {
        return None;
    }
    let text: String = rtf.iter().map(|b| *b as char).collect();
    if let Some(start) = text.rfind(MARKER) {
        let tail = &text[start + MARKER.len()..];
        let stored: StoredText = serde_json::from_slice(&BASE64.decode(&tail[..tail.find('}')?]).ok()?).ok()?;
        let runs = stored.runs.into_iter().map(|r| TextRun {
            text: r.text.unwrap_or_default(),
            style: TextStyle {
                font_family: r.font_family.map(Into::into),
                font_size: r.font_size.map(|s| if s.is_finite() { s.clamp(1.0, 4096.0) } else { 20.0 }),
                bold: r.bold,
                italic: r.italic,
                underline: r.underline,
                strikethrough: r.strikethrough,
                color: r.foreground.as_deref().and_then(Color::parse_hex),
            },
        });
        let align = TextAlign::from_raw(stored.alignment).unwrap_or_default();
        return Some(RichText { runs: runs.collect(), align });
    }
    Some(Reader::default().read(rtf))
}

#[derive(Clone, Default)]
struct State {
    style: TextStyle,
    /// What the group's text means.
    destination: Destination,
    /// Fallback characters after a `\u` escape.
    unicode_skip: usize,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Destination {
    #[default]
    Body,
    Fonts,
    Colors,
    Skip,
}

/// A reader for ordinary RTF: fonts, sizes, colors, the four letter styles, alignment and line breaks.
#[derive(Default)]
struct Reader {
    state: State,
    stack: Vec<State>,
    fonts: Vec<(i64, String)>,
    colors: Vec<Option<Color>>,
    color: Option<[u8; 3]>,
    out: RichText,
    units: Vec<u16>,
}

impl Reader {
    fn read(mut self, rtf: &[u8]) -> RichText {
        self.state.unicode_skip = 1;
        let mut i = 0;
        let mut skip = 0;
        while i < rtf.len() {
            let b = rtf[i];
            i += 1;
            match b {
                b'{' => {
                    self.flush();
                    self.stack.push(self.state.clone());
                }
                b'}' => {
                    self.flush();
                    self.state = self.stack.pop().unwrap_or_default();
                }
                b'\r' | b'\n' => {}
                b'\\' => {
                    let Some(&c) = rtf.get(i) else { break };
                    if c.is_ascii_alphabetic() {
                        let word_end = i + rtf[i..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
                        let word = std::str::from_utf8(&rtf[i..word_end]).unwrap_or_default();
                        let mut end = word_end + usize::from(rtf.get(word_end) == Some(&b'-'));
                        end += rtf[end..].iter().take_while(|c| c.is_ascii_digit()).count();
                        let value = std::str::from_utf8(&rtf[word_end..end]).ok().and_then(|v| v.parse::<i64>().ok());
                        i = end + usize::from(rtf.get(end) == Some(&b' '));
                        if word == "u" {
                            self.units.push(value.unwrap_or(0) as u16);
                            skip = self.state.unicode_skip;
                        } else {
                            self.word(word, value);
                        }
                    } else if c == b'\'' {
                        let hex = rtf.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
                        i += 3;
                        let code = hex.and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(b'?');
                        if skip > 0 {
                            skip -= 1;
                        } else {
                            self.character(windows_1252(code));
                        }
                    } else {
                        i += 1;
                        match c {
                            b'*' => self.state.destination = Destination::Skip,
                            b'~' => self.character('\u{A0}'),
                            b'\r' | b'\n' => self.line_break(),
                            b'\\' | b'{' | b'}' => self.character(c as char),
                            _ => {}
                        }
                    }
                }
                _ if skip > 0 => skip -= 1,
                _ => self.character(windows_1252(b)),
            }
        }
        self.flush();
        // The last paragraph mark ends the text instead of adding a line.
        if let Some(last) = self.out.runs.last_mut()
            && last.text.ends_with('\n')
        {
            last.text.pop();
        }
        self.out.runs.retain(|r| !r.text.is_empty());
        self.out
    }

    fn character(&mut self, c: char) {
        match self.state.destination {
            Destination::Body => self.units.extend(c.encode_utf16(&mut [0; 2]).iter()),
            Destination::Fonts if c != ';' => {
                if let Some((_, name)) = self.fonts.last_mut() {
                    name.push(c);
                }
            }
            Destination::Colors if c == ';' => {
                let color = self.color.take().map(|[r, g, b]| Color::rgb(r, g, b));
                self.colors.push(color);
            }
            _ => {}
        }
    }

    fn line_break(&mut self) {
        if self.state.destination == Destination::Body {
            self.units.push(b'\n' as u16);
        }
    }

    fn flush(&mut self) {
        let text = String::from_utf16_lossy(&std::mem::take(&mut self.units));
        if text.is_empty() || self.state.destination != Destination::Body {
            return;
        }
        match self.out.runs.last_mut() {
            Some(last) if last.style == self.state.style => last.text += &text,
            _ => self.out.runs.push(TextRun { text, style: self.state.style.clone() }),
        }
    }

    fn word(&mut self, word: &str, value: Option<i64>) {
        match word {
            "par" | "line" => return self.line_break(),
            "tab" => return self.character('\t'),
            "fonttbl" => self.state.destination = Destination::Fonts,
            "colortbl" => self.state.destination = Destination::Colors,
            "stylesheet" | "info" | "pict" | "header" | "footer" | "listtable" | "themedata" => {
                self.state.destination = Destination::Skip;
            }
            "uc" => self.state.unicode_skip = value.unwrap_or(1).max(0) as usize,
            "red" | "green" | "blue" => {
                let rgb = self.color.get_or_insert_default();
                rgb[["red", "green", "blue"].iter().position(|w| *w == word).unwrap_or(0)] = value.unwrap_or(0) as u8;
            }
            "f" if self.state.destination == Destination::Fonts => {
                self.fonts.push((value.unwrap_or(0), String::new()));
            }
            _ => {}
        }
        if self.state.destination != Destination::Body {
            return;
        }
        let on = value != Some(0);
        let mut style = self.state.style.clone();
        match word {
            "f" => {
                let name = self.fonts.iter().find(|(i, _)| Some(*i) == value).map(|(_, n)| n.trim());
                style.font_family = name.filter(|n| !n.is_empty()).map(Into::into);
            }
            "fs" => style.font_size = value.map(|v| (v as f64 / 1.5).clamp(1.0, 4096.0)),
            "cf" => style.color = value.and_then(|v| self.colors.get(v as usize).copied().flatten()),
            "b" => style.bold = on,
            "i" => style.italic = on,
            "ul" => style.underline = on,
            "ulnone" => style.underline = false,
            "strike" => style.strikethrough = on,
            "plain" => style = TextStyle::default(),
            "ql" => self.out.align = TextAlign::Left,
            "qr" => self.out.align = TextAlign::Right,
            "qc" => self.out.align = TextAlign::Center,
            "qj" => self.out.align = TextAlign::Justify,
            _ => {}
        }
        if style != self.state.style {
            self.flush();
            self.state.style = style;
        }
    }
}

fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘',
        '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    if (0x80..0xA0).contains(&b) { HIGH[b as usize - 0x80] } else { b as char }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_text_survives_a_round_trip() {
        let style = |bold, color| TextStyle {
            font_family: Some("Georgia".into()),
            font_size: Some(24.4),
            bold,
            color,
            ..TextStyle::default()
        };
        let rich = RichText {
            runs: vec![
                TextRun { text: "Rich {1}\\".into(), style: style(true, Some(Color::GREEN.with_alpha(0.7))) },
                TextRun { text: "\nтекст 🎯".into(), style: style(false, None) },
            ],
            align: TextAlign::Center,
        };
        assert_eq!(read(&write(&rich)), Some(rich));
    }

    #[test]
    fn ordinary_rtf_is_read_without_the_stored_runs() {
        let rtf = br"{\rtf1\ansi{\fonttbl{\f0\fswiss Helvetica;}{\f1 Georgia;}}{\colortbl;\red255\green0\blue0;}
\pard\qc\f1\fs36 \b Hi\b0  \cf1 r\'e9d\u1078?\par {\*\generator x;}{\i two}\par}";
        let rich = read(rtf).unwrap();
        assert_eq!(rich.text(), "Hi rédж\ntwo");
        assert_eq!(rich.align, TextAlign::Center);
        assert!(rich.runs[0].style.bold);
        assert_eq!(rich.runs[0].style.font_family.as_deref(), Some("Georgia"));
        assert_eq!(rich.runs[0].style.font_size, Some(24.0));
        assert_eq!(rich.runs[2].style.color, Some(Color::rgb(255, 0, 0)));
        assert!(rich.runs.last().unwrap().style.italic);
        assert_eq!(read(b"plain"), None);
    }
}
