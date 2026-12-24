use image::{Rgba, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{Beautify, RenderError, bound, preview::thumbnail};

/// Persisted numeric values must stay in this order for existing .winshot files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Preset {
    #[default]
    None,
    Noir,
    Mono,
    Sepia,
    Chrome,
    Fade,
    Instant,
    Vivid,
}

impl Preset {
    pub const ALL: [Self; 8] = [
        Self::None,
        Self::Noir,
        Self::Mono,
        Self::Sepia,
        Self::Chrome,
        Self::Fade,
        Self::Instant,
        Self::Vivid,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Noir => "Noir",
            Self::Mono => "Mono",
            Self::Sepia => "Sepia",
            Self::Chrome => "Chrome",
            Self::Fade => "Fade",
            Self::Instant => "Instant",
            Self::Vivid => "Vivid",
        }
    }

    /// Compact color target also showing how the preset treats highlights and shadows.
    pub fn swatch(self, size: u32) -> RgbaImage {
        let size = size.clamp(1, 2048);
        let mut sample = RgbaImage::from_fn(size, size, |x, y| {
            let x = (x as f32 + 0.5) / size as f32;
            let y = (y as f32 + 0.5) / size as f32;
            let t = 2.0 - x - y;
            let mut color = if t <= 1.0 {
                mix([0.2, 0.5, 0.9], [0.9, 0.6, 0.3], t)
            } else {
                mix([0.9, 0.6, 0.3], [0.3, 0.8, 0.5], t - 1.0)
            };
            let coverage = |d: f32| (0.5 + d * size as f32).clamp(0., 1.);
            let circle = coverage(0.175 - (x - 0.325).hypot(y - 0.525));
            let rect = coverage((x - 0.55).min(0.85 - x)) * coverage((y - 0.30).min(0.80 - y));
            color = mix(color, [1.0; 3], 0.8 * circle);
            color = mix(color, [0.2; 3], 0.6 * rect);
            let [r, g, b] = color.map(byte);
            Rgba([r, g, b, 255])
        });
        Effects {
            preset: self,
            ..Effects::default()
        }
        .adjust_in_place(&mut sample);
        sample
    }

    fn apply(self, [r, g, b]: Rgb) -> Rgb {
        match self {
            Self::None => [r, g, b],
            Self::Noir => {
                let mut y = 0.34 * r + 0.54 * g + 0.12 * b;
                y += 0.85 * y * (1.0 - y) * (2.0 * y - 1.0);
                [((y - 0.5) * 1.25 + 0.5).clamp(0.0, 1.0); 3]
            }
            Self::Mono => [luma(r, g, b); 3],
            Self::Sepia => [
                0.2 * r + 0.8 * (0.393 * r + 0.769 * g + 0.189 * b),
                0.2 * g + 0.8 * (0.349 * r + 0.686 * g + 0.168 * b),
                0.2 * b + 0.8 * (0.272 * r + 0.534 * g + 0.131 * b),
            ],
            Self::Chrome => {
                let [r, g, b] = controls([r, g, b], 0.0, 1.14, 1.27);
                [1.03 * r + 0.01, 1.01 * g, 1.03 * b - 0.012]
            }
            Self::Fade => {
                let [r, g, b] = controls([r, g, b], 0.025, 0.79, 0.72);
                [
                    r + 0.02 * (1.0 - r),
                    g + 0.02 * (1.0 - g),
                    b + 0.045 * (1.0 - b),
                ]
            }
            Self::Instant => {
                let [r, g, b] = controls([r, g, b], 0.017, 0.94, 0.83);
                [
                    1.01 * r + 0.055 * (1.0 - r),
                    0.99 * g + 0.035 * (1.0 - g),
                    0.9 * b + 0.065 * (1.0 - b),
                ]
            }
            Self::Vivid => controls([r, g, b], 0.0, 1.2, 1.5),
        }
    }
}

type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
}
fn luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
fn controls(rgb: Rgb, brightness: f32, contrast: f32, saturation: f32) -> Rgb {
    let [r, g, b] = rgb;
    let y = luma(r, g, b);
    rgb.map(|c| (y + (c - y) * saturation - 0.5) * contrast + 0.5 + brightness)
}
fn byte(value: f32) -> u8 {
    (value * 255.0 + 0.5) as u8
}

/// Non-destructive color adjustments and optional presentation frame.
/// Serde uses Winshot's original flat CaptureEditState object.
#[derive(Debug, Clone, PartialEq)]
pub struct Effects {
    pub preset: Preset,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub sharpness: f32,
    pub invert: bool,
    pub beautify: Option<Beautify>,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            preset: Preset::None,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            sharpness: 0.0,
            invert: false,
            beautify: None,
        }
    }
}

impl Effects {
    pub fn is_identity(&self) -> bool {
        self.beautify.is_none() && !self.has_adjustments()
    }

    pub fn has_adjustments(&self) -> bool {
        self.preset != Preset::None
            || self.brightness != 0.0
            || self.contrast != 1.0
            || self.saturation != 1.0
            || self.sharpness != 0.0
            || self.invert
    }

    pub fn normalized(&self) -> Self {
        Self {
            brightness: bound(self.brightness, -0.5, 0.5, 0.0),
            contrast: bound(self.contrast, 0.5, 2.0, 1.0),
            saturation: bound(self.saturation, 0.0, 2.0, 1.0),
            sharpness: bound(self.sharpness, 0.0, 2.0, 0.0),
            beautify: self.beautify.as_ref().map(Beautify::normalized),
            ..*self
        }
    }

