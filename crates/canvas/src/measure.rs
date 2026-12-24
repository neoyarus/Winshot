//! Ruler calibration: turning canvas lengths into real-world ones.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeasureUnit {
    #[serde(rename = "mm")]
    Millimeters,
    #[serde(rename = "cm")]
    Centimeters,
    #[serde(rename = "m")]
    Meters,
    #[serde(rename = "in")]
    Inches,
    #[serde(rename = "ft")]
    Feet,
}

impl MeasureUnit {
    pub const ALL: [MeasureUnit; 5] = [
        MeasureUnit::Millimeters,
        MeasureUnit::Centimeters,
        MeasureUnit::Meters,
        MeasureUnit::Inches,
        MeasureUnit::Feet,
    ];

    pub fn symbol(self) -> &'static str {
        ["mm", "cm", "m", "in", "ft"][self as usize]
    }
    pub fn title(self) -> &'static str {
        ["Millimeters (mm)", "Centimeters (cm)", "Meters (m)", "Inches (in)", "Feet (ft)"][self as usize]
    }
    pub fn millimeters(self) -> f64 {
        [1.0, 10.0, 1000.0, 25.4, 304.8][self as usize]
    }
    fn is_imperial(self) -> bool {
        matches!(self, MeasureUnit::Inches | MeasureUnit::Feet)
    }
}

/// `points_per_unit` canvas units are one `unit` long.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasureCalibration {
    pub points_per_unit: f64,
    pub unit: MeasureUnit,
}

impl MeasureCalibration {
    pub fn from_reference(points: f64, length: (f64, MeasureUnit)) -> Option<Self> {
        if !points.is_finite() || points < 1.0 || !length.0.is_finite() || length.0 <= 0.0 {
            return None;
        }
        Some(MeasureCalibration { points_per_unit: points / length.0, unit: length.1 }).filter(|c| c.is_valid())
    }
    pub fn is_valid(self) -> bool {
        (1e-6..=1e9).contains(&self.points_per_unit)
    }
    pub fn length(self, points: f64) -> f64 {
        points / self.points_per_unit
    }
    pub fn converted(self, unit: MeasureUnit) -> Self {
        MeasureCalibration {
            points_per_unit: self.points_per_unit * unit.millimeters() / self.unit.millimeters(),
            unit,
        }
    }
    pub fn format(self, points: f64) -> String {
        format_length(self.length(points), self.unit)
    }
}

pub fn format_length(value: f64, unit: MeasureUnit) -> String {
    if !value.is_finite() {
        return "–".into();
    }
    let v = value.abs();
    if !unit.is_imperial() {
        let digits = if v >= 100.0 {
            0
        } else if v >= 10.0 {
            1
        } else {
            2
        };
        return format!("{v:.digits$} {}", unit.symbol());
    }
    let scaled = (v * if unit == MeasureUnit::Feet { 192.0 } else { 16.0 }).round();
    if scaled >= i64::MAX as f64 {
        return format!("{v:.0} {}", unit.symbol());
    }
    let sixteenths = scaled as i64;
    if unit == MeasureUnit::Inches || sixteenths < 192 {
        return inches(sixteenths);
    }
    let (feet, rest) = (sixteenths / 192, sixteenths % 192);
    if rest == 0 { format!("{feet} ft") } else { format!("{feet} ft {}", inches(rest)) }
}

fn inches(sixteenths: i64) -> String {
    let (whole, mut numerator, mut denominator) = (sixteenths / 16, sixteenths % 16, 16);
    if numerator == 0 {
        return format!("{whole} in");
    }
    while numerator % 2 == 0 {
        numerator /= 2;
        denominator /= 2;
    }
    if whole == 0 { format!("{numerator}/{denominator} in") } else { format!("{whole} {numerator}/{denominator} in") }
}

const UNIT_WORDS: [(MeasureUnit, &str); 5] = [
    (MeasureUnit::Millimeters, "millimeters millimetres millimeter millimetre mm"),
    (MeasureUnit::Centimeters, "centimeters centimetres centimeter centimetre cm"),
    (MeasureUnit::Meters, "meters metres meter metre m"),
    (MeasureUnit::Inches, "inches inch in \" ″ ”"),
    (MeasureUnit::Feet, "feet foot ft ' ′ ’"),
];

