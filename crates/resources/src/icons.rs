//! Icon rasterizing and the flat icon button.
//!
//! SF Symbols may not be used outside Apple platforms, so macshot's symbol names map to Phosphor
//! glyphs. All glyphs live in a 0..256 box.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use egui::mutex::Mutex;
use egui::{
    Color32, ColorImage, CornerRadius, Rect, Response, Sense, TextureHandle, TextureOptions,
    WidgetInfo, WidgetType, pos2, vec2,
};
use image::RgbaImage;
use kurbo::{BezPath, PathEl};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use crate::symbols::{ALIASES, CUSTOM_PATHS, TRAY_STROKES, TRAY_VIEW_BOX};

/// Side of an [`icon_button`] in points.
pub const ICON_BUTTON_SIZE: f32 = 30.0;
/// Side of the glyph inside an [`icon_button`] in points.
pub const ICON_BUTTON_ICON_SIZE: f32 = 17.0;
/// Largest side [`icon`] rasterizes, in pixels.
pub const MAX_ICON_SIZE: u32 = 4096;

const VIEW_BOX: f32 = 256.0;
const STATUS_BAR: &str = "_app.statusbar";
const FALLBACK: &str = "ph:question";
const CORNER_RADIUS: CornerRadius = CornerRadius::same(6);

#[derive(serde::Deserialize)]
struct Glyphs {
    regular: HashMap<String, String>,
    fill: HashMap<String, String>,
}

static GLYPHS: LazyLock<Glyphs> = LazyLock::new(|| {
    let data = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src/Winshot/Resources/Icons/phosphor.json.gz"
    ));
    serde_json::from_reader(std::io::BufReader::new(flate2::read::GzDecoder::new(
        &data[..],
    )))
    .expect("the embedded icon data is valid")
});

static ALIAS_MAP: LazyLock<HashMap<&str, &str>> =
    LazyLock::new(|| ALIASES.iter().copied().collect());

/// Path data for a symbol name, `ph:` name or custom path. `None` if the name is unknown.
fn path_data(name: &str) -> Option<&'static str> {
    let custom = |name: &str| {
        CUSTOM_PATHS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, data)| *data)
    };
    let glyph = match name.strip_prefix("ph:") {
        Some(glyph) => glyph,
        None => match custom(name) {
            Some(data) => return Some(data),
            None => ALIAS_MAP.get(name)?,
        },
    };
    custom(glyph)
        .or_else(|| {
            GLYPHS
                .fill
                .get(glyph.strip_suffix("-fill")?)
                .map(String::as_str)
        })
        .or_else(|| GLYPHS.regular.get(glyph).map(String::as_str))
}

fn parse_path(data: &str) -> Option<Path> {
    let mut builder = PathBuilder::new();
    let xy = |p: kurbo::Point| (p.x as f32, p.y as f32);
    for element in BezPath::from_svg(data).ok()? {
        match element {
            PathEl::MoveTo(p) => builder.move_to(xy(p).0, xy(p).1),
            PathEl::LineTo(p) => builder.line_to(xy(p).0, xy(p).1),
            PathEl::QuadTo(a, p) => builder.quad_to(xy(a).0, xy(a).1, xy(p).0, xy(p).1),
            PathEl::CurveTo(a, b, p) => {
                builder.cubic_to(xy(a).0, xy(a).1, xy(b).0, xy(b).1, xy(p).0, xy(p).1);
            }
            PathEl::ClosePath => builder.close(),
        }
    }
    builder.finish()
}

/// Whether `name` is a known symbol, `ph:` glyph or `_app.statusbar`.
pub fn has_icon(name: &str) -> bool {
    name == STATUS_BAR || path_data(name).is_some()
}

