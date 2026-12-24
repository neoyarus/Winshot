//! Phosphor icons (MIT, see src/Winshot/Resources/Icons/PHOSPHOR-LICENSE.txt), rasterized at their display size.

use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

use egui::{Color32, ColorImage, Painter, Pos2, TextureHandle, TextureOptions, Vec2};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Transform};

type Paths = HashMap<String, HashMap<String, String>>;

/// The path of an icon in a 256 unit box.
fn path_data(name: &str) -> Option<&'static str> {
    static PATHS: OnceLock<Paths> = OnceLock::new();
    // Closer to the shapes the tools draw than any Phosphor icon.
    match name {
        "_line" => {
            return Some("M50.34,194.34 L194.34,50.34 A8,8,0,0,1,205.66,61.66 L61.66,205.66 A8,8,0,0,1,50.34,194.34 Z");
        }
        "_rect" => {
            return Some(
                "F0 M40,64 H216 A16,16,0,0,1,232,80 V176 A16,16,0,0,1,216,192 H40 A16,16,0,0,1,24,176 V80 \
                 A16,16,0,0,1,40,64 Z M40,80 V176 H216 V80 Z",
            );
        }
        "_oval" => {
            return Some(
                "F0 M128,56 C189.86,56,240,88.24,240,128 C240,167.76,189.86,200,128,200 C66.14,200,16,167.76,16,128 \
                 C16,88.24,66.14,56,128,56 Z M128,72 C74.98,72,32,97.07,32,128 C32,158.93,74.98,184,128,184 \
                 C181.02,184,224,158.93,224,128 C224,97.07,181.02,72,128,72 Z",
            );
        }
        _ => {}
    }
    let paths = PATHS.get_or_init(|| {
        let mut json = String::new();
        let packed = include_bytes!("../../../src/Winshot/Resources/Icons/phosphor.json.gz");
        flate2::read::GzDecoder::new(&packed[..]).read_to_string(&mut json).expect("the icons are part of the crate");
        serde_json::from_str(&json).expect("the icons are part of the crate")
    });
    let (style, name) = name.strip_suffix("-fill").map_or(("regular", name), |n| ("fill", n));
    paths[style].get(name).map(String::as_str)
}

/// Draws an icon centered in `rect`, as large as fits.
///
/// `name` is a [Phosphor](https://phosphoricons.com) name, with `-fill` for the filled weight, or one of `_line`,
/// `_rect` and `_oval`. Unknown names draw a question mark.
pub fn paint_icon(painter: &Painter, name: &str, rect: egui::Rect, color: Color32) {
    let ppp = painter.ctx().pixels_per_point();
    let pixels = (rect.width().min(rect.height()) * ppp).round().max(1.0) as u32;
    let texture = cached_texture(painter.ctx(), name, pixels, || {
        let data = path_data(name).or_else(|| path_data("question")).unwrap_or_default();
        rasterize(data, pixels)
    });
    paint_centered(painter, &texture, rect, color);
}