    /// Return the original dimensions with only color effects and sharpening applied.
    pub fn adjust(&self, source: &RgbaImage) -> RgbaImage {
        let mut image = source.clone();
        self.adjust_in_place(&mut image);
        image
    }

    pub fn adjust_in_place(&self, image: &mut RgbaImage) {
        if !self.has_adjustments() || image.is_empty() {
            return;
        }
        let config = self.normalized();
        let manual = config.brightness != 0.0 || config.contrast != 1.0 || config.saturation != 1.0;
        if manual || config.preset != Preset::None || config.invert {
            image.as_mut().par_chunks_mut(16 * 1024).for_each(|pixels| {
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    if config.invert {
                        for c in &mut pixel[..3] {
                            *c = 255 - *c;
                        }
                    }
                    if manual || config.preset != Preset::None {
                        let mut rgb = config.preset.apply([
                            pixel[0] as f32 / 255.0,
                            pixel[1] as f32 / 255.0,
                            pixel[2] as f32 / 255.0,
                        ]);
                        // Vivid has its own fixed controls, including in older editable captures.
                        if config.preset != Preset::Vivid && manual {
                            rgb = controls(
                                rgb,
                                config.brightness,
                                config.contrast,
                                config.saturation,
                            );
                        }
                        pixel[..3].copy_from_slice(&rgb.map(byte));
                    }
                }
            });
        }
        if config.sharpness > 0.0 {
            sharpen(image, config.sharpness);
        }
    }

    pub fn render(&self, source: &RgbaImage) -> RgbaImage {
        self.render_with_background(source, None)
    }

    pub fn render_with_background(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
    ) -> RgbaImage {
        self.render_at_scale(source, background, 1.0)
    }

    /// All source pixels are kept. On excessive frame dimensions this returns the
    /// adjusted source without a frame. For file export prefer [Self::try_render_at_scale].
    pub fn render_at_scale(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        pixels_per_point: f32,
    ) -> RgbaImage {
        self.try_render_at_scale(source, background, pixels_per_point)
            .unwrap_or_else(|_| self.adjust(source))
    }

    /// Render a high-DPI capture without resampling. Frame geometry scales with DPI.
    pub fn try_render_at_scale(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        pixels_per_point: f32,
    ) -> Result<RgbaImage, RenderError> {
        let Some(frame) = &self.beautify else {
            return Ok(self.adjust(source));
        };
        let adjusted;
        let content = if self.has_adjustments() {
            adjusted = self.adjust(source);
            &adjusted
        } else {
            source
        };
        frame.render(content, background, pixels_per_point)
    }

    pub fn preview(&self, source: &RgbaImage, max_dimension: u32) -> RgbaImage {
        self.preview_with_background(source, None, max_dimension)
    }

    pub fn preview_with_background(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        max_dimension: u32,
    ) -> RgbaImage {
        self.preview_at_scale(source, background, max_dimension, 1.0)
    }

    /// Limit the *finished* image, including padding and title bar. Resample the
    /// source first so that interactive sliders do not process a full 4K frame.
    pub fn preview_at_scale(
        &self,
        source: &RgbaImage,
        background: Option<&RgbaImage>,
        max_dimension: u32,
        pixels_per_point: f32,
    ) -> RgbaImage {
        let px = bound(pixels_per_point, 0.0, 8.0, 1.0);
        let limit = max_dimension.max(1);
        let (w, h) = self
            .beautify
            .as_ref()
            .map(|b| b.dimensions(source.dimensions(), px))
            .unwrap_or_else(|| source.dimensions());
        if w.max(h) <= limit || source.is_empty() {
            return self.render_at_scale(source, background, px);
        }
        let factor = limit as f32 / w.max(h) as f32;
        let shrink = |n: u32| ((n as f32 * factor).round_ties_even() as u32).max(1);
        let mut scaled = crate::preview::resample(
            source,
            (shrink(source.width()), shrink(source.height())),
            [0., 0., source.width().into(), source.height().into()],
        );
        self.adjust_in_place(&mut scaled);
        if let Some(frame) = &self.beautify
            && let Ok(output) = frame.render(&scaled, background, factor * px)
        {
            let max = output.width().max(output.height());
            // Independent rounding of padding, title and contents may cost a pixel.
            if max > limit {
                let fit = |n: u32| ((n as f64 * limit as f64 / max as f64).round() as u32).max(1);
                return thumbnail(
                    output.as_raw(),
                    output.dimensions(),
                    (fit(output.width()), fit(output.height())),
                );
            }
            return output;
        }
        scaled
    }
}

// Match Winshot's alpha-weighted luminance unsharp mask. Keeping all four
// neighbours in the original luma plane makes parallel row writes independent.
fn sharpen(image: &mut RgbaImage, amount: f32) {
    let width = image.width() as usize;
    let luma: Vec<f32> = image
        .as_raw()
        .par_chunks_exact(4)
        .with_min_len(4096)
        .map(|p| luma(p[0] as f32, p[1] as f32, p[2] as f32) * p[3] as f32 / (255.0 * 255.0))
        .collect();
    image
        .as_mut()
        .par_chunks_exact_mut(width * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let start = y * width;
            let above = start.saturating_sub(width);
            let below = (start + width).min(luma.len() - width);
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let avg = (luma[above + x]
                    + luma[below + x]
                    + luma[start + x.saturating_sub(1)]
                    + luma[start + (x + 1).min(width - 1)])
                    * 0.25;
                let boost = amount * (luma[start + x] - avg);
                for channel in &mut p[..3] {
                    *channel = byte(*channel as f32 / 255.0 + boost);
                }
            }
        });
}
