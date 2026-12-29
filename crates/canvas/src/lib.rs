#![doc = include_str!("../README.md")]
// Pixels are plain slices of four bytes throughout.
#![allow(clippy::chunks_exact_to_as_chunks)]

mod clipboard;
mod codec;
mod color;
mod controls;
mod document;
mod draw;
mod effects;
mod emoji;
mod geom;
mod icons;
mod input;
mod measure;
mod model;
mod picture;
mod popovers;
mod raster;
mod rtf;
mod settings;
mod styling;
mod text;
mod text_edit;
mod toolbar;
mod view;
mod wheel;
mod widgets;

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Result, ensure};
use image::RgbaImage;
use serde_json::Value;
use tiny_skia::Transform;

pub use color::Color;
pub use emoji::emoji_image;
pub use geom::{Pt, Rect, pt};
pub use icons::paint_icon;
pub use input::guess;
pub use measure::{MeasureCalibration, MeasureUnit};
pub use model::*;
pub use popovers::popover as toolbar_popover;
pub use settings::{Config, Settings, Shortcuts, Theme, Translate};
pub use text::{font_families, release_thread_resources};
pub use toolbar::{BUTTON_SIZE, OPTIONS_HEIGHT, STRIP_HEIGHT};
pub use widgets::{Row as OptionsRow, Segment, strip_button};

use document::{Document, History, Restore};
use input::Gesture;
use popovers::Popovers;
use raster::Surface;
use text_edit::TextEdit;
use view::View;

/// Something the user did that the host app has to act on, or may want to.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasEvent {
    /// Find lines of text and pass them to [`Canvas::set_text_lines`]. Asked once per image.
    RecognizeText,
    /// The buttons that report [`CanvasEvent::Redact`] appeared: a good moment to load slow models.
    PrepareRedaction,
    /// Find these and pass them to [`Canvas::redact_all`].
    Redact(RedactKind),
    /// Let the user pick an image file and pass it to [`Canvas::set_stamp_image`].
    PickStampImage,
    /// The eyedropper put this color on the clipboard as `#RRGGBB`.
    ColorPicked(Color),
    /// A tool or style changed; [`Canvas::settings`] is worth saving.
    SettingsChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedactKind {
    AllText,
    /// Emails, card numbers, keys and the like.
    SensitiveText,
    Faces,
    People,
}

/// Work waiting for [`Canvas::set_text_lines`].
enum WaitingForText {
    /// A stroke to lay over its line of text.
    Marker(u64),
    Censor(Rect),
}

/// An image with editable annotations on it.
pub struct Canvas {
    doc: Document,
    history: History,
    /// An adjusted copy of the base that is shown and exported instead of it.
    display_base: Option<Picture>,
    /// Image pixels per canvas unit.
    scale: f64,
    /// Images made of the base and some annotations: for which revision, whether censored, and the image.
    composites: Vec<(u64, bool, Picture)>,

    /// Host options. Change them at any time.
    pub config: Config,
    settings: Settings,
    saved_settings: Settings,
    tool: Tool,
    /// The letter styles of the text tool.
    text_style: TextStyle,
    text_align: TextAlign,
    stamp: Option<Picture>,

    selection: Vec<u64>,
    gesture: Gesture,
    text_edit: Option<TextEdit>,
    input: input::InputState,
    text_lines: Option<Vec<Rect>>,
    waiting: Vec<WaitingForText>,
    events: Vec<CanvasEvent>,
    popovers: Popovers,
    toolbar: toolbar::ToolbarState,
    view: View,
}

impl Canvas {
    /// Opens an image whose pixels are canvas units.
    pub fn new(image: RgbaImage) -> Self {
        Self::with_scale(image, 1.0)
    }