/// Rasterizes a symbol into a `size` x `size` image with straight (not premultiplied) alpha.
///
/// `color` is RGBA. Every pixel has its red, green and blue, and its alpha is scaled by the
/// glyph's coverage, so scaling the image leaves no dark edges.
///
/// Returns `None` if the name is unknown, or `size` is zero or over [`MAX_ICON_SIZE`].
pub fn icon(name: &str, size: u32, color: [u8; 4]) -> Option<RgbaImage> {
    if size == 0 || size > MAX_ICON_SIZE {
        return None;
    }
    let mut mask = Pixmap::new(size, size)?;
    let paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    if name == STATUS_BAR {
        let transform =
            Transform::from_scale(size as f32 / TRAY_VIEW_BOX, size as f32 / TRAY_VIEW_BOX);
        for (data, width) in TRAY_STROKES {
            let stroke = Stroke {
                width: *width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            mask.stroke_path(&parse_path(data)?, &paint, &stroke, transform, None);
        }
    } else {
        // XAML path data starts with its fill rule: F0 is even-odd, F1 is nonzero.
        let data = path_data(name)?;
        let (rule, data) = match data.strip_prefix("F1") {
            Some(data) => (FillRule::Winding, data),
            None => (FillRule::EvenOdd, data.strip_prefix("F0").unwrap_or(data)),
        };
        let transform = Transform::from_scale(size as f32 / VIEW_BOX, size as f32 / VIEW_BOX);
        mask.fill_path(&parse_path(data)?, &paint, rule, transform, None);
    }

    let [r, g, b, alpha] = color;
    let pixels = mask
        .pixels()
        .iter()
        .flat_map(|pixel| {
            [
                r,
                g,
                b,
                ((u32::from(pixel.alpha()) * u32::from(alpha) + 127) / 255) as u8,
            ]
        })
        .collect();
    RgbaImage::from_raw(size, size, pixels)
}

/// White glyph textures by name and pixel size, kept in the egui context and tinted when drawn.
type TextureCache = Arc<Mutex<HashMap<(String, u32), TextureHandle>>>;

fn icon_texture(ctx: &egui::Context, name: &str, size: u32) -> TextureHandle {
    let name = if has_icon(name) { name } else { FALLBACK };
    let cache = ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<TextureCache>(egui::Id::new("winshot_resources::icons"))
            .clone()
    });
    let mut cache = cache.lock();
    cache
        .entry((name.to_owned(), size))
        .or_insert_with(|| {
            let pixels = icon(name, size, [255; 4]).unwrap_or_else(|| RgbaImage::new(size, size));
            let image = ColorImage::from_rgba_unmultiplied([size as usize; 2], pixels.as_raw());
            ctx.load_texture(format!("icon:{name}@{size}"), image, TextureOptions::LINEAR)
        })
        .clone()
}

/// A flat 30x30 point button with a centered 17 point icon.
///
/// `name` is a symbol name as for [`icon`]; an unknown one shows a question mark. `tooltip` is a
/// key that is passed through [`tr`](crate::tr), and also names the button for screen readers. An
/// empty tooltip shows none. A selected button is filled with `ui.visuals().selection.bg_fill`.
/// The background is otherwise only visible while the button is hovered or pressed.
pub fn icon_button(ui: &mut egui::Ui, name: &str, tooltip: &str, selected: bool) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ICON_BUTTON_SIZE, ICON_BUTTON_SIZE), Sense::click());
    let label = if tooltip.is_empty() {
        String::new()
    } else {
        crate::tr(tooltip)
    };
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, selected, &label));

    if ui.is_rect_visible(rect) {
        let selection = ui.visuals().selection;
        let pressed = response.is_pointer_button_down_on();
        let tint = if selected || pressed {
            selection.stroke.color
        } else {
            ui.visuals().text_color()
        };
        let background = if pressed {
            selection.bg_fill.gamma_multiply(0.6)
        } else if selected {
            selection.bg_fill
        } else if response.hovered() {
            tint.gamma_multiply(0.12)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, CORNER_RADIUS, background);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                CORNER_RADIUS,
                selection.stroke,
                egui::StrokeKind::Inside,
            );
        }

        // One texel per physical pixel, starting on a pixel edge, keeps the glyph sharp.
        let scale = ui.ctx().pixels_per_point();
        let pixels = (ICON_BUTTON_ICON_SIZE * scale).round().max(1.0);
        let texture = icon_texture(ui.ctx(), name, pixels as u32);
        let side = pixels / scale;
        let snap = |v: f32| (v * scale).round() / scale;
        let min = pos2(
            snap(rect.center().x - side / 2.0),
            snap(rect.center().y - side / 2.0),
        );
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(
            texture.id(),
            Rect::from_min_size(min, vec2(side, side)),
            uv,
            tint,
        );
    }

    if label.is_empty() {
        response
    } else {
        response.on_hover_text(label)
    }
}

#[cfg(test)]
#[path = "icon_tests.rs"]
mod tests;
