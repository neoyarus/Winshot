use image::{GrayImage, Luma, Rgba, RgbaImage, imageops};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{STYLE_NAMES, bound, gradient};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum BeautifyMode {
    /// Include a 28-point title bar, except when capturing an existing window.
    #[default]
    Window,
    Rounded,
}

/// Distances are in logical points. Snapshot images themselves always use pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beautify {
    pub mode: BeautifyMode,
    pub style_index: usize,
    pub padding: f32,
    pub corner_radius: f32,
    pub shadow_radius: f32,
    /// Retained for project compatibility. Winshot paints the background to the canvas edges.
    pub bg_radius: f32,
    pub is_window_snap: bool,
    pub background_blur: f32,
    pub background_enabled: bool,
}

impl Default for Beautify {
    fn default() -> Self {
        Self {
            mode: BeautifyMode::Window,
            style_index: 0,
            padding: 48.0,
            corner_radius: 10.0,
            shadow_radius: 20.0,
            bg_radius: 8.0,
            is_window_snap: false,
            background_blur: 0.0,
            background_enabled: true,
        }
    }
}

/// The resulting frame would exceed the working memory budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderError;

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "The framed image is too large. Reduce the padding or image dimensions."
        )
    }
}
impl std::error::Error for RenderError {}

/// Paint the backdrop first, editable content second, then the edge patches.
/// The ordinary preview keeps the source separate. A full-size subpixel
/// preview includes the sampled source only in the backdrop.
pub struct FramePreview {
    pub backdrop: RgbaImage,
    /// Preview pixels occupied by the left and top insets. Opposite insets
    /// may differ by one pixel when the logical padding falls between pixels.
    pub content_origin: (u32, u32),
    pub corners: Vec<FrameCorner>,
}

pub struct FrameCorner {
    /// Left, top, width and height, in original screenshot pixels.
    pub rect: [u32; 4],
    pub image: RgbaImage,
}

impl Beautify {
    pub fn normalized(&self) -> Self {
        Self {
            style_index: self.style_index % STYLE_NAMES.len(),
            padding: bound(self.padding, 0.0, 1024.0, 48.0),
            corner_radius: bound(self.corner_radius, 0.0, 1024.0, 10.0),
            shadow_radius: bound(self.shadow_radius, 0.0, 100.0, 20.0),
            bg_radius: bound(self.bg_radius, 0.0, 1024.0, 8.0),
            background_blur: bound(self.background_blur, 0.0, 50.0, 0.0),
            ..*self
        }
    }

    fn title_height(&self) -> f32 {
        if self.mode == BeautifyMode::Window && !self.is_window_snap {
            28.0
        } else {
            0.0
        }
    }

    fn extent(&self, (w, h): (u32, u32), px: f32) -> (f64, f64) {
        let px = f64::from(bound(px, 0., 8., 1.));
        let pad = f64::from(bound(self.padding, 0., 1024., 48.));
        (
            f64::from(w) + 2. * pad * px,
            f64::from(h) + (2. * pad + f64::from(self.title_height())) * px,
        )
    }

    /// Upper-left corner of the screenshot within the finished frame, in pixels.
    pub fn content_origin(&self, pixels_per_point: f32) -> (u32, u32) {
        let (left, top) = self.content_offset(pixels_per_point);
        (left.round_ties_even() as u32, top.round_ties_even() as u32)
    }

    /// Unrounded physical inset of the source in the finished frame.
    /// Preserve half-pixel origins when aligning a scaled pin to the screen.
    pub fn content_offset(&self, pixels_per_point: f32) -> (f64, f64) {
        let px = bound(pixels_per_point, 0.0, 8.0, 1.0);
        let pad = f64::from(bound(self.padding, 0.0, 1024.0, 48.0));
        let px = f64::from(px);
        (pad * px, (pad + f64::from(self.title_height())) * px)
    }