    /// Opens an image with `scale` pixels per canvas unit.
    ///
    /// Pass the monitor's scale factor of the capture (1.5 at 150 %), so strokes and text have their usual size on
    /// that monitor and annotations saved by the C# app line up.
    pub fn with_scale(image: RgbaImage, scale: f64) -> Self {
        let settings = Settings::default();
        let mut canvas = Canvas {
            doc: Document {
                base: image.into(),
                before_invert: None,
                annotations: Vec::new(),
                calibration: None,
                revision: 0,
            },
            history: History::default(),
            display_base: None,
            scale: if scale.is_finite() && scale > 0.0 { scale } else { 1.0 },
            composites: Vec::new(),
            config: Config::default(),
            saved_settings: settings.clone(),
            tool: settings.tool,
            text_style: TextStyle::default(),
            text_align: TextAlign::Left,
            stamp: None,
            settings,
            selection: Vec::new(),
            gesture: Gesture::None,
            text_edit: None,
            input: Default::default(),
            text_lines: None,
            waiting: Vec::new(),
            events: Vec::new(),
            popovers: Popovers::default(),
            toolbar: Default::default(),
            view: View::default(),
        };
        canvas.reset_text_style();
        canvas
    }

    // Image

    /// The image as captured, without annotations or adjustments.
    pub fn base(&self) -> &RgbaImage {
        self.doc.base.image()
    }

    /// Image size in pixels.
    pub fn size(&self) -> [u32; 2] {
        [self.doc.base.width(), self.doc.base.height()]
    }