/// Textures of icons and emoji, kept for as long as the window library's context lives.
pub(crate) fn cached_texture(
    ctx: &egui::Context,
    name: &str,
    pixels: u32,
    make: impl FnOnce() -> ColorImage,
) -> TextureHandle {
    let id = egui::Id::new(("winshot-canvas-image", name, pixels));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let texture = ctx.load_texture(name, make(), TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

/// Paints a texture at its own resolution, on whole pixels.
pub(crate) fn paint_centered(painter: &Painter, texture: &TextureHandle, rect: egui::Rect, tint: Color32) {
    let ppp = painter.ctx().pixels_per_point();
    let size = texture.size_vec2() / ppp;
    let min = rect.center() - size / 2.0;
    let min = Pos2::new((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
    let uv = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    painter.image(texture.id(), egui::Rect::from_min_size(min, Vec2::new(size.x, size.y)), uv, tint);
}

fn rasterize(data: &str, pixels: u32) -> ColorImage {
    let mut pixmap = Pixmap::new(pixels, pixels).expect("the size is not zero");
    let (rule, data) = match data.strip_prefix("F0") {
        Some(rest) => (FillRule::EvenOdd, rest),
        None => (FillRule::Winding, data.strip_prefix("F1").unwrap_or(data)),
    };
    if let Some(path) = parse_path(data) {
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color(tiny_skia::Color::WHITE);
        let scale = pixels as f32 / 256.0;
        pixmap.fill_path(&path, &paint, rule, Transform::from_scale(scale, scale), None);
    }
    ColorImage::from_rgba_premultiplied([pixels as usize; 2], pixmap.data())
}

/// Reads SVG path data.
fn parse_path(data: &str) -> Option<Path> {
    let mut tokens = Tokens { bytes: data.as_bytes(), at: 0 };
    let mut b = PathBuilder::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut start, mut control) = ((0.0, 0.0), None);
    let mut command = b'M';
    loop {
        match tokens.command() {
            Some(c) => command = c,
            None if tokens.finished() => break,
            None if matches!(command, b'z' | b'Z') => return None,
            None => {}
        }
        let (dx, dy) = if command.is_ascii_lowercase() { (x, y) } else { (0.0, 0.0) };
        let mut point = || Some((tokens.number()? + dx, tokens.number()? + dy));
        let mut next_control = None;
        match command.to_ascii_lowercase() {
            b'm' => {
                (x, y) = point()?;
                b.move_to(x, y);
                start = (x, y);
                // More pairs after a move are lines.
                command = if command == b'm' { b'l' } else { b'L' };
            }
            b'l' => {
                (x, y) = point()?;
                b.line_to(x, y);
            }
            b'h' => {
                x = tokens.number()? + dx;
                b.line_to(x, y);
            }
            b'v' => {
                y = tokens.number()? + dy;
                b.line_to(x, y);
            }
            b'c' | b's' => {
                let mirrored = control.map_or((x, y), |(cx, cy)| (2.0 * x - cx, 2.0 * y - cy));
                let c1 = if command.eq_ignore_ascii_case(&b'c') { point()? } else { mirrored };
                let c2 = point()?;
                (x, y) = point()?;
                b.cubic_to(c1.0, c1.1, c2.0, c2.1, x, y);
                next_control = Some(c2);
            }
            b'q' | b't' => {
                let mirrored = control.map_or((x, y), |(cx, cy)| (2.0 * x - cx, 2.0 * y - cy));
                let c = if command.eq_ignore_ascii_case(&b'q') { point()? } else { mirrored };
                (x, y) = point()?;
                b.quad_to(c.0, c.1, x, y);
                next_control = Some(c);
            }
            b'a' => {
                let (rx, ry, turn) = (tokens.number()?, tokens.number()?, tokens.number()?);
                let (large, sweep) = (tokens.flag()?, tokens.flag()?);
                let to = (tokens.number()? + dx, tokens.number()? + dy);
                arc(&mut b, (x, y), (rx, ry), turn, large, sweep, to);
                (x, y) = to;
            }
            b'z' => {
                b.close();
                (x, y) = start;
            }
            _ => return None,
        }
        control = next_control;
    }
    b.finish()
}

struct Tokens<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Tokens<'_> {
    fn skip(&mut self) {
        while self.bytes.get(self.at).is_some_and(|b| b.is_ascii_whitespace() || *b == b',') {
            self.at += 1;
        }
    }
    fn finished(&mut self) -> bool {
        self.skip();
        self.at == self.bytes.len()
    }
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.bytes.get(self.at).filter(|b| b.is_ascii_alphabetic())?;
        self.at += 1;
        Some(c)
    }
    /// Arc flags may be written without a space after them.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(c == b'1')
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.at;
        let mut dot = false;
        while let Some(b) = self.bytes.get(self.at) {
            match b {
                b'0'..=b'9' => {}
                b'-' | b'+' if self.at == start || matches!(self.bytes[self.at - 1], b'e' | b'E') => {}
                b'.' if !dot => dot = true,
                b'e' | b'E' => {}
                _ => break,
            }
            self.at += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.at]).ok()?.parse().ok()
    }
}

