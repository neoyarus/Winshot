use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A straight-alpha sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

fn byte(v: f64) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

impl Color {
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const RED: Color = Color::rgb(0xFF, 0x45, 0x3A);
    pub const ORANGE: Color = Color::rgb(0xFF, 0x9F, 0x0A);
    pub const YELLOW: Color = Color::rgb(0xFF, 0xD6, 0x0A);
    pub const GREEN: Color = Color::rgb(0x30, 0xD1, 0x58);
    pub const BLUE: Color = Color::rgb(0x0A, 0x84, 0xFF);
    pub const PURPLE: Color = Color::rgb(0xBF, 0x5A, 0xF2);
    pub const PINK: Color = Color::rgb(0xFF, 0x37, 0x5F);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }
    pub fn from_components(r: f64, g: f64, b: f64, a: f64) -> Color {
        Color { r: byte(r), g: byte(g), b: byte(b), a: byte(a) }
    }
    pub fn components(self) -> [f64; 4] {
        [self.r, self.g, self.b, self.a].map(|v| v as f64 / 255.0)
    }
    pub fn alpha(self) -> f64 {
        self.a as f64 / 255.0
    }
    pub fn with_alpha(self, alpha: f64) -> Color {
        Color { a: byte(alpha), ..self }
    }
    pub fn from_hsv(h: f64, s: f64, v: f64) -> Color {
        let (h, s, v) = (h.rem_euclid(1.0) * 6.0, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let f = h - h.floor();
        let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
        let (r, g, b) = match h as u32 % 6 {
            0 => (v, t, p),
            1 => (q, v, p),
            2 => (p, v, t),
            3 => (p, q, v),
            4 => (t, p, v),
            _ => (v, p, q),
        };
        Color::from_components(r, g, b, 1.0)
    }
    /// Hue, saturation and value, each 0…1.
    pub fn hsv(self) -> [f64; 3] {
        let [r, g, b, _] = self.components();
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d <= 1e-9 {
            0.0
        } else if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        [h / 6.0, if max <= 0.0 { 0.0 } else { d / max }, max]
    }
    pub fn luma(self) -> f64 {
        let [r, g, b, _] = self.components();
        0.299 * r + 0.587 * g + 0.114 * b
    }
    /// Black or white, whichever reads better on this color.
    pub fn contrast(self, cutoff: f64) -> Color {
        if self.luma() > cutoff { Color::BLACK } else { Color::WHITE }
    }
    /// `#RRGGBB`
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
    /// `#AARRGGBB`
    pub fn hex_argb(self) -> String {
        format!("#{:02X}{:02X}{:02X}{:02X}", self.a, self.r, self.g, self.b)
    }
    /// Reads `RGB`, `RRGGBB` or `AARRGGBB`, with or without a leading `#`.
    pub fn parse_hex(text: &str) -> Option<Color> {
        let h = text.trim().trim_start_matches('#');
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        match h.len() {
            3 => Some(Color::rgb((v >> 8 & 15) as u8 * 17, (v >> 4 & 15) as u8 * 17, (v & 15) as u8 * 17)),
            6 => Some(Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)),
            8 => Some(Color { a: (v >> 24) as u8, ..Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }),
            _ => None,
        }
    }
    pub(crate) fn close_to(self, o: Color, tolerance: u8) -> bool {
        self.r.abs_diff(o.r) <= tolerance && self.g.abs_diff(o.g) <= tolerance && self.b.abs_diff(o.b) <= tolerance
    }
}

impl From<Color> for egui::Color32 {
    fn from(c: Color) -> Self {
        egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex_argb())
    }
}
impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        let text = String::deserialize(d)?;
        Color::parse_hex(&text).ok_or_else(|| serde::de::Error::custom("invalid color"))
    }
}
