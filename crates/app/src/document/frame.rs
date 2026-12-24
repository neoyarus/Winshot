use super::*;
use egui::{Color32, Painter, emath::RectTransform, pos2, vec2};

#[derive(PartialEq)]
struct PreviewKey {
    source: usize,
    backdrop_source: Option<winshot_canvas::Picture>,
    size: (u32, u32),
    background: Option<usize>,
    frame: Beautify,
    scale: f32,
    limit: u32,
}

pub(super) struct Preview {
    key: PreviewKey,
    backdrop: TextureHandle,
    origin: (u32, u32),
    corners: Vec<(Rect, TextureHandle)>,
}

impl Preview {
    fn new(
        ctx: &egui::Context,
        key: PreviewKey,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
    ) -> Result<Self> {
        let [r, g, b, _] = style::CANVAS.to_array();
        let layers = if let Some(base) = &key.backdrop_source {
            key.frame
                .preview_with_source(base.image(), background, key.scale, [r, g, b])?
        } else {
            key.frame
                .preview_layers(source, background, key.scale, key.limit, [r, g, b])?
        };
        let corners = layers
            .corners
            .into_iter()
            .map(|corner| {
                let [x, y, w, h] = corner.rect.map(|v| v as f32);
                let rect = Rect::from_min_size(pos2(x, y), vec2(w, h));
                (rect, style::texture(ctx, "frame corner", &corner.image))
            })
            .collect();
        Ok(Self {
            key,
            backdrop: style::texture(ctx, "presentation frame", &layers.backdrop),
            origin: layers.content_origin,
            corners,
        })
    }

    /// Fit the texture to the export geometry. A reduced preview rounds the
    /// title and padding separately, so map their boundaries independently
    /// to keep them flush with the live canvas when zoomed in.
    fn paint_backdrop(&self, painter: &Painter, outer: Rect) -> Rect {
        let frame = &self.key.frame;
        let (w, h) = self.key.size;
        let (fw, fh) = frame.dimensions((w, h), self.key.scale);
        let (x, y) = frame.content_origin(self.key.scale);
        let zoom = outer.size() / vec2(fw as f32, fh as f32);
        let inner = Rect::from_min_size(
            outer.min + vec2(x as f32, y as f32) * zoom,
            vec2(w as f32, h as f32) * zoom,
        );
        if self.backdrop.size() == [fw as usize, fh as usize] {
            painter.image(self.backdrop.id(), outer, style::UV, Color32::WHITE);
            return inner;
        }
        let [tw, th] = self.backdrop.size().map(|v| v as f32);
        let (pad, top) = (self.origin.0 as f32, self.origin.1 as f32);
        let xs = [
            (outer.left(), 0.),
            (inner.left(), pad / tw),
            (inner.right(), 1. - pad / tw),
            (outer.right(), 1.),
        ];
        let ys = [
            (outer.top(), 0.),
            (outer.top() + x as f32 * zoom.y, pad / th),
            (inner.top(), top / th),
            (inner.bottom(), 1. - pad / th),
            (outer.bottom(), 1.),
        ];
        let mut mesh = egui::Mesh::with_texture(self.backdrop.id());
        for &[(x1, u1), (x2, u2)] in xs.array_windows() {
            for &[(y1, v1), (y2, v2)] in ys.array_windows() {
                if x2 > x1 && y2 > y1 {
                    let rect = Rect::from_min_max(pos2(x1, y1), pos2(x2, y2));
                    let uv = Rect::from_min_max(pos2(u1, v1), pos2(u2, v2));
                    mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
                }
            }
        }
        painter.add(mesh);
        inner
    }

    fn paint_corners(&self, painter: &Painter, inner: Rect) {
        let (w, h) = self.key.size;
        let source = Rect::from_min_size(egui::Pos2::ZERO, vec2(w as f32, h as f32));
        let transform = RectTransform::from_to(source, inner);
        for (rect, patch) in &self.corners {
            painter.image(
                patch.id(),
                transform.transform_rect(*rect),
                style::UV,
                Color32::WHITE,
            );
        }
    }
}

impl Document {
    /// The capture selection is the source, excluding any added padding.
    /// This reverses paint_backdrop's mapping, including the window title.
    pub fn frame_rect(&self, inner: Rect) -> Rect {
        let Some(frame) = &self.effects.beautify else {
            return inner;
        };
        let (w, h) = self.source_pixels().dimensions();
        let (fw, fh) = self.size();
        let (x, y) = frame.content_origin(self.canvas.scale() as f32);
        let k = inner.size() / vec2(w as f32, h as f32);
        Rect::from_min_size(
            inner.min - vec2(x as f32, y as f32) * k,
            vec2(fw as f32, fh as f32) * k,
        )
    }

