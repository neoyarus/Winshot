//! Popovers for the image itself, shared by the overlay and the editor.
use crate::{
    document::{Document, Popover},
    output::image_dialog,
    preferences::Prefs,
    style,
};
use anyhow::Result;
use egui::{self, *};
use std::sync::Arc;
use winshot_canvas::RedactKind;
use winshot_imaging::{self, Beautify, BeautifyMode, Effects, Preset, STYLE_NAMES};
use winshot_resources::tr;

fn swatch(ui: &mut Ui, tex: &TextureHandle, label: &str, selected: bool) -> bool {
    let (rect, b) = ui.allocate_exact_size(Vec2::splat(38.), Sense::click());
    if selected || b.hovered() {
        ui.painter().rect_stroke(
            rect,
            8,
            Stroke::new(2.0_f32, if selected { style::TEXT } else { style::SOFT }),
            StrokeKind::Inside,
        );
    }
    let area = rect.shrink(3.);
    Image::new((tex.id(), area.size()))
        .corner_radius(5)
        .paint_at(ui, area);
    b.on_hover_text(tr(label)).clicked()
}
fn slider(ui: &mut Ui, label: &str, v: &mut f32, min: f32, max: f32, suffix: &str) {
    ui.horizontal(|ui| {
        ui.allocate_ui(vec2(105., 20.), |ui| {
            ui.label(tr(label));
        });
        ui.spacing_mut().slider_width = 114.;
        ui.add(
            Slider::new(v, min..=max)
                .suffix(suffix)
                .max_decimals(if suffix.is_empty() { 2 } else { 0 }),
        );
    });
}
impl Document {
    pub fn popover(&mut self, ctx: &Context, prefs: &Prefs, anchor: Rect) -> Result<()> {
        let Some(panel) = self.panel else {
            return Ok(());
        };
        let mut open = true;
        let mut close = false;
        let bounds = ctx.content_rect();
        let x = (anchor.right() - 320.)
            .max(bounds.left() + 8.)
            .min((bounds.right() - 330.).max(bounds.left()));
        let y = if anchor.top() > bounds.center().y {
            (anchor.top() - 520.).max(bounds.top() + 6.)
        } else {
            anchor.bottom() + 6.
        };
        let title = match panel {
            Popover::Frame => "Beautify",
            Popover::Adjust => "Adjust (Image Effects)",
            Popover::Redact => "Auto-Redact",
        };
        let window = Window::new(tr(title))
            .id(Id::new(("winshot effects", ctx.viewport_id(), panel as u8)))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(pos2(x, y))
            .default_width(296.)
            .max_height((bounds.height() - 48.).max(180.))
            .vscroll(true)
            .show(ctx, |ui| -> Result<()> {
                ui.set_width(296.);
                match panel {
                    Popover::Redact => {
                        for (mode, name) in [
                            (RedactKind::SensitiveText, "Sensitive data"),
                            (RedactKind::AllText, "Text"),
                            (RedactKind::Faces, "Faces"),
                            (RedactKind::People, "People"),
                        ] {
                            if ui.add_sized([296., 30.], Button::new(tr(name))).clicked() {
                                self.begin_redaction(mode, prefs);
                                close = true;
                            }
                        }
                    }
                    Popover::Adjust => {
                        let e = &mut self.effects;
                        ui.horizontal_wrapped(|ui| {
                            for preset in Preset::ALL {
                                if ui
                                    .selectable_label(e.preset == preset, tr(preset.name()))
                                    .clicked()
                                {
                                    e.preset = preset;
                                }
                            }
                        });
                        ui.separator();
                        slider(ui, "Brightness", &mut e.brightness, -0.5, 0.5, "");
                        slider(ui, "Contrast", &mut e.contrast, 0.5, 2., "");
                        slider(ui, "Saturation", &mut e.saturation, 0., 2., "");
                        slider(ui, "Sharpness", &mut e.sharpness, 0., 2., "");
                        ui.checkbox(&mut e.invert, tr("Invert Colors"));
                        if ui.button(tr("Reset")).clicked() {
                            *e = Effects {
                                beautify: e.beautify.take(),
                                ..Default::default()
                            };
                        }
                    }
                    Popover::Frame => {
                        let b = self.effects.beautify.get_or_insert_with(Beautify::default);
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut b.mode, BeautifyMode::Window, tr("Window"));
                            ui.selectable_value(&mut b.mode, BeautifyMode::Rounded, tr("Rounded"));
                            ui.separator();
                            ui.checkbox(&mut b.background_enabled, tr("Background"));
                        });
                        if self.swatches.is_empty() {
                            self.swatches = (0..STYLE_NAMES.len())
                                .map(|index| {
                                    style::texture(
                                        ctx,
                                        "gradient",
                                        &winshot_imaging::style_swatch(index, 56),
                                    )
                                })
                                .collect();
                        }
                        let mut changed_bg = false;
                        Grid::new("gradient selection")
                            .num_columns(7)
                            .spacing(vec2(4., 4.))
                            .show(ui, |ui| {
                                for (idx, tex) in self.swatches.iter().enumerate() {
                                    if swatch(
                                        ui,
                                        tex,
                                        STYLE_NAMES[idx],
                                        self.background.is_none() && b.style_index == idx,
                                    ) {
                                        b.style_index = idx;
                                        b.background_enabled = true;
                                        self.background = None;
                                        changed_bg = true;
                                    }
                                    if idx % 7 == 6 {
                                        ui.end_row();
                                    }
                                }
                            });
                        ui.horizontal(|ui| -> Result<()> {
                            if ui.button(tr("Choose Image...")).clicked()
                                && let Some(path) = image_dialog().pick_file()
                            {
                                self.background =
                                    Some(Arc::new(winshot_storage::load_image(path)?));
                                b.background_enabled = true;
                                changed_bg = true;
                            }
                            if self.background.is_some() && ui.button(tr("Remove")).clicked() {
                                self.background = None;
                                changed_bg = true;
                            }
                            Ok(())
                        })
                        .inner?;
                        slider(ui, "Padding", &mut b.padding, 0., 200., " px");
                        slider(ui, "Corner radius", &mut b.corner_radius, 0., 80., " px");
                        slider(ui, "Shadow", &mut b.shadow_radius, 0., 64., " px");
                        slider(ui, "Background blur", &mut b.background_blur, 0., 50., "");
                        if ui.button(tr("Remove Frame")).clicked() {
                            self.effects.beautify = None;
                            self.background = None;
                            changed_bg = true;
                            close = true;
                        }
                        if changed_bg {
                            self.invalidate_preview();
                        }
                    }
                }
                Ok(())
            });
        if let Some(w) = window
            && let Some(inner) = w.inner
        {
            inner?;
        }
        if !open || close {
            self.panel = None;
        }
        Ok(())
    }
}
