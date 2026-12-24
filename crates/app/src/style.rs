//! Shared measurements and colors for the frozen-screen controls, editor and
//! inspectors. Let the image own the contrast. Violet marks the active tool,
//! resize handles and primary action, and red is reserved for recording.
use egui::{self, *};
use image::RgbaImage;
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
pub const SOFT: Color32 = Color32::from_rgb(175, 175, 183);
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

pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into())
        .join("Fonts");
    let lang = winshot_resources::language();
    let regional = match lang.as_str() {
        "ja" => "YuGothM.ttc",
        "zh-Hans" => "msyh.ttc",
        "zh-Hant" => "msjh.ttc",
        "ko" => "malgun.ttf",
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
        if let Ok(bytes) = std::fs::read(dir.join(name)) {
            fonts
                .font_data
                .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            let entries = fonts.families.entry(family).or_default();
            if priority {
                entries.insert(0, name.to_owned());
            } else {
                entries.push(name.into());
            }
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
pub fn heading(ui: &mut Ui, key: &str) {
    ui.add_space(8.);
    ui.label(RichText::new(tr(key)).size(16.).strong());
    ui.add_space(2.);
}
pub fn surface() -> Frame {
    Frame::new()
        .fill(BAR)
        .corner_radius(7)
        .stroke(Stroke::new(1_f32, Color32::from_white_alpha(18)))
        .inner_margin(5)
}
pub fn group(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(Color32::from_rgb(38, 38, 42))
        .corner_radius(8)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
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
pub struct Tiles(Vec<(Rect, TextureHandle)>);
impl Tiles {
    pub fn new(ctx: &Context, img: &RgbaImage) -> Self {
        let limit = ctx.input(|s| s.max_texture_side).clamp(256, 4096) as u32;
        let (w, h) = img.dimensions();
        let mut tiles = vec![];
        for y in (0..h).step_by(limit as usize) {
            for x in (0..w).step_by(limit as usize) {
                let (tw, th) = ((w - x).min(limit), (h - y).min(limit));
                let color = if tw == w {
                    let lo = (y * w) as usize * 4;
                    ColorImage::from_rgba_unmultiplied(
                        [tw as usize, th as usize],
                        &img.as_raw()[lo..lo + (tw * th) as usize * 4],
                    )
                } else {
                    let crop = image::imageops::crop_imm(img, x, y, tw, th).to_image();
                    ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], crop.as_raw())
                };
                let tex = ctx.load_texture("frozen desktop", color, TextureOptions::NEAREST);
                let uv = Rect::from_min_max(
                    pos2(x as f32 / w as f32, y as f32 / h as f32),
                    pos2((x + tw) as f32 / w as f32, (y + th) as f32 / h as f32),
                );
                tiles.push((uv, tex));
            }
        }
        Self(tiles)
    }
    pub fn paint(&self, painter: &Painter, rect: Rect) {
        let transform = emath::RectTransform::from_to(UV, rect);
        for (uv, t) in &self.0 {
            let dst = transform.transform_rect(*uv);
            if dst.intersects(painter.clip_rect()) {
                painter.image(t.id(), dst, UV, Color32::WHITE);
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