    /// Image pixels per canvas unit.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// The image area in canvas units.
    pub fn canvas_rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.doc.base.width() as f64 / self.scale, self.doc.base.height() as f64 / self.scale)
    }

    /// Replaces the image and keeps the annotations where they are. One undo step.
    pub fn replace_base(&mut self, image: RgbaImage) {
        self.commit_text();
        self.history.checkpoint(&mut self.doc);
        self.set_base(image.into());
        self.rebake_all();
    }

    /// Move or resize the capture selection on the same frozen desktop.
    /// Offsets are old origin minus new origin, in physical pixels. Like WPF
    /// this preserves the current tool, selection and editing history.
    pub fn reselect(&mut self, image: RgbaImage, dx: i32, dy: i32) {
        self.commit_text();
        self.cancel_gesture();
        self.input = Default::default();
        self.history.reselect(&mut self.doc, image.into(), pt(dx as f64, dy as f64) / self.scale);
        self.base_changed();
        self.reveal_censors();
    }

    /// Cuts the image to a pixel rectangle and moves the annotations along. One undo step.
    ///
    /// Annotations outside the new edges are kept, so undoing or growing the image brings them back.
    pub fn crop(&mut self, x: u32, y: u32, width: u32, height: u32) {
        let [w, h] = self.size();
        let (x, y) = (x.min(w), y.min(h));
        let (width, height) = (width.min(w - x), height.min(h - y));
        if width == 0 || height == 0 || [width, height] == [w, h] {
            return;
        }
        self.commit_text();
        self.history.checkpoint(&mut self.doc);
        let cropped = image::imageops::crop_imm(self.doc.base.image(), x, y, width, height).to_image();
        self.set_base(cropped.into());
        self.shift_all(pt(-(x as f64), -(y as f64)) / self.scale);
        self.reveal_censors();
    }

    pub fn flip_horizontal(&mut self) {
        let right = self.canvas_rect().w;
        self.flip(image::imageops::flip_horizontal(self.doc.base.image()), |p| pt(right - p.x, p.y));
    }

    pub fn flip_vertical(&mut self) {
        let bottom = self.canvas_rect().h;
        self.flip(image::imageops::flip_vertical(self.doc.base.image()), |p| pt(p.x, bottom - p.y));
    }

    /// Invert only source RGB channels as one undoable operation. Text,
    /// drawing colors, added pictures and the source alpha remain intact.
    pub fn invert_colors(&mut self) {
        self.commit_text();
        self.cancel_gesture();
        self.history.checkpoint(&mut self.doc);
        if let Some(original) = self.doc.before_invert.take() {
            self.doc.base = original;
        } else {
            let inverted = self.doc.base.inverted();
            self.doc.before_invert = Some(std::mem::replace(&mut self.doc.base, inverted));
        }
        self.base_changed();
        self.rebake_all();
    }

    /// Whether the current capture is showing its negative.
    pub fn is_inverted(&self) -> bool {
        self.doc.before_invert.is_some()
    }

    fn flip(&mut self, image: RgbaImage, map: impl Fn(Pt) -> Pt) {
        self.commit_text();
        self.history.checkpoint(&mut self.doc);
        self.set_base(image.into());
        for a in &mut self.doc.annotations {
            let a = Arc::make_mut(a);
            a.map_points(&map);
            a.rotation = -a.rotation;
        }
        self.rebake_all();
    }

    /// Shows and exports an adjusted copy of the image instead of the image itself, until called with `None`.
    ///
    /// For effects that stay editable. Censors and loupes work on the adjusted copy too. Not an undo step. Fails if
    /// the size differs from [`Canvas::size`]. Crop, flip, `replace_base` and undoing them drop the copy; compare
    /// [`Canvas::base_id`] to know when to make a new one.
    pub fn set_display_base(&mut self, image: Option<RgbaImage>) -> Result<()> {
        if let Some(image) = &image {
            ensure!([image.width(), image.height()] == self.size(), "the adjusted image has another size");
        }
        self.display_base = image.map(Into::into);
        self.composites.clear();
        // A WPF project includes its rendered censor pixels. Applying the
        // project's color adjustments on open must not replace that image.
        self.refresh_display_censors();
        Ok(())
    }

    /// Changes whenever [`Canvas::base`] is another image.
    pub fn base_id(&self) -> usize {
        self.doc.base.image().as_raw().as_ptr() as usize
    }

    /// Identity of the capture for a matching window bitmap. Unlike
    /// [`Canvas::base_id`], it remains stable when toggling Invert Colors.
    pub fn source_id(&self) -> usize {
        self.doc.before_invert.as_ref().unwrap_or(&self.doc.base).image().as_raw().as_ptr() as usize
    }

    fn set_base(&mut self, base: Picture) {
        self.doc.base = base;
        self.doc.before_invert = None;
        self.base_changed();
    }

    fn base_changed(&mut self) {
        self.display_base = None;
        self.composites.clear();
        self.text_lines = None;
        self.cancel_text_recognition();
    }

    /// Grows the image so every annotation is inside it. The new area is transparent. One undo step.
    pub fn expand_to_fit(&mut self) {
        let before = self.doc.clone();
        if self.grow() {
            self.history.push(before, &mut self.doc);
        }
    }

    /// Grows the image as part of the current undo step.
    fn grow(&mut self) -> bool {
        let movable = self.doc.annotations.iter().filter(|a| a.is_movable());
        let all = movable.fold(self.canvas_rect(), |r, a| r.union(a.bounds())).scaled(self.scale);
        // Forgives rounding, so an annotation exactly on the edge adds nothing.
        let up = |v: f64| (v - 1e-6).ceil().max(0.0) as u32;
        let (left, top) = (up(-all.x), up(-all.y));
        let (width, height) = (left + up(all.right()), top + up(all.bottom()));
        if [width, height] == self.size() || width as u64 * height as u64 > 256 * 1024 * 1024 {
            return false;
        }
        let mut image = RgbaImage::new(width, height);
        image::imageops::replace(&mut image, self.doc.base.image(), left as i64, top as i64);
        self.set_base(image.into());
        self.shift_all(pt(left as f64, top as f64) / self.scale);
        true
    }

    fn shift_all(&mut self, by: Pt) {
        for a in &mut self.doc.annotations {
            let a = Arc::make_mut(a);
            a.translate(by);
            a.loupe_source = a.loupe_source.map(|r| r.offset(by));
        }
    }

    /// What censors cover: the base with the added pictures.
    fn under(&mut self) -> Picture {
        self.composite(false)
    }

    /// What loupes magnify: the same with the censors on it, so a loupe never shows what a censor hides.
    fn magnified(&mut self) -> Picture {
        let needed = self.tool == Tool::Loupe || self.doc.annotations.iter().any(|a| a.tool == Tool::Loupe);
        self.composite(needed)
    }

    fn composite(&mut self, censored: bool) -> Picture {
        let shown = self.display_base.as_ref().unwrap_or(&self.doc.base).clone();
        let wanted = |a: &&Arc<Annotation>| a.is_image_layer || censored && a.tool.is_censor();
        if !self.doc.annotations.iter().any(|a| wanted(&a)) {
            return shown;
        }
        let revision = self.doc.revision;
        if let Some((_, _, made)) = self.composites.iter().find(|c| (c.0, c.1) == (revision, censored)) {
            return made.clone();
        }
        let parts: Vec<_> = self.doc.annotations.iter().filter(wanted).cloned().collect();
        let made: Picture = render(&shown, self.scale, &parts).into();
        self.composites.retain(|c| c.1 != censored);
        self.composites.push((revision, censored, made.clone()));
        made
    }

    // Annotations

    /// The annotations from bottom to top.
    pub fn annotations(&self) -> impl Iterator<Item = &Annotation> {
        self.doc.annotations.iter().map(|a| &**a)
    }

    /// Adds an annotation as one undo step and returns its id. Censors get their effect here.
    pub fn add(&mut self, annotation: Annotation) -> u64 {
        self.add_all(vec![annotation]);
        self.doc.annotations.last().map_or(0, |a| a.id)
    }

    /// Add an operation's results as one undo step, also after saving and reopening.
    pub fn add_all(&mut self, mut annotations: Vec<Annotation>) {
        if annotations.is_empty() {
            return;
        }
        Self::group_batch(&mut annotations);
        self.history.checkpoint(&mut self.doc);
        let layers = annotations.iter().any(|a| a.is_image_layer);
        let start = self.doc.annotations.len();
        self.doc.annotations.extend(annotations.into_iter().map(Arc::new));
        if layers { self.rebake_all() } else { self.bake_matching(start, |_| true) }
    }

    fn group_batch(annotations: &mut [Annotation]) {
        if annotations.len() > 1 {
            let group = windows_core::GUID::new().ok().map(|id| format!("{id:?}").to_ascii_lowercase());
            for annotation in annotations {
                annotation.group.clone_from(&group);
            }
        }
    }

    pub fn has_translation(&self) -> bool {
        self.annotations().any(|a| a.tool == Tool::TranslateOverlay)
    }

    /// Replace the translated lines as one edit. An empty list turns off
    /// translation without removing drawings made after it.
    pub fn set_translation(&mut self, mut overlays: Vec<Annotation>) {
        overlays.retain(|a| a.tool == Tool::TranslateOverlay);
        if overlays.is_empty() && !self.has_translation() {
            return;
        }
        self.commit_text();
        self.cancel_gesture();
        self.history.checkpoint(&mut self.doc);
        self.doc.annotations.retain(|a| a.tool != Tool::TranslateOverlay);
        self.selection.retain(|id| self.doc.get(*id).is_some());
        Self::group_batch(&mut overlays);
        self.doc.annotations.extend(overlays.into_iter().map(Arc::new));
    }

    /// Puts a picture in the middle of the image, selected and ready to be moved.
    ///
    /// It keeps its size when the image grows to fit ([`Config::grow_to_fit`]), and is scaled down to fit otherwise.
    pub fn add_image(&mut self, image: RgbaImage) {
        self.insert_image(image, false)
    }

    /// Paste a clipboard image into the current selection, keeping the current
    /// tool and fitting the image even in an expandable editor document.
    pub fn paste_image(&mut self, image: RgbaImage) {
        self.insert_image(image, true)
    }

    fn insert_image(&mut self, image: RgbaImage, from_clipboard: bool) {
        self.commit_text();
        let area = self.canvas_rect();
        let (mut w, mut h) = (image.width() as f64 / self.scale, image.height() as f64 / self.scale);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if from_clipboard || !self.config.grow_to_fit {
            let fit = (area.w / w).min(area.h / h).min(1.0);
            (w, h) = (w * fit, h * fit);
        }
        let half = pt(w, h) / 2.0;
        let mut a = Annotation::new(Tool::Stamp, area.center() - half, area.center() + half, Color::WHITE, 0.0);
        a.stamp = Some(image.into());
        a.is_image_layer = true;
        let id = self.add(a);
        if !from_clipboard {
            self.set_tool(Tool::Select);
        }
        self.select(&[id]);
        if !from_clipboard && self.config.grow_to_fit {
            self.grow();
        }
    }

    /// Censors a pixel rectangle in the current censor style. One undo step.
    pub fn redact(&mut self, x: u32, y: u32, w: u32, h: u32) {
        self.redact_all(&[[x as f32, y as f32, w as f32, h as f32]]);
    }

    /// Censors pixel rectangles (x, y, width, height) in the current censor style. One undo step for all of them.
    pub fn redact_all(&mut self, boxes: &[[f32; 4]]) {
        let area = self.canvas_rect();
        let list = boxes
            .iter()
            .filter_map(|[x, y, w, h]| {
                let r = Rect::new(*x as f64, *y as f64, w.max(0.0) as f64, h.max(0.0) as f64).scaled(1.0 / self.scale);
                r.intersect(area)
            })
            .map(|r| self.new_censor(r))
            .collect();
        self.add_all(list);
    }

    fn new_censor(&self, r: Rect) -> Annotation {
        let mut a = Annotation::new(Tool::Pixelate, r.min(), r.max(), self.settings.color, 0.0);
        a.censor_mode = self.settings.censor_mode;
        a
    }

    /// Applies censors again to what is under them now.
    fn rebake(&mut self, ids: &[u64]) {
        let many = (ids.len() > 4).then(|| ids.iter().copied().collect::<HashSet<_>>());
        self.bake_matching(0, |a| many.as_ref().map_or_else(|| ids.contains(&a.id), |set| set.contains(&a.id)));
    }

    fn bake_matching(&mut self, start: usize, include: impl Fn(&Annotation) -> bool) {
        let wanted = |a: &Annotation| a.tool.is_censor() && include(a);
        if !self.doc.annotations[start..].iter().any(|a| wanted(a)) {
            return;
        }
        let (under, scale) = (self.under(), self.scale);
        for layer in &mut self.doc.annotations[start..] {
            if wanted(layer) {
                let a = Arc::make_mut(layer);
                a.baked = effects::bake(a, &under, scale);
            }
        }
    }

    fn rebake_all(&mut self) {
        self.composites.clear();
        self.bake_matching(0, |_| true);
    }

    fn refresh_display_censors(&mut self) {
        self.bake_matching(0, |a| a.baked.as_ref().and_then(Picture::original_png).is_none());
    }

    /// Gives censors without finished pixels, such as ones from older files, their effect.
    fn reveal_censors(&mut self) {
        self.bake_matching(0, |a| a.baked.is_none());
    }

    /// Lines of text as pixel rectangles (x, y, width, height), answering [`CanvasEvent::RecognizeText`].
    ///
    /// The smart marker snaps to them, and the censor covers them when it is set to text only.
    pub fn set_text_lines(&mut self, lines: &[[f32; 4]]) {
        let to_canvas = |l: &[f32; 4]| {
            let [x, y, w, h] = l.map(f64::from);
            Rect::new(x, y, w.max(0.0), h.max(0.0)).scaled(1.0 / self.scale)
        };
        self.text_lines = Some(lines.iter().map(to_canvas).filter(|r| r.has_area()).collect());
        for waiting in std::mem::take(&mut self.waiting) {
            match waiting {
                WaitingForText::Marker(id) => {
                    if let Some(mut stroke) = self.doc.get(id).map(|a| (**a).clone()) {
                        self.snap_to_text(&mut stroke);
                        *self.doc.get_mut(id).expect("it was just found") = stroke;
                    }
                }
                WaitingForText::Censor(area) => self.censor_text_in(area),
            }
        }
    }

    /// A canceled or failed recognition must not suppress the next request or
    /// apply pending text-only censors after a later, unrelated gesture.
    pub fn cancel_text_recognition(&mut self) {
        self.input.asked_for_text = None;
        self.waiting.clear();
        self.events.retain(|event| *event != CanvasEvent::RecognizeText);
    }

    // History

    pub fn undo(&mut self) {
        self.step_history(true);
    }

    pub fn redo(&mut self) {
        self.step_history(false);
    }

    fn step_history(&mut self, back: bool) {
        if let Some(edit) = &mut self.text_edit {
            return if back { edit.undo() } else { edit.redo() };
        }
        self.cancel_gesture();
        let base = self.doc.base.clone();
        let display = self.display_base.is_some();
        let moved = if back { self.history.undo(&mut self.doc) } else { self.history.redo(&mut self.doc) };
        let Some(effect) = moved else { return };
        if self.doc.base != base {
            self.base_changed();
        }
        if effect == Restore::ImageLayerChanged {
            self.rebake_all();
        } else if display {
            self.refresh_display_censors();
        } else {
            // A snapshot from a previous selection may not have been visible
            // since its censor pixels were invalidated.
            self.reveal_censors();
        }
        self.selection = self.doc.by_ids(&self.selection).map(Annotation::id).collect();
        self.adopt_selected_text();
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo() || self.text_edit.is_some()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo() || self.text_edit.is_some()
    }

    /// Identifies the current state of the document, for "unsaved changes". Undoing back to a state restores it.
    pub fn revision(&self) -> u64 {
        self.doc.revision
    }

    // Export

    /// The image with everything on it, in the image's own resolution. Text still being typed is included.
    pub fn render(&self) -> RgbaImage {
        self.render_layers(true)
    }

    /// Render the same visible layers for OCR, including censors, without
    /// feeding the last translation back to the recognizer.
    pub fn render_without_translation(&self) -> RgbaImage {
        self.render_layers(false)
    }

    /// Composite editable marks on the unadjusted source. Apply the project's
    /// color controls to this result once, after compositing. A snapped window
    /// can supply its own same-sized pixels without changing the undo history.
    pub fn render_source(&self, replacement: Option<&RgbaImage>) -> RgbaImage {
        let base = self.source_picture(replacement);
        let mut layers = self.source_layers(&base);
        self.include_edited_text(&mut layers);
        render(&base, self.scale, &layers)
    }

    fn source_picture(&self, replacement: Option<&RgbaImage>) -> Picture {
        match replacement {
            Some(image) if image.dimensions() == self.base().dimensions() && !std::ptr::eq(image, self.base()) => {
                image.clone().into()
            }
            _ => self.doc.base.clone(),
        }
    }

    fn source_layers(&self, base: &Picture) -> Vec<Arc<Annotation>> {
        let mut layers = self.doc.annotations.clone();
        if self.display_base.is_none() && *base == self.doc.base {
            return layers;
        }
        // The working canvas can contain preview-colored masks. Rebuild just
        // those on the export source and preserve saved WPF masks byte-for-byte.
        let mut under = None;
        for layer in &mut layers {
            if layer.tool.is_censor() && layer.baked.as_ref().and_then(Picture::original_png).is_none() {
                let image = under.get_or_insert_with(|| {
                    let added: Vec<_> = self.doc.annotations.iter().filter(|a| a.is_image_layer).cloned().collect();
                    if added.is_empty() { base.clone() } else { render(base, self.scale, &added).into() }
                });
                if let Some(mask) = effects::bake(layer, image, self.scale) {
                    Arc::make_mut(layer).baked = Some(mask);
                }
            }
        }
        layers
    }

    fn render_layers(&self, include_translation: bool) -> RgbaImage {
        let mut list = self.doc.annotations.clone();
        if !include_translation {
            list.retain(|a| a.tool != Tool::TranslateOverlay);
        }
        self.include_edited_text(&mut list);
        render(self.shown_base(), self.scale, &list)
    }

    fn include_edited_text(&self, list: &mut Vec<Arc<Annotation>>) {
        if let Some((a, original)) = self.edited_text() {
            match original.and_then(|id| list.iter().position(|a| a.id == id)) {
                Some(i) => list[i] = Arc::new(a),
                None => list.push(Arc::new(a)),
            }
        }
    }

    /// The annotations as JSON in the C# app's format.
    pub fn annotations_json(&self) -> Result<Value> {
        self.annotations_json_for_source(None)
    }

    /// Serialize censor pixels from the same source as [Self::render_source].
    pub fn annotations_json_for_source(&self, replacement: Option<&RgbaImage>) -> Result<Value> {
        let fresh = self
            .doc
            .annotations
            .iter()
            .any(|a| a.tool.is_censor() && a.baked.as_ref().and_then(Picture::original_png).is_none());
        let export;
        let layers = if fresh && (self.display_base.is_some() || replacement.is_some()) {
            export = self.source_layers(&self.source_picture(replacement));
            &export
        } else {
            &self.doc.annotations
        };
        layers.iter().map(|a| codec::encode(a)).collect::<Result<Vec<_>>>().map(Value::Array)
    }

    /// Restore saved layers, retaining the last 500 grouped undo steps. The canvas is unchanged on an error.
    ///
    /// One unreadable annotation fails the whole list, because leaving out a censor would show what it hides.
    pub fn load_annotations(&mut self, value: Value) -> Result<()> {
        let annotations = codec::decode_all(&value, Arc::new)?;
        drop(value);
        self.cancel_gesture();
        self.text_edit = None;
        self.selection.clear();
        self.doc.calibration = annotations.iter().find_map(|a| a.calibration);
        self.doc.annotations = annotations;
        self.history.loaded(&mut self.doc);
        self.composites.clear();
        self.reveal_censors();
        Ok(())
    }

    // Tools and settings

    pub fn tool(&self) -> Tool {
        self.tool
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.toolbar.custom_options = false;
        self.toolbar.selection_move = false;
        self.commit_text();
        self.cancel_gesture();
        if tool != Tool::Measure {
            self.popovers.awaiting_reference = false;
            self.input.auto_measure = None;
        }
        self.tool = tool;
        if self.settings.remember_last_tool && !matches!(tool, Tool::Select | Tool::Loupe | Tool::Crop) {
            self.settings.tool = tool;
        }
        if tool == Tool::Stamp && self.stamp.is_none() {
            self.set_stamp_emoji(emoji::COMMON[0]);
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Applies saved settings. Also picks their tool, if [`Settings::remember_last_tool`] is on.
    pub fn set_settings(&mut self, settings: Settings) {
        let tool = if settings.remember_last_tool { settings.tool } else { Tool::Arrow };
        self.settings = settings;
        self.saved_settings = self.settings.clone();
        self.reset_text_style();
        self.set_tool(tool);
        self.saved_settings.tool = self.settings.tool;
    }

    /// The stamp tool places this picture from now on.
    pub fn set_stamp_image(&mut self, image: RgbaImage) {
        self.stamp = Some(image.into());
    }

    pub fn set_stamp_emoji(&mut self, emoji: &str) {
        self.stamp = Some(text::emoji_picture(emoji, 256));
    }

    /// What happened since the last call. Take them after every frame.
    pub fn take_events(&mut self) -> Vec<CanvasEvent> {
        if self.settings != self.saved_settings {
            self.saved_settings = self.settings.clone();
            // Redaction and other host actions in this frame use the new settings.
            self.events.insert(0, CanvasEvent::SettingsChanged);
        }
        std::mem::take(&mut self.events)
    }

    // Selection

    pub fn selection(&self) -> &[u64] {
        &self.selection
    }

    pub fn select(&mut self, ids: &[u64]) {
        let mut seen = HashSet::new();
        let ids = self.doc.by_ids(ids).map(Annotation::id).filter(|id| seen.insert(*id)).collect();
        self.set_selection(ids);
    }

    fn set_selection(&mut self, ids: Vec<u64>) {
        if ids != self.selection {
            self.history.stop_merging();
            self.selection = ids;
            self.adopt_selected_text();
        }
    }

    fn selected(&self) -> Option<&Arc<Annotation>> {
        match self.selection[..] {
            [id] => self.doc.get(id),
            _ => None,
        }
    }

    pub fn delete_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.history.checkpoint(&mut self.doc);
        let gone: HashSet<_> = self.selection.drain(..).collect();
        let layers = self.doc.annotations.iter().any(|a| a.is_image_layer && gone.contains(&a.id));
        self.doc.annotations.retain(|a| !gone.contains(&a.id));
        if layers {
            self.rebake_all();
        }
    }

    pub fn duplicate_selection(&mut self) {
        let copies = self.doc.by_ids(&self.selection).map(Annotation::duplicate).collect();
        self.insert_copies(copies);
    }

    /// The selected annotations as JSON, for a clipboard. `None` when nothing is selected.
    pub fn copy_selection(&self) -> Option<Value> {
        let list = self.doc.by_ids(&self.selection).map(codec::encode);
        list.collect::<Result<Vec<_>>>().ok().filter(|l| !l.is_empty()).map(Value::Array)
    }

    /// Adds annotations from [`Canvas::copy_selection`], a little offset and selected. One undo step.
    pub fn paste_annotations(&mut self, value: &Value) -> Result<()> {
        self.insert_copies(codec::decode_all(value, std::convert::identity)?);
        Ok(())
    }

    fn insert_copies(&mut self, mut copies: Vec<Annotation>) {
        // Both the decoder and duplicate_selection already assigned fresh IDs.
        for copy in &mut copies {
            copy.group = None;
            copy.translate(pt(10.0, 10.0));
        }
        let ids: Vec<u64> = copies.iter().map(|a| a.id).collect();
        self.add_all(copies);
        self.set_selection(ids);
    }

    fn color_for(&self, tool: Tool) -> Color {
        let solid = matches!(
            tool,
            Tool::Marker | Tool::Loupe | Tool::Measure | Tool::Pixelate | Tool::Blur | Tool::TranslateOverlay
        );
        if solid { self.settings.color } else { self.settings.color.with_alpha(self.settings.opacity) }
    }

    fn next_number(&self) -> i32 {
        let numbers = self.doc.annotations.iter().filter(|a| a.tool == Tool::Number).filter_map(|a| a.number);
        numbers.max().map_or(self.settings.number_start_at, |n| n.saturating_add(1))
    }

    fn translate(&self, text: &str) -> String {
        self.config.translate.as_ref().map_or_else(|| text.to_owned(), |t| t(text))
    }
}

fn render(base: &Picture, scale: f64, annotations: &[Arc<Annotation>]) -> RgbaImage {
    if annotations.is_empty() || base.width() == 0 || base.height() == 0 {
        return base.image().clone();
    }
    let pixmap = picture::premultiply(base.image().clone()).expect("the size was checked");
    let mut surface = Surface { pixmap, transform: Transform::from_scale(scale as f32, scale as f32) };
    // Loupes magnify the image with its added pictures and censors.
    let below = |a: &&Arc<Annotation>| a.is_image_layer || a.tool.is_censor();
    let loupes = annotations.iter().any(|a| a.tool == Tool::Loupe) && annotations.iter().any(|a| below(&a));
    let below: Vec<_> = annotations.iter().filter(below).cloned().collect();
    let under: Picture = if loupes { render(base, scale, &below).into() } else { base.clone() };
    let area = Rect::new(0.0, 0.0, base.width() as f64 / scale, base.height() as f64 / scale);
    let scene = draw::Scene { under: &under, scale };
    let list = annotations.iter().map(|a| &**a);
    draw::draw_all(&mut surface, &scene, list.clone(), area, list);
    picture::demultiply(surface.pixmap)
}
