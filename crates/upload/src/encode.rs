use std::fmt::Write;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// Escapes everything outside RFC 3986's unreserved set, as SigV4 requires.
pub(crate) fn escape(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                result.push(byte as char)
            }
            _ => {
                let _ = write!(result, "%{byte:02X}");
            }
        }
    }
    result
}

/// Escapes each path segment and keeps the slashes.
pub(crate) fn escape_path(value: &str) -> String {
    value.split('/').map(escape).collect::<Vec<_>>().join("/")
}

pub(crate) fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let digits = bytes
            .get(index + 1..index + 3)
            .filter(|digits| bytes[index] == b'%' && digits.iter().all(u8::is_ascii_hexdigit))
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        result.push(digits.unwrap_or(bytes[index]));
        index += if digits.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&result).into_owned()
}

pub(crate) fn form(values: &[(&str, &str)]) -> String {
    let mut values = values.to_vec();
    values.sort_unstable();
    values
        .iter()
        .map(|(key, value)| format!("{}={}", escape(key), escape(value)))
        .collect::<Vec<_>>()
        .join("&")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

pub(crate) fn base64_url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("Windows always provides random bytes");
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_reserved_and_non_ascii_characters() {
        assert_eq!(escape("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(escape("a+b c/%é"), "a%2Bb%20c%2F%25%C3%A9");
        assert_eq!(escape_path("a b//./c?"), "a%20b//./c%3F");
    }

    #[test]
    fn unescapes_valid_sequences_and_keeps_the_rest() {
        assert_eq!(unescape("a%20b+c%C3%a9"), "a b+cé");
        assert_eq!(unescape("100%"), "100%");
        assert_eq!(unescape("%zz%4"), "%zz%4");
    }

    #[test]
    fn forms_are_sorted_and_escaped() {
        assert_eq!(form(&[("b", "x&y"), ("a", "1+2=3")]), "a=1%2B2%3D3&b=x%26y");
    }

    #[test]
    fn random_values_differ_and_encode_without_padding() {
        let (first, second) = (random::<32>(), random::<32>());
        assert_ne!(first, second);
        assert_eq!(base64_url(&first).len(), 43);
        assert_eq!(hex(&[0, 171, 255]), "00abff");
    }
}
