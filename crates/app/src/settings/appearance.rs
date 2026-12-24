//! Settings follows Windows separately from the toolbar's Dark/Light/System setting.
use egui::*;
use std::{path::PathBuf, sync::Arc};
use windows_sys::Win32::{Foundation::HWND, Graphics::Dwm::DwmSetWindowAttribute};

const SEMIBOLD: &str = "seguisb.ttf";
const BOLD: &str = "segoeuib.ttf";

/// Keep the language-specific fallbacks installed by style::apply. Egui's
/// built-in "strong" changes ink color, so the two Segoe weights are separate.
pub(crate) fn install_weights(ctx: &Context) {
    let mut fonts = ctx.fonts(|fonts| fonts.definitions().clone());
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    let mut changed = false;
    for name in [SEMIBOLD, BOLD] {
        if !fonts.font_data.contains_key(name)
            && let Ok(bytes) = std::fs::read(dir.join(name))
        {
            fonts
                .font_data
                .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            let mut family = fallback.clone();
            family.insert(0, name.into());
            fonts.families.insert(FontFamily::Name(name.into()), family);
            changed = true;
        }
    }
    if changed {
        ctx.set_fonts(fonts);
        ctx.request_repaint();
    }
}

pub(crate) fn emphasis(ui: &Ui, size: f32) -> FontId {
    let face = FontFamily::Name(if size >= 20. {
        BOLD.into()
    } else {
        SEMIBOLD.into()
    });
    if ui.fonts(|fonts| fonts.definitions().families.contains_key(&face)) {
        FontId::new(size, face)
    } else {
        FontId::proportional(size)
    }
}

pub(crate) fn apply(ctx: &Context, theme: Theme, hwnd: HWND) {
    install_weights(ctx);
    let dark = theme == Theme::Dark;
    let gray = |d, l| Color32::from_gray(if dark { d } else { l });
    let text = gray(0xf1, 0x19);
    let accent = if dark {
        Color32::from_rgb(10, 132, 255)
    } else {
        Color32::from_rgb(0, 122, 255)
    };
    ctx.set_theme(theme);
    ctx.style_mut(|style| {
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(13.));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(11.));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(11.));
        style.spacing.item_spacing = vec2(8., 6.);
        style.spacing.interact_size = vec2(20., 22.);
        style.spacing.button_padding = vec2(7., 2.);
        style.spacing.icon_width = 12.;
        style.spacing.icon_width_inner = 7.5;
        style.spacing.icon_spacing = 5.;
        style.spacing.combo_width = 44.;
        style.spacing.slider_width = 120.;
        style.spacing.slider_rail_height = 4.;
        style.spacing.scroll = style::ScrollStyle {
            bar_width: 6.,
            floating_width: 6.,
            floating_allocated_width: 12.,
            bar_inner_margin: 3.,
            bar_outer_margin: 3.,
            dormant_handle_opacity: 0.35,
            active_handle_opacity: 0.35,
            interact_handle_opacity: 0.5,
            active_background_opacity: 0.,
            interact_background_opacity: 0.,
            ..style::ScrollStyle::floating()
        };
        style.animation_time = 0.10;
        style.interaction.selectable_labels = false;
        let mut v = theme.default_visuals();
        v.panel_fill = gray(0x27, 0xec);
        v.window_fill = gray(0x30, 0xf3);
        v.extreme_bg_color = gray(0x40, 0xe0);
        v.weak_text_color = Some(gray(0xaf, 0x63));
        v.window_stroke = Stroke::new(1_f32, gray(0x52, 0xc4));
        v.popup_shadow = epaint::Shadow::NONE;
        v.selection.bg_fill = accent;
        v.selection.stroke = Stroke::new(1_f32, Color32::WHITE);
        v.slider_trailing_fill = true;
        v.handle_shape = style::HandleShape::Circle;
        v.hyperlink_color = if dark {
            Color32::from_rgb(93, 173, 255)
        } else {
            Color32::from_rgb(0, 102, 204)
        };
        v.widgets.noninteractive.fg_stroke = Stroke::new(1_f32, text);
        v.widgets.noninteractive.bg_stroke = v.window_stroke;
        for (widget, fill) in [
            (&mut v.widgets.inactive, v.extreme_bg_color),
            (&mut v.widgets.hovered, gray(0x4a, 0xc7)),
            (&mut v.widgets.open, gray(0x47, 0xd5)),
            (&mut v.widgets.active, accent),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.bg_stroke = Stroke::NONE;
            widget.fg_stroke =
                Stroke::new(1.3_f32, if fill == accent { Color32::WHITE } else { text });
            widget.corner_radius = CornerRadius::same(4);
            widget.expansion = 0.;
        }
        style.visuals = v;
    });
    if !hwnd.is_null() {
        let enabled = i32::from(dark);
        // DWMWA_USE_IMMERSIVE_DARK_MODE. Older Windows versions ignore it.
        unsafe { DwmSetWindowAttribute(hwnd, 20, (&raw const enabled).cast(), 4) };
    }
}
