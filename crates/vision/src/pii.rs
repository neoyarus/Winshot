//! Map sensitive strings to whole-word redactions, including card fields
//! split into multiple OCR observations on the same row.
use crate::{Line, Rect};
use regex::Regex;
use std::{collections::HashSet, ops::Range, sync::LazyLock};

pub const PII_TYPES: &[(&str, &str)] = &[
    ("email", "Emails"),
    ("phone", "Phone Numbers"),
    ("ssn", "SSN"),
    ("credit_card", "Credit Cards"),
    ("cvv", "CVV Codes"),
    ("expiry", "Expiry Dates"),
    ("ipv4", "IP Addresses"),
    ("aws_key", "AWS Keys"),
    ("secret_assignment", "Secrets/Tokens"),
    ("hex_key", "Hex Keys"),
    ("bearer", "Bearer Tokens"),
];

static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        ("email", r"[a-z0-9._%+\-]+\s*@\s*[a-z0-9.\-]+\s*\.\s*[a-z]{2,}"),
        ("phone", r"(?:\+?1[-.\s]?)?(?:\(?\d{3}\)?[-.\s]?)\d{3}[-.\s]?\d{4}"),
        ("ssn", r"\b\d{3}[-\s]\d{2}[-\s]\d{4}\b"),
        ("credit_card", r"\d{4}[-\s]*\d{4}[-\s]*\d{4}[-\s]*\d{1,7}"),
        ("credit_card", r"\d{4}[-\s]*\d{6}[-\s]*\d{5}"),
        ("credit_card", r"\d{4,6}(?:\s+\d{4,6}){2,4}"),
        ("cvv", r"(?:CVV|CVC|CSC|CCV)\s*:?\s*\d{3,4}"),
        ("expiry", r"\b(?:\d{2}[/\-]\d{2,4}|\d{4}[/\-]\d{2})\b"),
        ("ipv4", r"\b(?:\d{1,3}\.){3}\d{1,3}\b"),
        ("aws_key", r"\b(?:AKIA|ABIA|ACCA|ASIA)[0-9A-Z]{16}\b"),
        ("secret_assignment", r"(?:password|passwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key)\s*[:=]\s*\S+"),
        ("hex_key", r"\b[0-9a-f]{32,}\b"),
        ("bearer", r"Bearer\s+[A-Za-z0-9\-._~+/]+=*"),
    ].into_iter().map(|(kind, pattern)| (kind, Regex::new(&format!("(?i){pattern}")).unwrap())).collect()
});

// Nd ranges comprise contiguous runs of one or more 0...9 alphabets. Derive
// a digit without normalizing the string, keeping the original byte offsets.
fn decimal(c: char) -> Option<u32> {
    if c.is_ascii() {
        return c.to_digit(10);
    }
    static DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d$").unwrap());
    let is_digit = |ch: char| DIGIT.is_match(ch.encode_utf8(&mut [0; 4]));
    if !is_digit(c) {
        return None;
    }
    let mut start = c as u32;
    while start > 0 && char::from_u32(start - 1).is_some_and(is_digit) {
        start -= 1;
    }
    Some((c as u32 - start) % 10)
}

fn card(text: &str) -> bool {
    let mut count = 0;
    let mut sum = 0;
    for mut digit in text.chars().rev().filter_map(decimal) {
        if count % 2 == 1 {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        count += 1;
        sum += digit;
    }
    ((13..=19).contains(&count) && sum % 10 == 0)
        // Windows OCR sometimes omits the very last digit of a grouped card.
        || (count == 15 && groups(text).as_deref() == Some(&[4, 4, 4, 3]))
}

fn groups(text: &str) -> Option<Vec<usize>> {
    let lengths: Option<Vec<_>> = text
        .trim()
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let n = part.chars().count();
            ((3..=6).contains(&n) && part.chars().all(|c| decimal(c).is_some())).then_some(n)
        })
        .collect();
    lengths.filter(|list| !list.is_empty())
}