    /// Annotations always stay live. At full resolution a fractional inset
    /// requires filtering the source and backdrop together at the frame edge.
    pub fn show(&mut self, ui: &mut Ui, outer: Rect, interactive: bool) -> Result<egui::Response> {
        self.show_view(ui, outer, interactive, None)
    }
    pub fn show_view(
        &mut self,
        ui: &mut Ui,
        outer: Rect,
        interactive: bool,
        view: Option<Rect>,
    ) -> Result<egui::Response> {
        let was_custom = self.canvas.custom_options_active();
        let response = self.paint_view(ui, outer, interactive, view)?;
        if was_custom && !self.canvas.custom_options_active() {
            self.frame_options = false;
        }
        Ok(response)
    }

    fn paint_view(
        &mut self,
        ui: &mut Ui,
        outer: Rect,
        interactive: bool,
        view: Option<Rect>,
    ) -> Result<egui::Response> {
        self.adjust()?;
        self.canvas.config.interactive = interactive && self.pending.is_none();
        let paint = |ui: &mut Ui, canvas: &mut winshot_canvas::Canvas, inner: Rect| {
            let Some(zoomed) = view else {
                return canvas.show(ui, inner);
            };
            let clip = ui.clip_rect();
            ui.set_clip_rect(clip.intersect(inner));
            let response = canvas.show(ui, zoomed);
            ui.set_clip_rect(clip);
            response
        };
        let Some(frame) = &self.effects.beautify else {
            return Ok(paint(ui, &mut self.canvas, outer));
        };
        let source = self.source_pixels();
        let background = self.background.as_deref();
        let scale = self.canvas.scale() as f32;
        let limit = ui.input(|i| i.max_texture_side.min(1600)) as u32;
        let (w, h) = frame.dimensions(source.dimensions(), scale);
        let filtered = view.is_none() && frame.fractional_origin(scale) && w.max(h) <= limit;
        let key = PreviewKey {
            source: source.as_ptr() as usize,
            backdrop_source: filtered.then(|| self.canvas.shown_base().clone()),
            size: source.dimensions(),
            background: background.map(|pixels| pixels.as_ptr() as usize),
            frame: frame.clone(),
            scale,
            limit,
        };
        if self.preview.as_ref().is_none_or(|p| p.key != key) {
            self.preview = Some(Preview::new(ui.ctx(), key, source, background)?);
        }
        let preview = self.preview.as_ref().unwrap();
        let inner = preview.paint_backdrop(ui.painter(), outer);
        let response = if filtered {
            self.canvas.show_with_backdrop(ui, inner)
        } else {
            paint(ui, &mut self.canvas, inner)
        };
        preview.paint_corners(ui.painter(), inner);
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::raster::Raster;
    use egui::{CentralPanel, Context, Frame, Mesh, Pos2, RawInput};
    use image::Rgba;
    use winshot_imaging::BeautifyMode;

    fn document(size: (u32, u32), scale: f32) -> Document {
        let image = RgbaImage::from_fn(size.0, size.1, |x, y| {
            let alpha = [0, 87, 153, 255][((x / 7 + y / 5) % 4) as usize];
            Rgba([241, 41, 8, alpha])
        });
        let mut project = Project::new(image);
        project.scale = scale;
        let mut doc = Document::from_project(project, &Prefs::default(), true).unwrap();
        doc.effects.invert = true;
        doc
    }

    fn paint(ctx: &Context, doc: &mut Document, size: [u32; 2]) -> (egui::FullOutput, Rect) {
        let outer = Rect::from_min_size(Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
        let mut inner = Rect::NOTHING;
        let output = ctx.run(
            RawInput {
                screen_rect: Some(outer),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let mut stage = Mesh::default();
                    stage.add_colored_rect(outer, style::CANVAS);
                    ui.painter().add(stage);
                    inner = doc.show(ui, outer, false).unwrap().rect;
                });
            },
        );
        (output, inner)
    }

