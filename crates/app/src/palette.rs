//! Image controls shared by the overlay and detached editor.
use crate::{document::appearance::Appearance, preferences::Prefs, settings, style};
use egui::{self, *};
use image::RgbaImage;
use std::sync::Arc;
use winshot_canvas::{OptionsRow, Segment, Theme, toolbar_popover};
use winshot_imaging::{BeautifyMode, Effects, Preset, STYLE_NAMES};
use winshot_resources::tr;

fn swatch(
    ui: &Ui,
    theme: Theme,
    r: Rect,
    tex: &TextureHandle,
    label: &str,
    selected: bool,
) -> bool {
    let response = ui.interact(r.expand(1.), ui.id().with(tex.id()), Sense::click());
    Image::new((tex.id(), r.size()))
        .corner_radius(6)
        .paint_at(ui, r);
    if selected || response.hovered() {
        let ink = if selected {
            theme.accent
        } else {
            theme.icon.with_alpha(0.4)
        };
        ui.painter().rect_stroke(
            r.expand(2.),
            7,
            Stroke::new(2_f32, Color32::from(ink)),
            StrokeKind::Middle,
        );
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, label));
    response.on_hover_text(label).clicked()
}

fn choose_preset(e: &mut Effects, preset: Preset) {
    if matches!(preset, Preset::None | Preset::Vivid) {
        *e = Effects {
            beautify: e.beautify.take(),
            ..Default::default()
        };
    }
    e.preset = preset;
}

fn adjustment(
    ui: &mut Ui,
    theme: Theme,
    origin: Pos2,
    name: &str,
    value: &mut f32,
    limits: (f64, f64),
) -> bool {
    let label = tr(name);
    ui.painter().text(
        origin + vec2(0., 12.),
        Align2::LEFT_CENTER,
        &label,
        FontId::proportional(10.),
        ui.visuals().text_color(),
    );
    let mut child = ui.new_child(UiBuilder::new().id_salt(name));
    let mut row = OptionsRow::new(&mut child, theme, origin.x + 72., origin.y - 5.);
    if let Some(next) = row.slider_track(&label, f64::from(*value), limits, 150., true) {
        *value = next as f32;
        return true;
    }
    false
}

pub fn adjustments(
    button: &Response,
    theme: Theme,
    e: &mut Effects,
    textures: &mut Vec<TextureHandle>,
) -> bool {
    toolbar_popover(theme, button, 10., |ui| {
        let before = e.clone();
        let (area, _) = ui.allocate_exact_size(vec2(230., 298.), Sense::hover());
        let start = area.min;
        let heading = |ui: &Ui, label, dy| {
            ui.painter().text(
                start + vec2(0., dy),
                Align2::LEFT_TOP,
                tr(label),
                FontId::proportional(10.5),
                theme.icon.into(),
            );
        };
        heading(ui, "Presets", 0.);
        if textures.is_empty() {
            textures.extend(Preset::ALL.map(|p| style::texture(ui.ctx(), "preset", &p.swatch(52))));
        }
        for (idx, (tex, p)) in textures.iter().zip(Preset::ALL).enumerate() {
            let pos = start + vec2((idx % 4) as f32 * 58., 18. + (idx / 4) as f32 * 58.);
            let r = Rect::from_min_size(pos, Vec2::splat(52.));
            let label = tr(p.name());
            if swatch(ui, theme, r, tex, &label, e.preset == p) {
                choose_preset(e, p);
            }
            let at = r.center_bottom() - vec2(0., 9.);
            for (offset, color) in [
                (Vec2::splat(1.), Color32::from_black_alpha(153)),
                (Vec2::ZERO, Color32::WHITE),
            ] {
                ui.painter().text(
                    at + offset,
                    Align2::CENTER_CENTER,
                    &label,
                    FontId::proportional(8.),
                    color,
                );
            }
        }
        ui.painter().hline(
            area.x_range(),
            start.y + 138.,
            Stroke::new(1_f32, Color32::from(theme.icon.with_alpha(0.12))),
        );
        heading(ui, "Adjustments", 149.);
        let mut changed = false;
        for (idx, (name, value, range)) in [
            ("Brightness", &mut e.brightness, (-0.5, 0.5)),
            ("Contrast", &mut e.contrast, (0.5, 2.)),
            ("Saturation", &mut e.saturation, (0., 2.)),
            ("Sharpness", &mut e.sharpness, (0., 2.)),
        ]
        .into_iter()
        .enumerate()
        {
            changed |= adjustment(
                ui,
                theme,
                start + vec2(0., 169. + 24. * idx as f32),
                name,
                value,
                range,
            );
        }
        if changed {
            e.preset = Preset::None;
        }
        let reset = Rect::from_min_size(area.max - vec2(60., 22.), vec2(60., 22.));
        ui.spacing_mut().interact_size.y = 22.;
        if ui
            .put(reset, Button::new(RichText::new(tr("Reset")).size(10.)))
            .clicked()
        {
            choose_preset(e, Preset::None);
        }
        before != *e
    })
    .unwrap_or(false)
}

fn frame_slider(
    row: &mut OptionsRow<'_>,
    label: &str,
    value: &mut f32,
    limits: (f64, f64),
    enabled: bool,
) {
    if let Some(next) = row.slider(
        &tr(label),
        (*value).into(),
        limits,
        (60., 0.),
        enabled,
        |_| String::new(),
    ) {
        *value = next as f32;
    }
}

enum BackgroundChoice {
    Style(usize),
    Picture,
    ChooseFile,
}

