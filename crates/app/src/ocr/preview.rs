//! Keep the source pixels for editing, but send only a thumbnail to egui.
//! The translated preview and the project use the same canvas annotations.
use super::document::Document;
use crate::{operations::Task, style};
use anyhow::{Result, ensure};
use egui::{
    Color32, Context, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, emath, pos2, vec2,
};
use image::{RgbaImage, imageops};
use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};
use winshot_canvas::{Annotation, Canvas, Color, Tool, pt};
use winshot_resources::tr;
use winshot_storage::Project;
use winshot_vision::{Scan, translation_overlays};

enum Thumbnail {
    Pixels(RgbaImage),
    Texture(TextureHandle),
}

impl Thumbnail {
    fn new(image: &RgbaImage) -> Self {
        let largest = image.width().max(image.height());
        let size = |n: u32| ((u64::from(n) * 1280 / u64::from(largest)) as u32).max(1);
        Self::Pixels(if largest <= 1280 {
            image.clone()
        } else {
            imageops::thumbnail(image, size(image.width()), size(image.height()))
        })
    }

    fn texture(&mut self, ctx: &Context) -> &TextureHandle {
        if let Self::Pixels(pixels) = self {
            *self = Self::Texture(style::texture(ctx, "OCR", pixels));
        }
        let Self::Texture(texture) = self else {
            unreachable!()
        };
        texture
    }
}

struct Translated {
    thumbnail: Thumbnail,
    annotations: serde_json::Value,
}

pub(crate) fn annotations(
    image: &RgbaImage,
    scan: &Scan,
    text: &str,
    scale: f64,
) -> Result<Vec<Annotation>> {
    let overlays = translation_overlays(image, scan, text)?;
    ensure!(!overlays.is_empty(), "{}", tr(super::EMPTY));
    Ok(overlays
        .into_iter()
        .map(|overlay| {
            let [r, g, b] = overlay.background;
            let [x, y, w, h] = overlay.source_bounds.xywh().map(|n| f64::from(n) / scale);
            let mut annotation = Annotation::new(
                Tool::TranslateOverlay,
                pt(x - 1., y - 1.),
                pt(x + w + 1., y + h + 1.),
                Color::rgb(r, g, b),
                0.,
            );
            annotation.text = Some(overlay.text);
            annotation.font_size = ((h + 2.) * 0.65).max(8.);
            annotation
        })
        .collect())
}

fn render(image: &RgbaImage, scan: &Scan, text: &str) -> Result<Translated> {
    let mut canvas = Canvas::new(image.clone());
    canvas.set_translation(annotations(image, scan, text, 1.)?);
    Ok(Translated {
        thumbnail: Thumbnail::new(&canvas.render()),
        annotations: canvas.annotations_json()?,
    })
}

pub(crate) struct Preview {
    image: Arc<RgbaImage>,
    pub scan: Arc<Scan>,
    original: Thumbnail,
    translated: Option<Translated>,
    rendering: Option<Task<Translated>>,
    refresh_at: Option<Instant>,
    word_ranges: Vec<Range<usize>>,
}

impl Preview {
    pub fn new(image: RgbaImage, scan: Scan) -> Self {
        // Recognition emits ordered byte offsets. Convert all of them with a
        // single pass, even for a long scrolling capture.
        let mut cursor = 0;
        let mut byte = 0;
        let word_ranges = scan
            .words
            .iter()
            .map(|word| {
                cursor += scan.text[byte..word.start].chars().count();
                byte = word.start;
                cursor..cursor + word.text.chars().count()
            })
            .collect();
        Self {
            original: Thumbnail::new(&image),
            image: Arc::new(image),
            scan: Arc::new(scan),
            translated: None,
            rendering: None,
            refresh_at: None,
            word_ranges,
        }
    }

    pub(super) fn invalidate(&mut self, doc: &Document, typing: bool) {
        self.translated = None;
        self.rendering = None;
        self.refresh_at = doc
            .translated()
            .then(|| Instant::now() + Duration::from_millis(if typing { 300 } else { 0 }));
    }