    #[test]
    fn live_composite_matches_export_on_translucent_and_rounded_pixels() -> Result<()> {
        use BeautifyMode::*;
        for (mode, snapped, background) in [
            (Rounded, false, false),
            (Rounded, false, true),
            (Window, false, true),
            (Window, false, false),
            (Window, true, false),
        ] {
            let ctx = Context::default();
            let mut doc = document((93, 65), 1.5);
            doc.effects.beautify = Some(Beautify {
                mode,
                is_window_snap: snapped,
                background_enabled: background,
                padding: 11.,
                corner_radius: 32.,
                shadow_radius: 11.,
                ..Default::default()
            });
            if background && mode == Rounded {
                doc.background = Some(Arc::new(RgbaImage::from_pixel(
                    4,
                    4,
                    Rgba([34, 67, 166, 127]),
                )));
            }
            let (w, h) = doc.size();
            let (output, _) = paint(&ctx, &mut doc, [w, h]);
            let live = Raster::default()
                .frame(&ctx, output, [w, h], true)?
                .unwrap();
            let export = doc.project()?.flattened.unwrap();
            assert_eq!(export.dimensions(), live.dimensions());
            let stage = style::CANVAS.to_array();
            for (x, y, p) in export.enumerate_pixels() {
                let alpha = u32::from(p[3]);
                for (k, base) in stage[..3].iter().enumerate() {
                    let value =
                        (u32::from(p[k]) * alpha + u32::from(*base) * (255 - alpha) + 127) / 255;
                    // The live renderer rounds to premultiplied bytes for each
                    // layer, while the export keeps straight alpha to the end.
                    assert!(
                        live[(x, y)][k].abs_diff(value as u8) <= 3,
                        "{mode:?} snapped={snapped} bg={background} at {x},{y}: live {:?}, export {p:?} over {stage:?}",
                        live[(x, y)]
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn fractional_preview_keeps_annotations_live_and_refreshes_on_adjustments() -> Result<()> {
        use winshot_canvas::{Annotation, Color, Tool, pt};
        let ctx = Context::default();
        let mut doc = document((93, 65), 1.5);
        doc.effects.beautify = Some(Beautify {
            mode: BeautifyMode::Rounded,
            padding: 11.,
            shadow_radius: 0.,
            ..Default::default()
        });
        let (w, h) = doc.size();
        let mut renderer = Raster::default();
        let mut next = |doc: &mut Document| -> Result<_> {
            let (output, _) = paint(&ctx, doc, [w, h]);
            let image = renderer.frame(&ctx, output, [w, h], true)?.unwrap();
            Ok((doc.preview.as_ref().unwrap().backdrop.id(), image))
        };
        let (id, plain) = next(&mut doc)?;
        doc.canvas.add(Annotation::new(
            Tool::FilledRectangle,
            pt(20., 10.),
            pt(48., 34.),
            Color::RED,
            2.,
        ));
        let (with_mark, marked) = next(&mut doc)?;
        assert_eq!(with_mark, id);
        assert_ne!(plain[(66, 46)], marked[(66, 46)]);
        doc.effects.invert = false;
        let (new_id, changed) = next(&mut doc)?;
        assert_ne!(new_id, id);
        assert_eq!(changed[(66, 46)], marked[(66, 46)]);
        assert_ne!(changed[(90, 40)], marked[(90, 40)]);
        Ok(())
    }

    #[test]
    fn reduced_artwork_tracks_export_bounds_and_reuses_textures_across_edits() {
        let ctx = Context::default();
        let mut doc = document((2101, 87), 1.25);
        let frame = Beautify {
            padding: 9.,
            corner_radius: 14.,
            ..Default::default()
        };
        let (x, y) = frame.content_origin(1.25);
        doc.effects.beautify = Some(frame);
        let (w, h) = doc.size();
        let (_, inner) = paint(&ctx, &mut doc, [w, h]);
        assert_eq!(
            inner,
            Rect::from_min_size(pos2(x as f32, y as f32), vec2(2101., 87.))
        );
        let preview = doc.preview.as_ref().unwrap();
        let id = preview.backdrop.id();
        assert!(preview.backdrop.size()[0] <= 1600);
        doc.effects.invert = false;
        let (_, zoomed) = paint(&ctx, &mut doc, [2 * w, 2 * h]);
        assert_eq!(zoomed.min, inner.min * 2.);
        assert_eq!(zoomed.size(), inner.size() * 2.);
        assert_eq!(doc.preview.as_ref().unwrap().backdrop.id(), id);
        doc.background = Some(Arc::new(RgbaImage::from_pixel(
            2,
            2,
            Rgba([89, 20, 141, 255]),
        )));
        paint(&ctx, &mut doc, [w, h]);
        assert_ne!(doc.preview.as_ref().unwrap().backdrop.id(), id);
    }
}