fn gradients(
    ui: &mut Ui,
    theme: Theme,
    textures: &[TextureHandle],
    current: usize,
) -> Option<BackgroundChoice> {
    let count = textures.len();
    let rows = (count + 1).div_ceil(6);
    let (area, _) = ui.allocate_exact_size(vec2(188., 32. * rows as f32 - 4.), Sense::hover());
    let tile = |i: usize| {
        Rect::from_min_size(
            area.min + vec2(32. * (i % 6) as f32, 32. * (i / 6) as f32),
            Vec2::splat(28.),
        )
    };
    let mut picked = None;
    for (idx, tex) in textures.iter().enumerate() {
        let name = tr(STYLE_NAMES.get(idx).copied().unwrap_or("Custom Image"));
        if swatch(ui, theme, tile(idx), tex, &name, current == idx) {
            picked = Some(if idx == STYLE_NAMES.len() {
                BackgroundChoice::Picture
            } else {
                BackgroundChoice::Style(idx)
            });
        }
    }
    let add = tile(count);
    let upload = ui.interact(add, ui.id().with("custom image"), Sense::click());
    let alpha = if upload.hovered() { 0.25 } else { 0.15 };
    ui.painter()
        .rect_filled(add, 6, Color32::from(theme.icon.with_alpha(alpha)));
    winshot_canvas::paint_icon(
        ui.painter(),
        "image",
        add.shrink(7.),
        theme.icon.with_alpha(0.75).into(),
    );
    if upload.on_hover_text(tr("Choose Image...")).clicked() {
        picked = Some(BackgroundChoice::ChooseFile);
    }
    if picked.is_some() {
        Popup::close_all(ui.ctx());
    }
    picked
}

impl Appearance {
    pub fn controls(
        &mut self,
        ui: &mut Ui,
        prefs: &Prefs,
        effects: &mut Effects,
        background: &mut Option<Arc<RgbaImage>>,
        textures: &mut Vec<TextureHandle>,
        window: bool,
    ) -> bool {
        let theme = settings::theme(prefs);
        let at = ui.max_rect().min;
        let mut row = OptionsRow::new(ui, theme, at.x, at.y);
        if let Some(on) = row.checkbox(&tr("Beautify"), effects.beautify.is_some(), None) {
            self.set_enabled(effects, background, on, window, prefs);
        }
        let enabled = effects.beautify.is_some();
        row.separator();
        if !enabled {
            row.ui.disable();
        }
        let mut b = effects
            .beautify
            .clone()
            .unwrap_or_else(|| self.frame.clone());
        if !window {
            if let Some(mode) = row.segments_with_min_width(
                &[Segment::Text("W"), Segment::Text("R")],
                Some(b.mode as usize),
                if enabled { 2 } else { 0 },
                28.,
            ) {
                b.mode = if mode == 0 {
                    BeautifyMode::Window
                } else {
                    BeautifyMode::Rounded
                };
            }
            row.separator();
        }
        frame_slider(&mut row, "Padding", &mut b.padding, (16., 96.), enabled);
        if !window {
            frame_slider(&mut row, "Radius", &mut b.corner_radius, (0., 30.), enabled);
        }
        frame_slider(
            &mut row,
            "Shadow",
            &mut b.shadow_radius,
            (0., 100.),
            enabled,
        );
        if let Some(use_bg) = row.checkbox(&tr("Background"), b.background_enabled, None) {
            b.background_enabled = use_bg;
        }
        row.space(4.);
        let active = enabled && b.background_enabled;
        if self.custom {
            frame_slider(&mut row, "Blur", &mut b.background_blur, (0., 50.), active);
        }
        row.separator();
        if !active {
            row.ui.disable();
        }
        if textures.is_empty() {
            textures.extend((0..STYLE_NAMES.len()).map(|idx| {
                style::texture(
                    row.ui.ctx(),
                    "gradient",
                    &winshot_imaging::style_swatch(idx, 56),
                )
            }));
        }
        if textures.len() == STYLE_NAMES.len()
            && let Some(picture) = self.picture(prefs)
        {
            let thumbnail = image::imageops::thumbnail(picture.as_ref(), 56, 56);
            textures.push(style::texture(row.ui.ctx(), "custom gradient", &thumbnail));
        }
        let index = if self.custom && textures.len() > STYLE_NAMES.len() {
            STYLE_NAMES.len()
        } else {
            b.style_index % STYLE_NAMES.len()
        };
        let button = row.picture_button(
            vec2(38., 22.),
            &tr("Gradient Style"),
            false,
            None,
            |p, r, ink| {
                let square = Rect::from_min_size(r.min, Vec2::splat(22.));
                p.image(textures[index].id(), square, style::UV, Color32::WHITE);
                let mid = pos2(r.right() - 7., r.center().y);
                p.line_segment(
                    [mid + vec2(-3., -1.), mid + vec2(0., 2.)],
                    Stroke::new(1.2_f32, ink),
                );
                p.line_segment(
                    [mid + vec2(0., 2.), mid + vec2(3., -1.)],
                    Stroke::new(1.2_f32, ink),
                );
            },
        );
        let width = row.x + 4. - at.x;
        row.ui
            .advance_cursor_after_rect(Rect::from_min_size(at, vec2(width, 34.)));
        let old_custom = self.custom;
        let mut choose = false;
        if active
            && let Some(choice) = toolbar_popover(theme, &button, 8., |ui| {
                gradients(ui, theme, textures, index)
            })
            .flatten()
        {
            match choice {
                BackgroundChoice::Style(idx) => {
                    self.custom = false;
                    *background = None;
                    b.style_index = idx;
                }
                BackgroundChoice::Picture => {
                    *background = self.picture(prefs);
                    self.custom = background.is_some();
                }
                BackgroundChoice::ChooseFile => choose = true,
            }
        }
        if enabled && (old_custom != self.custom || Some(&b) != effects.beautify.as_ref()) {
            self.frame_changed = true;
            effects.beautify = Some(b);
        }
        choose
    }
}