    pub(super) fn poll(&mut self, ctx: &Context, doc: &Document) -> Result<()> {
        if let Some(when) = self.refresh_at {
            if Instant::now() >= when {
                self.refresh_at = None;
                let (image, scan, text) =
                    (self.image.clone(), self.scan.clone(), doc.text().to_owned());
                self.rendering = Some(Task::start(move || render(&image, &scan, &text)));
            } else {
                ctx.request_repaint_after(when.saturating_duration_since(Instant::now()));
            }
        }
        if let Some(task) = &self.rendering {
            if let Some(result) = task.poll() {
                self.rendering = None;
                self.translated = Some(result?);
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }
        Ok(())
    }

    pub fn project(&self) -> Project {
        let mut project = Project::new((*self.image).clone());
        if let Some(rendered) = &self.translated {
            project.annotations = rendered.annotations.clone();
        }
        project
    }

    pub(super) fn show(&mut self, ui: &mut Ui, doc: &mut Document, code: Option<usize>) -> bool {
        let (w, h) = self.image.dimensions();
        let size = vec2(ui.available_width(), (ui.available_height() - 40.).max(1.));
        let (area, response) = ui.allocate_exact_size(size, Sense::click());
        let rect = style::fit(area, (w, h));
        let thumbnail = self
            .translated
            .as_mut()
            .map_or(&mut self.original, |r| &mut r.thumbnail);
        let id = thumbnail.texture(ui.ctx()).id();
        let painter = ui.painter_at(area);
        painter.image(id, rect, style::UV, Color32::WHITE);
        painter.rect_stroke(
            rect,
            1,
            Stroke::new(1_f32, style::DIVIDER),
            StrokeKind::Outside,
        );
        let transform = emath::RectTransform::from_to(
            Rect::from_min_size(pos2(0., 0.), vec2(w as f32, h as f32)),
            rect,
        );
        let map = |bounds: winshot_vision::Rect| {
            let [x, y, width, height] = bounds.xywh();
            transform.transform_rect(Rect::from_min_size(pos2(x, y), vec2(width, height)))
        };
        if let Some(bounds) = code.and_then(|i| self.scan.barcodes.get(i)?.bounds) {
            let area = map(bounds).expand(4.).intersect(rect);
            painter.rect_stroke(
                area,
                2,
                Stroke::new(2_f32, style::ACCENT),
                StrokeKind::Inside,
            );
        }

        if !doc.translated() && doc.text() == self.scan.text {
            for (word, range) in self.scan.words.iter().zip(&self.word_ranges) {
                let bounds = map(word.bounds);
                let hovered = response.hover_pos().is_some_and(|p| bounds.contains(p));
                if hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    if response.clicked() {
                        doc.select(range.clone());
                    }
                }
                if hovered
                    || (range.start < doc.selection.end
                        && range.end > doc.selection.start
                        && !doc.selection.is_empty())
                {
                    painter.rect_filled(
                        bounds,
                        1,
                        style::ACCENT.gamma_multiply(if hovered { 0.44 } else { 0.21 }),
                    );
                    if hovered {
                        painter.rect_stroke(
                            bounds,
                            1,
                            Stroke::new(1_f32, style::ACCENT),
                            StrokeKind::Outside,
                        );
                    }
                }
            }
        }
        let ready = !doc.translated() || self.translated.is_some();
        ui.vertical_centered(|ui| {
            if self.rendering.is_some() || self.refresh_at.is_some() {
                ui.spinner();
                false
            } else {
                ui.add_enabled(ready, egui::Button::new(tr("Open in Editor")).truncate())
                    .clicked()
            }
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winshot_vision::{Line, Rect as PixelRect, Word};

    #[test]
    fn word_boxes_follow_character_selections_for_non_ascii_text() {
        let word = |start, text: &str| Word {
            text: text.into(),
            start,
            bounds: PixelRect::new(1, 1, 4, 4),
        };
        let scan = Scan {
            text: "猫\ncafé".into(),
            words: vec![word(0, "猫"), word(4, "café")],
            ..Default::default()
        };
        let preview = Preview::new(RgbaImage::new(16, 16), scan);
        assert_eq!(preview.word_ranges, [0..1, 2..6]);
    }

    #[test]
    fn translated_preview_round_trips_as_editable_annotations() {
        let image = RgbaImage::from_pixel(200, 64, image::Rgba([245, 240, 235, 255]));
        let scan = Scan {
            text: "hello".into(),
            lines: vec![Line {
                text: "hello".into(),
                words: vec![],
                bounds: PixelRect::new(10, 12, 104, 28),
            }],
            ..Default::default()
        };
        let scaled = annotations(&image, &scan, "bonjour", 2.).unwrap();
        assert_eq!(scaled[0].start, pt(4., 5.));
        assert_eq!(scaled[0].end, pt(58., 21.));
        assert_eq!(scaled[0].font_size, 10.4);
        let small = annotations(&image, &scan, "bonjour", 4.).unwrap();
        assert_eq!(small[0].font_size, 8.);
        let mut preview = Preview::new(image, scan);
        preview.translated = Some(render(&preview.image, &preview.scan, "bonjour").unwrap());
        let project = preview.project();
        let mut canvas = Canvas::new(project.image);
        canvas.load_annotations(project.annotations).unwrap();
        let annotation = canvas.annotations().next().unwrap();
        assert_eq!(annotation.tool, Tool::TranslateOverlay);
        assert_eq!(annotation.text.as_deref(), Some("bonjour"));
        assert_eq!(annotation.start, pt(9., 11.));
        assert_eq!(annotation.end, pt(115., 41.));
        assert_ne!(canvas.render(), *canvas.base());
    }
}
