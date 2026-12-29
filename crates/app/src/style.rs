//! Shared measurements and colors for the frozen-screen controls, editor and
//! inspectors. Let the image own the contrast. Violet marks the active tool,
//! resize handles and primary action, and red is reserved for recording.
use crate::{
    host::device::{Picture, Shared},
    platform::desktop::{Region, Sent},
};
use egui::{self, *};
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::Arc;
use winshot_resources::tr;

pub const ACCENT: Color32 = Color32::from_rgb(141, 74, 216);
pub const PANEL: Color32 = Color32::from_rgb(29, 29, 32);
pub const BAR: Color32 = Color32::from_rgb(32, 32, 34);
pub const STAGE: Color32 = Color32::from_rgb(15, 15, 17);
pub const CANVAS: Color32 = Color32::from_gray(38);
pub const CONTROL: Color32 = Color32::from_rgb(47, 47, 51);
pub const DIVIDER: Color32 = Color32::from_rgb(55, 55, 59);
pub const TEXT: Color32 = Color32::from_rgb(239, 239, 242);
pub const RECORD: Color32 = Color32::from_rgb(235, 73, 81);

pub fn app_icon() -> Arc<IconData> {
    static ICON: std::sync::OnceLock<Arc<IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!(
            "../../../src/Winshot/Resources/Images/AppIcon256.png"
        ))
        .expect("bundled Winshot icon")
        .into_rgba8();
        Arc::new(IconData {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        })
    })
    .clone()
}

mod fonts;
pub use fonts::ensure_script_fonts;

pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let lang = winshot_resources::language();
    let regional = match lang.as_str() {
        "ja" => "YuGothM.ttc",
        "zh-Hans" => "msyh.ttc",
        "zh-Hant" => "msjh.ttc",
        "ko" => "malgun.ttf",
        "hi" | "bn" | "ta" if fonts::directory().join("Nirmala.ttc").is_file() => "Nirmala.ttc",
        "hi" | "bn" | "ta" => "Nirmala.ttf",
        "th" => "LeelawUI.ttf",
        _ => "",
    };
    for (name, family, priority) in [
        ("segoeui.ttf", FontFamily::Proportional, true),
        ("consola.ttf", FontFamily::Monospace, true),
        ("seguisym.ttf", FontFamily::Proportional, false),
        ("seguiemj.ttf", FontFamily::Proportional, false),
        (regional, FontFamily::Proportional, false),
    ] {
        if name.is_empty() {
            continue;
        }
        if let Some(data) = fonts::system_font(name) {
            fonts.font_data.insert(name.into(), Arc::new(data));
            let entries = fonts.families.entry(family).or_default();
            if priority {
                entries.insert(0, name.to_owned());
            } else {
                entries.push(name.into());
            }
        }
    }
    // OCR, calibration and filenames can mix scripts even in a fixed-width
    // field. Keep Consolas first and share the loaded fallback fonts.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    for name in fallback {
        if !mono.contains(&name) {
            mono.push(name);
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(Theme::Dark);
    ctx.options_mut(|opt| opt.zoom_with_keyboard = false);
    ctx.style_mut(|s| {
        s.text_styles
            .insert(TextStyle::Heading, FontId::proportional(19.));
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        s.text_styles
            .insert(TextStyle::Small, FontId::proportional(12.));
        s.text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.));
        s.spacing.item_spacing = vec2(8., 6.);
        s.spacing.interact_size = vec2(28., 26.);
        s.spacing.button_padding = vec2(9., 4.);
        s.spacing.combo_width = 146.;
        s.spacing.slider_width = 145.;
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.window_margin = Margin::same(14);
        s.interaction.selectable_labels = false;
        s.animation_time = 0.10;
        let v = &mut s.visuals;
        v.window_fill = BAR;
        v.panel_fill = PANEL;
        v.extreme_bg_color = Color32::from_rgb(21, 21, 24);
        v.faint_bg_color = Color32::from_white_alpha(7);
        v.window_corner_radius = CornerRadius::same(10);
        v.window_stroke = Stroke::new(1_f32, DIVIDER);
        v.window_shadow = epaint::Shadow::NONE;
        v.popup_shadow = epaint::Shadow::NONE;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1_f32, Color32::WHITE);
        v.hyperlink_color = Color32::from_rgb(195, 160, 247);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1_f32, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, DIVIDER);
        v.widgets.noninteractive.weak_bg_fill = PANEL;
        for (w, fill) in [
            (&mut v.widgets.inactive, CONTROL),
            (&mut v.widgets.hovered, Color32::from_rgb(62, 62, 67)),
            (&mut v.widgets.active, ACCENT),
            (&mut v.widgets.open, Color32::from_rgb(71, 51, 92)),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.4_f32, TEXT);
            w.corner_radius = CornerRadius::same(5);
            w.expansion = 0.;
        }
        v.widgets.inactive.bg_stroke = Stroke::new(1_f32, Color32::from_white_alpha(14));
    });
}