/// Reads lengths such as `90 mm`, `3 1/2 in`, `5' 3½"` or `1,5 m`.
pub fn parse_length(text: &str, default_unit: MeasureUnit) -> Option<(f64, MeasureUnit)> {
    let mut parts: Vec<(f64, Option<MeasureUnit>)> = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let number;
        (number, rest) = read_number(rest)?;
        rest = rest.trim_start();
        let mut unit = None;
        'units: for (candidate, words) in UNIT_WORDS {
            for word in words.split(' ') {
                let Some(head) = rest.get(..word.len()) else { continue };
                let tail = &rest[word.len()..];
                if head.eq_ignore_ascii_case(word) && !tail.starts_with(char::is_alphabetic) {
                    (unit, rest) = (Some(candidate), tail);
                    break 'units;
                }
            }
        }
        parts.push((number, unit));
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '.' || c == ',');
    }

    let (first, first_unit) = *parts.first()?;
    let output = first_unit.unwrap_or(default_unit);
    let mut total = first;
    let mut previous = output;
    if parts.len() > 1 && first_unit.is_none() {
        return None;
    }
    for (i, (value, unit)) in parts.iter().enumerate().skip(1) {
        let unit = unit.or((i == parts.len() - 1 && previous == MeasureUnit::Feet).then_some(MeasureUnit::Inches))?;
        if unit.millimeters() >= previous.millimeters() {
            return None;
        }
        total += value * unit.millimeters() / output.millimeters();
        previous = unit;
    }
    (total.is_finite() && total > 0.0).then_some((total, output))
}

fn fraction(c: char) -> Option<f64> {
    Some(match c {
        '½' => 0.5,
        '¼' => 0.25,
        '¾' => 0.75,
        '⅛' => 0.125,
        '⅜' => 0.375,
        '⅝' => 0.625,
        '⅞' => 0.875,
        '⅓' => 1.0 / 3.0,
        '⅔' => 2.0 / 3.0,
        '⅕' => 0.2,
        '⅖' => 0.4,
        '⅗' => 0.6,
        '⅘' => 0.8,
        '⅙' => 1.0 / 6.0,
        '⅚' => 5.0 / 6.0,
        '⅒' => 0.1,
        _ => return None,
    })
}

fn slash(text: &str) -> Option<&str> {
    text.strip_prefix(['/', '⁄'])
}

fn read_number(text: &str) -> Option<(f64, &str)> {
    if let Some((c, f)) = text.chars().next().and_then(|c| Some((c, fraction(c)?))) {
        return Some((f, &text[c.len_utf8()..]));
    }
    let (value, rest) = read_digits(text, true)?;
    if let Some(after) = slash(rest) {
        let (denominator, rest) = read_digits(after, false)?;
        return (value.fract() == 0.0 && denominator > 0.0).then(|| (value / denominator, rest));
    }
    let tail = rest.trim_start_matches([' ', '-']);
    if let Some((c, f)) = tail.chars().next().and_then(|c| Some((c, fraction(c)?))) {
        return Some((value + f, &tail[c.len_utf8()..]));
    }
    if tail.len() < rest.len()
        && value.fract() == 0.0
        && let Some((numerator, after)) = read_digits(tail, false)
        && let Some(after) = slash(after)
    {
        let (denominator, rest) = read_digits(after, false)?;
        return (denominator > numerator).then(|| (value + numerator / denominator, rest));
    }
    Some((value, rest))
}

fn read_digits(text: &str, decimal: bool) -> Option<(f64, &str)> {
    let b = text.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut n = digits(0);
    if decimal && n < b.len() && matches!(b[n], b'.' | b',') && b.get(n + 1).is_some_and(u8::is_ascii_digit) {
        n += 1;
        n += digits(n);
    }
    if n == 0 || n > if decimal { 15 } else { 9 } {
        return None;
    }
    Some((text[..n].replace(',', ".").parse().ok()?, &text[n..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use MeasureUnit::*;

    #[test]
    fn lengths_are_read_as_people_write_them() {
        for (text, value, unit) in [
            ("90 mm", 90.0, Millimeters),
            ("3 1/2 in", 3.5, Inches),
            ("3½\"", 3.5, Inches),
            ("5' 3 1/2", 5.0 + 3.5 / 12.0, Feet),
            ("1,5 m", 1.5, Meters),
            ("2 metres 5 cm", 2.05, Meters),
            ("7", 7.0, Centimeters),
            ("¾", 0.75, Centimeters),
        ] {
            let (v, u) = parse_length(text, Centimeters).unwrap_or_else(|| panic!("{text}"));
            assert!((v - value).abs() < 1e-9 && u == unit, "{text} → {v} {u:?}");
        }
        for text in ["", "mm", "0 mm", "5 cm 2 m", "3 4 mm", "1/0 in", "5 furlongs", "-3 mm"] {
            assert_eq!(parse_length(text, Centimeters), None, "{text}");
        }
    }

    #[test]
    fn lengths_are_shown_in_their_units_habits() {
        assert_eq!(format_length(7.299, Centimeters), "7.30 cm");
        assert_eq!(format_length(123.4, Millimeters), "123 mm");
        assert_eq!(format_length(3.5, Inches), "3 1/2 in");
        assert_eq!(format_length(5.25, Feet), "5 ft 3 in");
        let c = MeasureCalibration::from_reference(254.0, (1.0, Inches)).unwrap();
        assert_eq!(c.converted(Millimeters).format(254.0), "25.4 mm");
        assert_eq!(MeasureCalibration::from_reference(0.5, (1.0, Inches)), None);
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(json, r#"{"pointsPerUnit":254.0,"unit":"in"}"#);
    }
}