/// Adds an SVG arc as cubics, by the conversion in the SVG specification's appendix.
fn arc(b: &mut PathBuilder, from: (f32, f32), r: (f32, f32), turn: f32, large: bool, sweep: bool, to: (f32, f32)) {
    let (x0, y0, x1, y1) = (from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64);
    let (mut rx, mut ry) = (r.0.abs() as f64, r.1.abs() as f64);
    if rx == 0.0 || ry == 0.0 || from == to {
        b.line_to(to.0, to.1);
        return;
    }
    let (sin, cos) = (turn as f64).to_radians().sin_cos();
    let (dx, dy) = ((x0 - x1) / 2.0, (y0 - y1) / 2.0);
    let (px, py) = (cos * dx + sin * dy, cos * dy - sin * dx);
    let grow = ((px / rx).powi(2) + (py / ry).powi(2)).sqrt().max(1.0);
    (rx, ry) = (rx * grow, ry * grow);
    let under = (rx * ry).powi(2) - (rx * py).powi(2) - (ry * px).powi(2);
    let k = (under.max(0.0) / ((rx * py).powi(2) + (ry * px).powi(2))).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (k * rx * py / ry, -k * ry * px / rx);
    let center = (cos * cx - sin * cy + (x0 + x1) / 2.0, sin * cx + cos * cy + (y0 + y1) / 2.0);
    let start = ((py - cy) / ry).atan2((px - cx) / rx);
    let mut span = ((-py - cy) / ry).atan2((-px - cx) / rx) - start;
    let full = std::f64::consts::TAU;
    if sweep && span < 0.0 {
        span += full;
    } else if !sweep && span > 0.0 {
        span -= full;
    }
    let pieces = (span.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
    let step = span / pieces;
    let handle = 4.0 / 3.0 * (step / 4.0).tan();
    let place = |x: f64, y: f64| {
        let (x, y) = (x * rx, y * ry);
        ((center.0 + cos * x - sin * y) as f32, (center.1 + sin * x + cos * y) as f32)
    };
    for i in 0..pieces as usize {
        let (s0, c0) = (start + i as f64 * step).sin_cos();
        let (s1, c1) = (start + (i + 1) as f64 * step).sin_cos();
        let (a, c, e) =
            (place(c0 - handle * s0, s0 + handle * c0), place(c1 + handle * s1, s1 - handle * c1), place(c1, s1));
        b.cubic_to(a.0, a.1, c.0, c.1, e.0, e.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses() {
        for name in ["_line", "_rect", "_oval", "cursor", "number-circle-one-fill", "sun", "smiley"] {
            let data = path_data(name).unwrap_or_else(|| panic!("{name} is missing"));
            assert!(parse_path(data.trim_start_matches(['F', '0', '1'])).is_some(), "{name}");
        }
        let json = {
            let mut s = String::new();
            flate2::read::GzDecoder::new(&include_bytes!("../../../src/Winshot/Resources/Icons/phosphor.json.gz")[..])
                .read_to_string(&mut s)
                .unwrap();
            serde_json::from_str::<Paths>(&s).unwrap()
        };
        for (style, icons) in json {
            for (name, data) in icons {
                let path = parse_path(&data[2..]).unwrap_or_else(|| panic!("{style} {name}"));
                // The bounds include control points, which may lie a little outside.
                let r = path.bounds();
                assert!(
                    r.left() >= -12.0 && r.right() <= 268.0 && r.top() >= -12.0 && r.bottom() <= 268.0,
                    "{name} {r:?}"
                );
            }
        }
    }
}
