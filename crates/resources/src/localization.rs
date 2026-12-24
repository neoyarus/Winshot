//! Language selection and string lookup.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use crate::languages::{LANGUAGES, source};
use crate::platform_text::adapt;
use crate::printf::{FormatArg, format_printf};

/// One language's strings, with English filling the gaps, already adapted for Windows.
pub(crate) struct Catalog {
    pub(crate) language: &'static str,
    strings: HashMap<String, String>,
}

impl Catalog {
    pub(crate) fn load(language: &'static str) -> Self {
        let mut strings = parse_strings(source("en").unwrap_or_default());
        if language != "en" {
            strings.extend(parse_strings(source(language).unwrap_or_default()));
        }
        for (key, value) in &mut strings {
            *value = adapt(language, key, value);
        }
        Self { language, strings }
    }

    pub(crate) fn get(&self, key: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| adapt(self.language, key, key))
    }
}

static CATALOG: LazyLock<RwLock<Arc<Catalog>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Catalog::load(resolve("")))));

fn catalog() -> Arc<Catalog> {
    CATALOG
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Switches the UI language for the whole process.
///
/// `""` and `"system"` follow the Windows language list. A code is matched without regard to case,
/// and a regional code falls back to its language (`de-AT` to `de`). An unsupported code selects
/// English. The choice is not saved.
pub fn select_language(code: &str) {
    let language = resolve(code);
    if catalog().language == language {
        return;
    }
    let loaded = Arc::new(Catalog::load(language));
    *CATALOG.write().unwrap_or_else(PoisonError::into_inner) = loaded;
}

/// The locale in use, as listed in [`LANGUAGES`]. The system setting is resolved, so this is never
/// empty or `"system"`.
pub fn language() -> String {
    catalog().language.to_owned()
}

/// Whether the language in use is written right to left (Arabic, Hebrew, Persian).
pub fn is_right_to_left() -> bool {
    matches!(catalog().language, "ar" | "he" | "fa")
}

/// Looks up `key`, an English macshot string. A string missing from the current language is shown
/// in English, and an unknown key is returned as it is. All of them get the Windows wording.
pub fn tr(key: &str) -> String {
    catalog().get(key)
}

/// Looks up `key` and fills in its printf placeholders, as Swift's `String(format: L(key), ...)`.
pub fn tr_format(key: &str, args: &[FormatArg]) -> String {
    format_printf(&tr(key), args)
}

fn resolve(code: &str) -> &'static str {
    if code.is_empty() || code.eq_ignore_ascii_case("system") {
        first_supported(system_languages())
    } else {
        first_supported([code])
    }
}

pub(crate) fn first_supported<S: AsRef<str>>(
    preferred: impl IntoIterator<Item = S>,
) -> &'static str {
    preferred
        .into_iter()
        .find_map(|tag| match_locale(tag.as_ref()))
        .unwrap_or("en")
}

/// Finds the shipped locale for a BCP 47 tag such as `pt-BR`, `zh-Hant-TW` or `nn_NO`.
fn match_locale(tag: &str) -> Option<&'static str> {
    let find = |code: &str| {
        LANGUAGES
            .iter()
            .map(|(shipped, _)| *shipped)
            .find(|shipped| shipped.eq_ignore_ascii_case(code))
    };
    let tag = tag.replace('_', "-");
    if let Some(exact) = find(&tag) {
        return Some(exact);
    }
    let mut parts = tag.split('-');
    let base = parts.next()?.to_ascii_lowercase();
    let second = parts.next().unwrap_or_default();
    if let Some(with_script) = find(&format!("{base}-{second}")) {
        return Some(with_script);
    }
    match base.as_str() {
        "zh" if ["TW", "HK", "MO"]
            .iter()
            .any(|region| second.eq_ignore_ascii_case(region)) =>
        {
            Some("zh-Hant")
        }
        "zh" => Some("zh-Hans"),
        "no" | "nn" => Some("nb"),
        base => find(base),
    }
}

/// The user's languages, most preferred first: the list in Settings, then the display language.
#[cfg(windows)]
fn system_languages() -> Vec<String> {
    use windows::System::UserProfile::GlobalizationPreferences;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    use windows::core::PWSTR;

    let mut languages: Vec<String> = GlobalizationPreferences::Languages()
        .map(|list| {
            list.into_iter()
                .map(|language| language.to_string())
                .collect()
        })
        .unwrap_or_default();

    let (mut count, mut length) = (0, 0);
    // SAFETY: the first call only asks for the length, and the second gets a buffer of that length.
    let buffer = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut length)
            .and_then(|()| {
                let mut buffer = vec![0u16; length as usize];
                GetUserPreferredUILanguages(
                    MUI_LANGUAGE_NAME,
                    &mut count,
                    Some(PWSTR(buffer.as_mut_ptr())),
                    &mut length,
                )
                .map(|()| buffer)
            })
            .unwrap_or_default()
    };
    languages.extend(
        buffer
            .split(|unit| *unit == 0)
            .filter(|name| !name.is_empty())
            .map(String::from_utf16_lossy),
    );
    languages
}

#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    vec![locale.split('.').next().unwrap_or_default().to_owned()]
}

/// Parses an Apple `.strings` file: `"key" = "value";` entries with C comments. Malformed entries
/// are skipped, and the last of several equal keys wins.
pub fn parse_strings(text: &str) -> HashMap<String, String> {
    let mut parser = StringsParser { rest: text };
    let mut entries = HashMap::new();
    loop {
        parser.skip_blank();
        if parser.rest.is_empty() {
            return entries;
        }
        let Some(key) = parser.quoted() else {
            parser.advance();
            continue;
        };
        parser.skip_blank();
        if !parser.eat('=') {
            continue;
        }
        parser.skip_blank();
        let Some(value) = parser.quoted() else {
            continue;
        };
        parser.skip_blank();
        parser.eat(';');
        entries.insert(key, value);
    }
}

struct StringsParser<'a> {
    rest: &'a str,
}

impl StringsParser<'_> {
    fn advance(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let c = chars.next();
        self.rest = chars.as_str();
        c
    }

    fn eat(&mut self, expected: char) -> bool {
        let rest = self.rest.strip_prefix(expected);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn skip_blank(&mut self) {
        loop {
            self.rest = self.rest.trim_start();
            let end = if self.rest.starts_with("/*") {
                self.rest[2..].find("*/").map(|end| end + 4)
            } else if self.rest.starts_with("//") {
                self.rest.find('\n')
            } else {
                return;
            };
            self.rest = end.map_or("", |end| &self.rest[end..]);
        }
    }

    fn quoted(&mut self) -> Option<String> {
        if !self.eat('"') {
            return None;
        }
        // UTF-16, because \U escapes spell characters outside the BMP as surrogate pairs.
        let mut units: Vec<u16> = Vec::new();
        while let Some(c) = self.advance() {
            let c = match c {
                '"' => break,
                '\\' => match self.advance() {
                    Some('n') => '\n',
                    Some('t') => '\t',
                    Some('r') => '\r',
                    Some('u' | 'U') => {
                        let digits = self
                            .rest
                            .get(..4)
                            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
                        if let Some(unit) = digits.and_then(|d| u16::from_str_radix(d, 16).ok()) {
                            units.push(unit);
                            self.rest = &self.rest[4..];
                        }
                        continue;
                    }
                    Some(other) => other,
                    None => break,
                },
                c => c,
            };
            units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        }
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
#[path = "localization_tests.rs"]
mod tests;