    pub fn dimensions(&self, (w, h): (u32, u32), pixels_per_point: f32) -> (u32, u32) {
        // RenderTargetBitmap rounds the complete logical canvas once. Two
        // 12.5 px insets add 25 px, even when the left origin rounds to 12.
        let (w, h) = self.extent((w, h), pixels_per_point);
        (w.round_ties_even() as u32, h.round_ties_even() as u32)
    }

    pub fn fractional_origin(&self, pixels_per_point: f32) -> bool {
        let (left, top) = self.content_offset(pixels_per_point);
        left.fract() != 0. || top.fract() != 0.
    }

    pub fn render(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        pixels_per_point: f32,
    ) -> Result<RgbaImage, RenderError> {
        if source.is_empty() {
            return Ok(source.clone());
        }
        let config = self.normalized();
        let px = bound(pixels_per_point, 0.0, 8.0, 1.0);
        let body = Body::new(&config, source.dimensions(), px);
        let mut canvas = config.backdrop(&body, source, background, px)?;
        if !config.fractional_origin(px) {
            body.draw_image(&mut canvas, Some(source), px);
        } else {
            body.draw_fractional(&mut canvas, source, px, &config, None);
        }
        Ok(canvas)
    }

    /// Compose a full-resolution, fractionally offset base just once while
    /// continuing to draw vector marks interactively. Edge masks contain only
    /// background colors so they cannot reveal source pixels over a censor.
    pub fn preview_with_source(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        pixels_per_point: f32,
        stage: [u8; 3],
    ) -> Result<FramePreview, RenderError> {
        let config = self.normalized();
        let px = bound(pixels_per_point, 0., 8., 1.);
        let body = Body::new(&config, source.dimensions(), px);
        if source.is_empty()
            || body.canvas.0.max(body.canvas.1) > 4096
            || !config.fractional_origin(px)
        {
            return Err(RenderError);
        }
        let mut backdrop = config.backdrop(&body, source, background, px)?;
        let corners = body.draw_fractional(&mut backdrop, source, px, &config, Some(stage));
        Ok(FramePreview {
            backdrop,
            corners,
            content_origin: config.content_origin(px),
        })
    }

    /// Build a reusable underlay and corner masks for an editable image.
    /// `stage` is the opaque UI color seen through transparent areas. Keep
    /// the decoration within a 4–4096 pixel texture budget, even on scroll
    /// captures. Geometry and hit testing still use the export dimensions.
    pub fn preview_layers(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        pixels_per_point: f32,
        max_dimension: u32,
        stage: [u8; 3],
    ) -> Result<FramePreview, RenderError> {
        if source.is_empty() {
            return Err(RenderError);
        }
        let config = self.normalized();
        let px = bound(pixels_per_point, 0.0, 8.0, 1.0);
        let full = Body::new(&config, source.dimensions(), px);
        let limit = max_dimension.clamp(4, 4096);
        let (body, ratio) = full.reduced(limit);
        let px = px * ratio;
        let mut backdrop = config.backdrop(&body, source, background, px)?;
        let corners = full.corners(&body, &backdrop, stage, limit);
        body.draw_image(&mut backdrop, None, px);
        Ok(FramePreview {
            backdrop,
            content_origin: (body.pad, body.pad + body.title),
            corners,
        })
    }