pub fn primary(ui: &mut Ui, key: &str) -> Response {
    ui.add(
        Button::new(RichText::new(tr(key)).strong().color(Color32::WHITE))
            .fill(ACCENT)
            .min_size(vec2(60., 28.)),
    )
}
pub fn surface() -> Frame {
    Frame::new()
        .fill(BAR)
        .corner_radius(7)
        .stroke(Stroke::new(1_f32, Color32::from_white_alpha(18)))
        .inner_margin(5)
}
pub fn texture(ctx: &Context, name: &str, img: &RgbaImage) -> TextureHandle {
    let size = [img.width() as usize, img.height() as usize];
    ctx.load_texture(
        name,
        ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
        TextureOptions::LINEAR,
    )
}
pub fn fit(bounds: Rect, (w, h): (u32, u32)) -> Rect {
    let scale = (bounds.width() / w.max(1) as f32).min(bounds.height() / h.max(1) as f32);
    Rect::from_center_size(bounds.center(), vec2(w as f32, h as f32) * scale)
}

pub const UV: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.));

/// Upload large desktops as independent blocks without resampling pixels.
/// A span across multiple 4K monitors often exceeds the GPU texture limit.
/// The original's slider, as wide as `slider_width`. Changes in steps of `step`, or freely for 0.
pub fn slider(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
) -> egui::Response {
    let (min, max) = range.into_inner();
    let size = vec2(ui.spacing().slider_width, 20.);
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let track = rect.shrink2(vec2(6., 8.));
    let mut next = *value;
    if let Some(p) = response.interact_pointer_pos()
        && response.is_pointer_button_down_on()
    {
        let along = ((p.x - track.left()) / track.width()).clamp(0., 1.);
        next = min + f64::from(along) * (max - min);
    }
    if response.clicked() {
        response.request_focus();
    }
    if response.has_focus() {
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        let presses = |key| ui.input(|i| i.num_presses(key) as f64);
        let keys = presses(egui::Key::ArrowRight) - presses(egui::Key::ArrowLeft);
        next += keys * step.max((max - min) / 50.);
    }
    if step > 0. {
        next = (next / step).round() * step;
    }
    let next = next.clamp(min, max);
    if (next - *value).abs() > 1e-9
        && (response.is_pointer_button_down_on() || response.has_focus())
    {
        *value = next;
        response.mark_changed();
    }
    let along = ((*value - min) / (max - min)).clamp(0., 1.) as f32;
    let knob = pos2(track.left() + track.width() * along, track.center().y);
    let visuals = ui.visuals();
    let (ink, accent) = (visuals.text_color(), visuals.selection.bg_fill);
    let painter = ui.painter();
    painter.rect_filled(track, 2, ink.gamma_multiply(0.23));
    let filled = Rect::from_min_max(track.min, pos2(knob.x, track.bottom()));
    painter.rect_filled(filled, 2, accent);
    let edge = Stroke::new(0.5_f32, Color32::from_black_alpha(48));
    painter.circle(knob, 6., Color32::from_gray(248), edge);
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), *value, ""));
    response
}