fn matches<'a>(
    text: &'a str,
    enabled: impl Fn(&str) -> bool + 'a,
) -> impl Iterator<Item = (&'static str, Range<usize>)> + 'a {
    PATTERNS
        .iter()
        .filter(move |(kind, _)| enabled(kind))
        .flat_map(move |(kind, pattern)| {
            pattern.find_iter(text).filter_map(move |m| {
                if *kind == "credit_card" {
                    let adjacent_digit = text[..m.start()]
                        .chars()
                        .next_back()
                        .and_then(decimal)
                        .or_else(|| text[m.end()..].chars().next().and_then(decimal))
                        .is_some();
                    if adjacent_digit || !card(m.as_str()) {
                        return None;
                    }
                }
                Some((*kind, m.range()))
            })
        })
}

fn same_row(a: Rect, b: Rect) -> bool {
    let small = a.height.min(b.height) as u64;
    let large = a.height.max(b.height) as u64;
    small > 0 && a.intersect(b).height as u64 * 5 >= small * 3 && large <= small * 2
}

fn nearby(a: Rect, b: Rect) -> bool {
    let unit = a.height.max(b.height);
    let dx = a.x.max(b.x).saturating_sub(a.right().min(b.right()));
    let dy = a.y.max(b.y).saturating_sub(a.bottom().min(b.bottom()));
    (same_row(a, b) && dx <= unit.saturating_mul(3)) || (dx == 0 && dy <= unit.saturating_mul(2))
}

fn numeric_runs(lines: &[Line]) -> Vec<Vec<usize>> {
    let mut indices: Vec<_> = (0..lines.len())
        .filter(|&i| lines[i].bounds.valid() && groups(&lines[i].text).is_some())
        .collect();
    indices.sort_by_key(|&i| lines[i].bounds.mid_y());
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for index in indices {
        if let Some(row) = rows
            .iter_mut()
            .rev()
            .find(|row| same_row(lines[row[0]].bounds, lines[index].bounds))
        {
            row.push(index);
        } else {
            rows.push(vec![index]);
        }
    }
    let mut runs = Vec::new();
    for mut row in rows {
        row.sort_by_key(|&i| lines[i].bounds.x);
        for run in row.chunk_by(|&i, &j| {
            let (a, b) = (lines[i].bounds, lines[j].bounds);
            b.x.saturating_sub(a.right()) <= a.height.max(b.height).saturating_mul(2)
        }) {
            if run.len() > 1 {
                runs.push(run.to_vec());
            }
        }
    }
    runs
}

/// Unpadded boxes around sensitive words. Missing OCR geometry falls back
/// to the whole line, never to a partially covered secret.
pub fn pii_areas(lines: &[Line], enabled_types: Option<&[&str]>) -> Vec<Rect> {
    let enabled = |kind: &str| enabled_types.is_none_or(|list| list.contains(&kind));
    let mut output = Vec::new();
    let mut card_lines = HashSet::new();
    let mut anchors = Vec::new();
    let mut add = |index: usize, range: Range<usize>| {
        let line = &lines[index];
        let area = line.bounds_for(range).unwrap_or(line.bounds);
        if !output.contains(&area) {
            output.push(area);
        }
    };
    for (i, line) in lines.iter().enumerate().filter(|(_, l)| l.bounds.valid()) {
        for (kind, range) in matches(&line.text, |kind| {
            enabled(kind) || (kind == "credit_card" && enabled("cvv"))
        }) {
            if kind == "credit_card" {
                anchors.push(line.bounds);
                card_lines.insert(i);
            }
            if enabled(kind) {
                add(i, range);
            }
        }
        let label = line
            .text
            .trim()
            .trim_matches(':')
            .trim()
            .to_ascii_uppercase();
        if matches!(label.as_str(), "CVV" | "CVC" | "CSC" | "CCV") {
            anchors.push(line.bounds);
        }
    }
    if enabled("credit_card") || enabled("cvv") {
        for run in numeric_runs(lines) {
            let mut text = String::new();
            let mut spans = Vec::new();
            for i in run {
                if !text.is_empty() {
                    text.push(' ');
                }
                let start = text.len();
                text.push_str(&lines[i].text);
                spans.push((i, start..text.len()));
            }
            for (_, range) in matches(&text, |kind| kind == "credit_card") {
                if groups(&text[range.clone()]).is_none_or(|g| g.len() < 3) {
                    continue;
                }
                let covered: Vec<_> = spans
                    .iter()
                    .filter(|(_, span)| span.start < range.end && span.end > range.start)
                    .collect();
                if covered.len() < 2 {
                    continue;
                }
                let mut box_union = Rect::default();
                for (i, span) in covered {
                    card_lines.insert(*i);
                    box_union = box_union.union(lines[*i].bounds);
                    if enabled("credit_card") {
                        add(
                            *i,
                            range.start.saturating_sub(span.start)
                                ..range.end.min(span.end) - span.start,
                        );
                    }
                }
                anchors.push(box_union);
            }
        }
    }
    if enabled("cvv") {
        for (i, line) in lines.iter().enumerate() {
            let value = line.text.trim();
            if line.bounds.valid()
                && !card_lines.contains(&i)
                && (3..=4).contains(&value.chars().count())
                && value.chars().all(|c| decimal(c).is_some())
                && anchors.iter().any(|&a| nearby(a, line.bounds))
            {
                let start = line.text.len() - line.text.trim_start().len();
                add(i, start..start + value.len());
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_cover_each_supported_category() {
        for (kind, sample) in [
            ("email", "jane@example.com"),
            ("phone", "(555) 123-4567"),
            ("ssn", "123-45-6789"),
            ("credit_card", "4111-1111-1111-1111"),
            ("credit_card", "4111111111111111"),
            ("credit_card", "3782 822463 10005"),
            ("credit_card", "5500 0000 0000 0004"),
            ("credit_card", "4111 1111 1111 111"),
            ("cvv", "CVV: 123"),
            ("expiry", "2026-12"),
            ("ipv4", "203.0.113.42"),
            ("aws_key", "AKIAIOSFODNN7EXAMPLE"),
            ("secret_assignment", "token=fixture123"),
            ("hex_key", "d41d8cd98f00b204e9800998ecf8427e"),
            ("bearer", "Bearer fixture-ABC="),
        ] {
            let sentence = format!("📨 {sample} today");
            assert!(PII_TYPES.iter().any(|(id, _)| *id == kind));
            assert!(
                matches(&sentence, |id| id == kind).any(|(_, r)| sentence[r] == *sample),
                "{kind}: {sample}"
            );
        }
    }

    #[test]
    fn invalid_cards_and_ordinary_text_do_not_match() {
        for text in [
            "Total 1234 5678",
            "1024 768",
            "4111 1111 1111 1112",
            "4111111111111112",
            "deadbeef",
            "foo@localhost",
            "1920 1080 60",
            "4111111111111111111111",
        ] {
            assert!(
                matches(text, |id| matches!(id, "credit_card" | "hex_key" | "email"))
                    .next()
                    .is_none()
            );
        }
        let long = format!("{} user@example.com", "x".repeat(50_000));
        let ranges: Vec<_> = matches(&long, |_| true).collect();
        assert_eq!(ranges.len(), 1);
        assert_eq!(&long[ranges[0].1.clone()], "user@example.com");
    }

    fn row(text: &str, gap: u32) -> Vec<Line> {
        let mut x = 0;
        text.split('|')
            .map(|s| {
                let bounds = Rect::new(x, 100, s.chars().count() as u32 * 10, 20);
                x = bounds.right() + gap;
                Line {
                    text: s.into(),
                    bounds,
                    words: vec![],
                }
            })
            .collect()
    }

    #[test]
    fn split_card_numbers_use_physical_proximity_and_unicode_digits() {
        for groups in [
            "4111|1111|1111|1111",
            "3782|822463|10005",
            "4111 1111|1111 1111",
            "٤١١١|١١١١|١١١١|١١١١",
            "4111|1111|1111|111",
        ] {
            let lines = row(groups, 10);
            assert_eq!(
                pii_areas(&lines, Some(&["credit_card"])),
                lines.iter().map(|l| l.bounds).collect::<Vec<_>>()
            );
            assert!(pii_areas(&row(groups, 200), Some(&["credit_card"])).is_empty());
        }
        let mut lines = row("4111|1111|1111|1111", 10);
        lines[1].bounds.y += 50;
        assert!(pii_areas(&lines, None).is_empty());
    }

    #[test]
    fn security_codes_require_a_nearby_anchor_and_respect_filters() {
        for label in ["CVV", " cvc: ", "CSC", "CCV"] {
            let mut lines = row(&format!("{label}|123|456"), 10);
            lines[2].bounds.x = 800;
            assert_eq!(pii_areas(&lines, None), vec![lines[1].bounds]);
            assert!(pii_areas(&lines, Some(&[])).is_empty());
        }
        let lines = row("4111|1111|1111|1111|123", 10);
        assert_eq!(pii_areas(&lines, Some(&["cvv"])), vec![lines[4].bounds]);
        assert_eq!(pii_areas(&lines, Some(&["credit_card"])).len(), 4);
    }
}