    fn backdrop(
        &self,
        body: &Body,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        px: f32,
    ) -> Result<RgbaImage, RenderError> {
        let (w, h) = body.dimensions();
        // A long scrolling capture and a 1,024 point frame can otherwise grow
        // a small input into a multi-gigabyte canvas.
        if u64::from(w) * u64::from(h) > 128_000_000 {
            return Err(RenderError);
        }
        let mut canvas = if !self.background_enabled {
            RgbaImage::new(w, h)
        } else if let Some(custom) = background.filter(|image| !image.is_empty()) {
            cover(custom, w, h, self.background_blur)
        } else {
            gradient::background(self.style_index, w, h, 0)
        };
        if self.shadow_radius > 0.0 && px > 0.0 {
            body.draw_shadows(&mut canvas, source, self.shadow_radius, px)?;
        }
        if source.width() == body.w && source.height() == body.h - body.title {
            // The last row/column may cover only part of a pixel even though
            // the render target has rounded its dimensions up to a whole one.
            let (right, bottom) = self.extent(source.dimensions(), px);
            let coverage = |edge: f64, count: u32| (edge + 1. - f64::from(count)).clamp(0., 1.);
            let (x, y) = (coverage(right, w), coverage(bottom, h));
            if x < 1. {
                for row in 0..h {
                    let a = &mut canvas[(w - 1, row)][3];
                    *a = (f64::from(*a) * x).round() as u8;
                }
            }
            if y < 1. {
                for col in 0..w {
                    let a = &mut canvas[(col, h - 1)][3];
                    *a = (f64::from(*a) * y).round() as u8;
                }
            }
        }
        Ok(canvas)
    }
}

// Source-over in straight alpha, with a fast path for ordinary opaque screenshots.
fn over(dst: &mut [u8], src: &[u8], alpha: u8) {
    if alpha == 0 {
        return;
    }
    if alpha == 255 || dst[3] == 0 {
        dst[..3].copy_from_slice(&src[..3]);
        dst[3] = alpha;
        return;
    }
    let front = alpha as u32 * 255;
    let back = dst[3] as u32 * (255 - alpha as u32);
    let total = front + back;
    for i in 0..3 {
        dst[i] = ((src[i] as u32 * front + dst[i] as u32 * back + total / 2) / total) as u8;
    }
    dst[3] = ((total + 127) / 255) as u8;
}