pub struct Tiles(Vec<(Rect, Tile)>);
enum Tile {
    Egui(TextureHandle),
    Sent(Picture),
}
fn tile(img: &RgbaImage, x: u32, y: u32, w: u32, h: u32) -> ColorImage {
    let (left, width) = (x as usize, w as usize);
    let source = img.as_raw().as_chunks::<4>().0;
    let mut pixels = vec![Color32::TRANSPARENT; width * h as usize];
    pixels
        .par_chunks_exact_mut(width)
        .zip(
            source
                .par_chunks_exact(img.width() as usize)
                .skip(y as usize),
        )
        .with_min_len(64)
        .for_each(|(out, row)| {
            for (color, &[r, g, b, a]) in out.iter_mut().zip(&row[left..left + width]) {
                *color = match a {
                    255 => Color32::from_rgb(r, g, b),
                    _ => Color32::from_rgba_unmultiplied(r, g, b, a),
                };
            }
        });
    ColorImage::new([width, h as usize], pixels)
}
impl Tiles {
    pub fn new(ctx: &Context, img: &RgbaImage) -> Self {
        let limit = ctx.input(|s| s.max_texture_side).clamp(256, 4096) as u32;
        let (w, h) = img.dimensions();
        let mut tiles = vec![];
        for y in (0..h).step_by(limit as usize) {
            for x in (0..w).step_by(limit as usize) {
                let (tw, th) = ((w - x).min(limit), (h - y).min(limit));
                let color = tile(img, x, y, tw, th);
                let tex = ctx.load_texture("frozen desktop", color, TextureOptions::NEAREST);
                let uv = Rect::from_min_max(
                    pos2(x as f32 / w as f32, y as f32 / h as f32),
                    pos2((x + tw) as f32 / w as f32, (y + th) as f32 / h as f32),
                );
                tiles.push((uv, Tile::Egui(tex)));
            }
        }
        Self(tiles)
    }
    /// Use textures that already are on the GPU, if the windows can draw them.
    pub fn shown(current: &Shared, sent: Vec<Sent>, all: Region) -> Option<Self> {
        if sent.is_empty() {
            return None;
        }
        let (w, h) = (all.w as f32, all.h as f32);
        let tile = |Sent { part, texture, gpu }| {
            let uv = Rect::from_min_max(
                pos2(part.x as f32 / w, part.y as f32 / h),
                pos2(part.right() as f32 / w, part.bottom() as f32 / h),
            );
            Some((uv, Tile::Sent(current.show(&gpu, texture)?)))
        };
        sent.into_iter().map(tile).collect::<Option<_>>().map(Self)
    }
    pub fn paint(&self, painter: &Painter, rect: Rect) {
        let transform = emath::RectTransform::from_to(UV, rect);
        for (uv, t) in &self.0 {
            let dst = transform.transform_rect(*uv);
            if dst.intersects(painter.clip_rect()) {
                let id = match t {
                    Tile::Egui(texture) => texture.id(),
                    Tile::Sent(picture) => picture.id,
                };
                painter.image(id, dst, UV, Color32::WHITE);
            }
        }
    }
}

pub fn shadow_outside(p: &Painter, bounds: Rect, selection: Rect, alpha: u8) {
    let cut = selection.intersect(bounds);
    let color = Color32::from_black_alpha(alpha);
    if !cut.is_positive() {
        p.rect_filled(bounds, 0, color);
        return;
    }
    for r in [
        Rect::from_min_max(bounds.min, pos2(bounds.right(), cut.top())),
        Rect::from_min_max(pos2(bounds.left(), cut.bottom()), bounds.max),
        Rect::from_min_max(pos2(bounds.left(), cut.top()), cut.left_bottom()),
        Rect::from_min_max(cut.right_top(), pos2(bounds.right(), cut.bottom())),
    ] {
        if r.is_positive() {
            p.rect_filled(r, 0, color);
        }
    }
}
pub fn size_label(p: &Painter, r: Rect, bounds: Rect, label: String) {
    let text = p.layout_no_wrap(label, FontId::monospace(14.), TEXT);
    let size = text.size() + vec2(18., 10.);
    let y = if r.top() >= bounds.top() + size.y + 8. {
        r.top() - size.y - 6.
    } else {
        r.top() + 6.
    };
    let at = pos2(
        (r.center().x - size.x / 2.)
            .clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left())),
        y.min(bounds.bottom() - size.y),
    );
    p.rect_filled(Rect::from_min_size(at, size), 6, BAR);
    p.galley(at + vec2(9., 5.), text, TEXT);
}