fn cover(image: &RgbaImage, w: u32, h: u32, blur: f32) -> RgbaImage {
    let (iw, ih) = image.dimensions();
    let ratio = (w as f64 / iw as f64).max(h as f64 / ih as f64);
    let cw = (w as f64 / ratio).min(iw as f64);
    let ch = (h as f64 / ratio).min(ih as f64);
    let crop = [(iw as f64 - cw) / 2., (ih as f64 - ch) / 2., cw, ch];
    let resample = |source| crate::preview::resample(source, (w, h), crop);
    if blur <= 0. {
        return resample(image);
    }
    // WPF blurs the background before the centered crop so pixels just
    // beyond the frame contribute to its edge. Bound work for small previews.
    let reduced = ratio < 0.5;
    let mut input = if reduced {
        resample(image)
    } else {
        image.clone()
    };
    let sigma = if reduced { blur * ratio as f32 } else { blur };
    if sigma < 0.5 && reduced {
        return input;
    }
    let transparent = input.pixels().any(|p| p[3] != 255);
    if transparent {
        for p in input.pixels_mut() {
            let a = p[3] as u16;
            for c in &mut p.0[..3] {
                *c = ((*c as u16 * a + 127) / 255) as u8;
            }
        }
    }
    blur_background(&mut input, sigma);
    if transparent {
        for p in input.pixels_mut() {
            let a = p[3] as u16;
            for c in &mut p.0[..3] {
                *c = (*c as u16 * 255 + a / 2)
                    .checked_div(a)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
    }
    if reduced { input } else { resample(&input) }
}

fn blur_background(image: &mut RgbaImage, sigma: f32) {
    // Match image::fast_blur's odd box radii for existing Beautify projects.
    let variance = sigma.powi(2);
    let mut lower = (12.0 * variance / 3.0 + 1.0).sqrt().floor();
    if lower % 2.0 == 0.0 {
        lower -= 1.0;
    }
    let lower_passes =
        (0.75 * (lower + 3.0) - 3.0 * variance * (lower + 1.0).recip()).round() as usize;
    let radii = std::array::from_fn(|pass| {
        let size = if pass < lower_passes {
            lower
        } else {
            lower + 2.0
        };
        ((size as usize).saturating_sub(1) / 2) | 1
    });
    let width = image.width() as usize;
    crate::blur::box_blur_rgba(image.as_mut(), width, radii);
}

#[derive(Clone, Copy)]
struct Body {
    w: u32,
    h: u32,
    canvas: (u32, u32),
    title: u32,
    pad: u32,
    radius: f32,
}

impl Body {
    fn new(config: &Beautify, (w, h): (u32, u32), px: f32) -> Self {
        let canvas = config.dimensions((w, h), px);
        let (pad, top) = config.content_origin(px);
        let title = top - pad;
        let h = h.saturating_add(title);
        let radius = if config.is_window_snap {
            0.0
        } else {
            (config.corner_radius * px).min(w.min(h) as f32 * 0.5)
        };
        Self {
            w,
            h,
            canvas,
            title,
            pad,
            radius,
        }
    }

    fn dimensions(self) -> (u32, u32) {
        self.canvas
    }

    fn reduced(self, limit: u32) -> (Self, f32) {
        let (w, h) = self.dimensions();
        if w.max(h) <= limit {
            return (self, 1.0);
        }
        let ratio = limit as f32 / w.max(h) as f32;
        // Preserve every nonempty band even if it would round down to zero.
        let shrink = |n: u32| ((n as f32 * ratio).round() as u32).max(u32::from(n != 0));
        let pad = shrink(self.pad).min((limit - 2) / 2);
        let room = limit - pad * 2;
        let title = shrink(self.title).min(room - 1);
        let w = shrink(self.w).min(room);
        let h = shrink(self.h - self.title).min(room - title) + title;
        let radius = (self.radius * ratio).min(w.min(h) as f32 * 0.5);
        (
            Self {
                w,
                h,
                canvas: (w + 2 * pad, h + 2 * pad),
                title,
                pad,
                radius,
            },
            ratio,
        )
    }

    fn corners(
        &self,
        preview: &Body,
        backdrop: &RgbaImage,
        stage: [u8; 3],
        limit: u32,
    ) -> Vec<FrameCorner> {
        // Repaint only the clipped part of the live canvas. Sampling before
        // the window fill preserves the real shadow, even on a clear frame.
        let side = (self.radius.ceil() as u32).min(self.w.min(self.h) / 2);
        let mut patches = Vec::new();
        if side == 0 {
            return patches;
        }
        // Keep the mask sharp even when a long scrolling capture reduces the
        // backdrop to a narrow strip. Only the backdrop color is resampled.
        let size = side.min(512).min(limit);
        let sample = |v: u32, n: u32, m: u32| {
            ((2 * u64::from(v) + 1) * u64::from(m) / (2 * u64::from(n))) as u32
        };
        for y in [0, self.h - side] {
            let top = y.max(self.title);
            if top >= y + side {
                continue;
            }
            let height = y + side - top;
            for x in [0, self.w - side] {
                let image = RgbaImage::from_fn(size, height.min(size), |u, v| {
                    let a = x + sample(u, size, side);
                    let b = top + sample(v, height.min(size), height);
                    let coverage = round_coverage(a, b, self.w, self.h, self.radius);
                    if coverage == 1.0 {
                        return Rgba([0; 4]);
                    }
                    let i = sample(a, self.w, preview.w) + preview.pad;
                    let j = sample(
                        b - self.title,
                        self.h - self.title,
                        preview.h - preview.title,
                    ) + preview.pad
                        + preview.title;
                    let bg = backdrop[(i, j)].0;
                    let mut color = [stage[0], stage[1], stage[2], 255];
                    over(&mut color, &bg, bg[3]);
                    color[3] = ((1.0 - coverage) * 255.0 + 0.5) as u8;
                    Rgba(color)
                });
                patches.push(FrameCorner {
                    rect: [x, top - self.title, side, height],
                    image,
                });
            }
        }
        patches
    }

    /// WPF positions the unscaled screenshot at a subpixel origin. Interpolate
    /// only in this case, keeping the common integer-aligned path lossless.
    fn draw_fractional(
        &self,
        canvas: &mut RgbaImage,
        source: &RgbaImage,
        px: f32,
        config: &Beautify,
        stage: Option<[u8; 3]>,
    ) -> Vec<FrameCorner> {
        use crate::preview::{Linear, bilinear};
        let pad = f64::from(config.padding) * f64::from(px);
        let top = (f64::from(config.padding) + f64::from(config.title_height())) * f64::from(px);
        let snapped = config.is_window_snap;
        let (w, h) = (f64::from(source.width()), f64::from(source.height()));
        let title = top - pad;
        let radius = f64::from(self.radius);
        let stride = canvas.width() as usize * 4;
        let first = pad.floor() as usize;
        let end = ((pad + w).ceil() as usize).min(canvas.width() as usize);
        let edge = |v: f64, len: f64| (v.min(len - v) + 0.5).clamp(0., 1.);
        let draw_row = |row: usize, data: &mut [u8], mask: &mut [u8]| {
            let y = row as f64 + 0.5 - pad;
            let sy = Linear::at(y - title, source.height());
            let vertical = edge(y - title, h);
            for (i, p) in data[first * 4..end * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let x = (first + i) as f64 + 0.5 - pad;
                let horizontal = edge(x, w);
                let dx = radius - x.min(w - x);
                let dy = radius - y.min(title + h - y);
                let clip = if snapped {
                    1.
                } else if dx > 0. && dy > 0. {
                    (radius + 0.5 - dx.hypot(dy)).clamp(0., 1.)
                } else {
                    horizontal * edge(y, title + h)
                };
                if title > 0. && clip > 0. {
                    let rgb = if y < title {
                        title_color(x as f32 / px, y as f32 / px, px)
                    } else {
                        [separator(y - title, px); 3]
                    };
                    over(
                        p,
                        &rgb,
                        (255. * clip * horizontal * edge(y, title + h)).round() as u8,
                    );
                }
                let mut source_clip = clip;
                if let Some([r, g, b]) = stage
                    && clip < 1.
                    && !mask.is_empty()
                    && (self.pad as usize..self.pad as usize + source.width() as usize)
                        .contains(&(first + i))
                    && ((self.pad + self.title) as usize..(self.pad + self.h) as usize)
                        .contains(&row)
                {
                    let mut color = [r, g, b, 255];
                    over(&mut color, p, p[3]);
                    color[3] = ((1. - clip) * 255.).round() as u8;
                    let offset = (first + i) * 4;
                    mask[offset..offset + 4].copy_from_slice(&color);
                    source_clip = 1.;
                }
                if vertical > 0. && source_clip > 0. {
                    let src = bilinear(source, Linear::at(x, source.width()), sy);
                    over(
                        p,
                        &src,
                        (f64::from(src[3]) * source_clip * horizontal * vertical).round() as u8,
                    );
                }
            }
        };
        let (cw, ch) = canvas.dimensions();
        let rows = canvas
            .as_mut()
            .par_chunks_exact_mut(stride)
            .enumerate()
            .skip(first)
            .take((top + h).ceil() as usize - first)
            .with_min_len(8);
        if stage.is_none() || snapped {
            rows.for_each(|(row, line)| draw_row(row, line, &mut []));
            return Vec::new();
        }
        let mut mask = RgbaImage::new(cw, ch);
        rows.zip(mask.as_mut().par_chunks_exact_mut(stride).skip(first))
            .for_each(|((row, line), out)| draw_row(row, line, out));
        // Keep only the border in GPU memory. The middle rows have at most
        // one partially covered column on each side.
        let (w, h) = source.dimensions();
        let edge = self.radius.ceil() as u32 + 1;
        let top = edge.min(h);
        let bottom = edge.min(h - top);
        let middle = h - top - bottom;
        let mut patches = Vec::new();
        for [x, y, width, height] in [
            [0, 0, w, top],
            [0, h - bottom, w, bottom],
            [0, top, 1, middle],
            [w - 1, top, u32::from(w > 1), middle],
        ] {
            if width == 0 || height == 0 {
                continue;
            }
            let image = imageops::crop_imm(
                &mask,
                x + self.pad,
                y + self.pad + self.title,
                width,
                height,
            )
            .to_image();
            if image.pixels().any(|p| p[3] > 0) {
                patches.push(FrameCorner {
                    rect: [x, y, width, height],
                    image,
                });
            }
        }
        patches
    }

    fn draw_image(&self, canvas: &mut RgbaImage, source: Option<&RgbaImage>, px: f32) {
        if self.title == 0 && source.is_none() {
            return;
        }
        let stride = canvas.width() as usize * 4;
        let start = self.pad as usize;
        let end = start + self.w as usize;
        let window = self.title > 0;
        canvas
            .as_mut()
            .par_chunks_exact_mut(stride)
            .skip(start)
            .take(self.h as usize)
            .with_min_len(8)
            .enumerate()
            .for_each(|(y, row)| {
                let y = y as u32;
                let row = &mut row[start * 4..end * 4];
                let tint = separator(f64::from(y) + 0.5 - f64::from(self.title), px);
                let window_fill = [tint, tint, tint, 255];
                let source_row = if y < self.title {
                    &[][..]
                } else if let Some(source) = source {
                    let i = (y - self.title) as usize * row.len();
                    &source.as_raw()[i..i + row.len()]
                } else {
                    row.as_chunks_mut::<4>().0.fill(window_fill);
                    return;
                };
                for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let coverage = round_coverage(x as u32, y, self.w, self.h, self.radius);
                    if coverage == 0.0 {
                        continue;
                    }
                    if y < self.title {
                        let color = title_color((x as f32 + 0.5) / px, (y as f32 + 0.5) / px, px);
                        over(p, &color, (255.0 * coverage + 0.5) as u8);
                    } else {
                        let src = &source_row[x * 4..x * 4 + 4];
                        if window && src[3] != 255 {
                            let mut color = window_fill;
                            over(&mut color, src, src[3]);
                            over(p, &color, (255.0 * coverage + 0.5) as u8);
                        } else {
                            over(p, src, (src[3] as f32 * coverage + 0.5) as u8);
                        }
                    }
                }
            });
    }

    fn draw_shadows(
        &self,
        canvas: &mut RgbaImage,
        source: &RgbaImage,
        radius: f32,
        px: f32,
    ) -> Result<(), RenderError> {
        let opaque = self.title > 0
            || source
                .as_raw()
                .as_chunks::<4>()
                .0
                .par_iter()
                .with_min_len(8192)
                .all(|p| p[3] == 255);
        if self.pad == 0 && self.radius == 0.0 && opaque {
            return Ok(());
        }
        let [ambient, contact] = shadows(radius, px);
        // The drop shadow of an opaque window is invariant along each straight
        // edge. Keep one strip of the center and stretch it, even on 4K captures.
        let margin = ((ambient.sigma.max(contact.sigma) * 3.0).ceil() as u32 + 4)
            .min(self.pad + ambient.offset + 4);
        let limit = if opaque {
            2 * (self.radius.ceil() as u32 + margin + 1) + 1
        } else {
            u32::MAX
        };
        let w = self.w.min(limit);
        let h = self.h.min(limit);
        let mask_w = w + 2 * margin;
        let mask_h = h + 2 * margin;
        if u64::from(mask_w) * u64::from(mask_h) > 160_000_000 {
            return Err(RenderError);
        }
        // Skip source resampling when the subject casts a solid shadow,
        // including every ordinary desktop capture and every titled window.
        let reduced = (!opaque && source.dimensions() != (w, h))
            .then(|| crate::preview::thumbnail(source.as_raw(), source.dimensions(), (w, h)));
        let source = reduced.as_ref().unwrap_or(source);
        let mask = GrayImage::from_fn(mask_w, mask_h, |x, y| {
            let x = x.wrapping_sub(margin);
            let y = y.wrapping_sub(margin);
            if x >= w || y >= h {
                return Luma([0]);
            }
            let alpha = if opaque { 255 } else { source[(x, y)][3] };
            Luma([(alpha as f32 * round_coverage(x, y, w, h, self.radius) + 0.5) as u8])
        });
        let stride = canvas.width() as usize * 4;
        for shadow in [ambient, contact] {
            let blurred = imageops::fast_blur(&mask, shadow.sigma.max(0.01));
            let pad = self.pad as i64;
            let row_index = |y: usize| {
                let local = y as i64 - pad - shadow.offset as i64;
                stretch(local, self.h, h) + margin as i64
            };
            canvas
                .as_mut()
                .par_chunks_exact_mut(stride)
                .with_min_len(16)
                .enumerate()
                .for_each(|(y, row)| {
                    let sample_y = row_index(y);
                    if !(0..mask_h as i64).contains(&sample_y) {
                        return;
                    }
                    let i = sample_y as usize * mask_w as usize;
                    let samples = &blurred.as_raw()[i..i + mask_w as usize];
                    let mut paint = |start: usize, end: usize| {
                        for (x, p) in row[4 * start..4 * end]
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .enumerate()
                        {
                            let sample_x =
                                stretch((start + x) as i64 - pad, self.w, w) + margin as i64;
                            if let Some(&a) = samples.get(sample_x as usize) {
                                over(p, &[0, 0, 0], (a as f32 * shadow.opacity + 0.5) as u8);
                            }
                        }
                    };
                    let span = stride / 4;
                    if opaque && (pad..pad + self.h as i64).contains(&(y as i64)) {
                        let end = (self.pad + self.radius.ceil() as u32) as usize;
                        paint(0, end);
                        paint((span - end).max(end), span);
                    } else {
                        paint(0, span);
                    }
                });
        }
        Ok(())
    }
}

fn stretch(local: i64, full: u32, reduced: u32) -> i64 {
    let half = reduced as i64 / 2;
    if local < half {
        local
    } else {
        (local - (full - reduced) as i64).max(half)
    }
}

fn round_coverage(x: u32, y: u32, w: u32, h: u32, radius: f32) -> f32 {
    let dx = radius - (x.min(w - 1 - x) as f32 + 0.5);
    let dy = radius - (y.min(h - 1 - y) as f32 + 0.5);
    if dx <= 0.0 || dy <= 0.0 {
        1.0
    } else {
        (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)
    }
}

/// The separator is a half-point stroke behind the first row of image pixels.
fn separator(y: f64, px: f32) -> u8 {
    let opacity = (f64::from(px) * 0.5 + 0.5 - y).clamp(0., 1.);
    (247. - 38. * opacity).round() as u8
}

fn title_color(x: f32, y: f32, px: f32) -> [u8; 3] {
    let mut color = [240; 3];
    for (index, (fill, ring)) in [
        ([255, 97, 89], [217, 64, 56]),
        ([255, 191, 64], [217, 153, 38]),
        ([76, 204, 89], [51, 166, 64]),
    ]
    .into_iter()
    .enumerate()
    {
        let distance = (x - 14.0 - 20.0 * index as f32).hypot(y - 14.0);
        let blend = ((6.0 - distance) * px + 0.5).clamp(0.0, 1.0);
        let edge = ((0.25 - (distance - 5.5).abs()) * px + 0.5)
            .clamp(0.0, 1.0)
            .min(0.5 * px);
        for k in 0..3 {
            let base = color[k] as f32 * (1.0 - blend) + fill[k] as f32 * blend;
            color[k] = (base * (1.0 - edge) + ring[k] as f32 * edge + 0.5) as u8;
        }
    }
    color
}

struct Shadow {
    opacity: f32,
    offset: u32,
    sigma: f32,
}

fn shadows(radius: f32, px: f32) -> [Shadow; 2] {
    let t = (radius / 100.0).clamp(0.0, 1.0);
    [
        Shadow {
            opacity: 0.42 + t * 0.38,
            offset: ((4.0 + radius * 0.35).min(18.0) * px).round() as u32,
            sigma: radius * 0.5 * px,
        },
        Shadow {
            opacity: 0.20 + t * 0.30,
            offset: ((2.0 + radius * 0.12).min(10.0) * px).round() as u32,
            sigma: (4.0 + radius * 0.18).min(16.0) * 0.5 * px,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_uses_only_source_alpha_and_keeps_transparent_shadows() {
        let sample = |red, blue| {
            RgbaImage::from_fn(181, 123, |x, y| {
                let alpha = if x < 145 && y < 80 { 196 } else { 0 };
                Rgba([red, 0, blue, alpha])
            })
        };
        let red = sample(255, 0);
        let blue = sample(0, 255);
        let clear = RgbaImage::new(181, 123);
        for mode in [BeautifyMode::Rounded, BeautifyMode::Window] {
            let config = Beautify {
                mode,
                corner_radius: 48.,
                background_enabled: false,
                ..Default::default()
            };
            for limit in [64, 512] {
                let layers = |image| {
                    config
                        .preview_layers(image, None, 1.25, limit, [38; 3])
                        .unwrap()
                };
                let (a, b, empty) = (layers(&red), layers(&blue), layers(&clear));
                assert_eq!(a.backdrop, b.backdrop);
                assert_eq!(a.corners.len(), 4);
                for (left, right) in a.corners.iter().zip(&b.corners) {
                    assert_eq!(left.rect, right.rect);
                    assert_eq!(left.image, right.image);
                }
                if mode == BeautifyMode::Rounded {
                    assert!(a.backdrop.pixels().any(|p| p[3] != 0));
                    assert!(a.backdrop.pixels().all(|p| p.0[..3] == [0; 3]));
                    assert!(empty.backdrop.pixels().all(|p| p[3] == 0));
                } else {
                    assert_eq!(a.backdrop, empty.backdrop);
                }
            }
        }
    }

    #[test]
    fn preview_insets_survive_tiny_budgets_and_long_scrolls() {
        for (w, h) in [(1, 1), (127, 1), (2, 3), (17, 19), (61, 18_000)] {
            let source = RgbaImage::new(w, h);
            for limit in [4, 13, 101] {
                for mode in [BeautifyMode::Window, BeautifyMode::Rounded] {
                    let frame = Beautify {
                        mode,
                        padding: 1024.,
                        corner_radius: 16.,
                        background_enabled: false,
                        shadow_radius: 0.,
                        ..Default::default()
                    };
                    let preview = frame
                        .preview_layers(&source, None, 2., limit, [38; 3])
                        .unwrap();
                    let (width, height) = preview.backdrop.dimensions();
                    let (left, top) = preview.content_origin;
                    assert!(width <= limit && height <= limit);
                    assert!(left > 0 && left * 2 < width && top + left < height);
                    assert_eq!(top > left, mode == BeautifyMode::Window);
                    for corner in preview.corners {
                        let [x, y, cw, ch] = corner.rect;
                        assert!(x + cw <= w && y + ch <= h);
                        assert!(corner.image.width() <= limit && corner.image.height() <= limit);
                        assert!(!corner.image.is_empty());
                    }
                }
            }
        }
    }
    #[test]
    fn background_blur_matches_existing_radius_and_alpha_rounding() {
        for (w, h) in [(1, 127), (11, 399), (137, 91)] {
            let image = RgbaImage::from_fn(w, h, |x, y| {
                let a = (x * 177 + y * 63) as u8;
                Rgba([a / 5, a / 2, a, a])
            });
            for sigma in [0.1, 0.5, 1.75, 2.4, 5., 9.2, 30., 50.] {
                let mut actual = image.clone();
                blur_background(&mut actual, sigma);
                assert_eq!(
                    actual,
                    imageops::fast_blur(&image, sigma),
                    "{w}×{h}, sigma {sigma}"
                );
            }
        }
    }
}
