//! Draws one frame of the finished video. Preview and export share this code.

use crate::model::*;
use crate::raster::*;
use crate::scene::{Camera, CameraPath, Layout, Transform};
use crate::telemetry::{
    CameraTrack, Click, CursorImages, CursorTrack, Key, Label, Sprite, Telemetry, active_click,
    active_label, key_labels, press_scale,
};
use crate::text;
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The longest stretch of movement that motion blur smears into one frame.
const SHUTTER: f64 = 1.0 / 40.0;
const PIXELATE_BLOCK: f64 = 20.0;
const CENSOR_SIGMA: f64 = 30.0;

/// Differences between the editor's preview and the finished video.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub scale: f64,
    /// Shows the whole canvas while the user places something on it.
    pub still_camera: bool,
    /// Shows the bare, uncropped recording while the user picks a crop.
    pub uncropped: bool,
    /// The inline editor draws this title itself until the edit commits.
    pub hidden_text: Option<Id>,
}

impl Options {
    pub fn export(scale: f64) -> Self {
        Self {
            scale,
            still_camera: false,
            uncropped: false,
            hidden_text: None,
        }
    }
}

pub fn layout(project: &Project, content: (f64, f64), options: Options) -> Layout {
    if options.uncropped {
        Layout::new(content, Rect::UNIT, &FrameStyle::default(), options.scale)
    } else {
        Layout::new(content, project.crop, &project.look.frame, options.scale)
    }
}

struct Pointer {
    track: CursorTrack,
    shapes: CursorImages,
    clicks: Vec<Click>,
    keys: Vec<Key>,
    style: CursorStyle,
    /// The scale of the display that was recorded.
    display_scale: f64,
    /// The range over which the pointer glides back to where it began.
    home: Option<(f64, f64)>,
}

pub(crate) struct Cursor<'a> {
    pub area: Rect,
    pub spots: Vec<Point>,
    pub scale: f32,
    pub reach: f32,
    pub sin: f32,
    pub cos: f32,
    pub share: f32,
    pub appearance: CursorAppearance,
    pub sprite: Option<&'a Sprite>,
}

pub(crate) enum Picture<'a> {
    Cached(Arc<Image>),
    Webcam(&'a Image),
}

pub(crate) enum Overlay<'a> {
    Image {
        picture: Picture<'a>,
        from: Rect,
        to: Rect,
        opacity: f64,
        mirror: bool,
        radius: f64,
    },
    Cursor(Cursor<'a>),
    Ellipse {
        area: Rect,
        center: Point,
        radius: f32,
        half_line: Option<f32>,
        color: Pixel,
    },
    Spotlight {
        center: Point,
        inner: f32,
        outer: f32,
        strength: f32,
    },
    Round(Rect, f64, Pixel),
}

impl Overlay<'_> {
    fn paint(self, out: &mut Image) {
        match self {
            Self::Image {
                picture,
                from,
                to,
                opacity,
                mirror,
                radius,
            } => {
                let image = match &picture {
                    Picture::Cached(image) => image.as_ref(),
                    Picture::Webcam(image) => image,
                };
                out.draw(image, from, to, opacity, mirror, radius);
            }
            Self::Cursor(c) => out.paint(c.area, |x, y, under| {
                let mut sum = [0f32; 4];
                for p in &c.spots {
                    let (dx, dy) = (x - p.x as f32, y - p.y as f32);
                    if dx.abs().max(dy.abs()) > c.reach {
                        continue;
                    }
                    let (dx, dy) = (dx * c.cos - dy * c.sin, dx * c.sin + dy * c.cos);
                    let (dx, dy) = (dx / c.scale, dy / c.scale);
                    let color = match c.sprite {
                        Some(image) => image.sample(dx, dy),
                        None => pointer_color(c.appearance, dx, dy, c.scale),
                    };
                    (0..4).for_each(|k| sum[k] += color[k] * c.share);
                }
                if sum[3] > 0.0 {
                    over(sum, under)
                } else {
                    under
                }
            }),
            Self::Ellipse {
                area,
                center,
                radius,
                half_line,
                color,
            } => {
                out.fill(area, color, |x, y| {
                    let d = (x - center.x as f32).hypot(y - center.y as f32) - radius;
                    half_line.map_or(d, |line| d.abs() - line)
                });
            }
            Self::Spotlight {
                center,
                inner,
                outer,
                strength,
            } => {
                out.paint(out.bounds(), |x, y, under| {
                    let d = (((x - center.x as f32).hypot(y - center.y as f32) - inner)
                        / (outer - inner))
                        .clamp(0.0, 1.0);
                    let [r, g, b, a] = scaled(under, 1.0 - d * strength);
                    [r, g, b, a.max(under[3])]
                });
            }
            Self::Round(r, radius, color) => out.fill_round(r, radius, color),
        }
    }
}

pub(crate) struct Composition {
    pub crop: [f32; 2],
    pub ratio: [f32; 2],
    pub border: bool,
    pub line: f32,
    pub steps: Vec<[f32; 4]>,
    pub passthrough: bool,
}

pub(crate) struct Mask {
    pub area: Rect,
    pub opacity: f32,
    pub style: CensorStyle,
    pub sigma: f64,
    pub block: f32,
}

impl Pointer {
    fn position(&self, time: f64) -> Option<Point> {
        let p = self.track.position(time)?;
        let Some((start, end)) = self.home else {
            return Some(p);
        };
        let glide = ((end - start) / 3.0).min(0.9);
        let from = end - glide;
        if time <= from || glide <= 0.0 {
            return Some(p);
        }
        let home = self.track.position(start)?;
        let w = crate::scene::smootherstep((time - from) / glide);
        Some(Point::new(
            p.x + (home.x - p.x) * w,
            p.y + (home.y - p.y) * w,
        ))
    }

    fn opacity(&self, time: f64) -> f64 {
        let mut alpha: f64 = 1.0;
        if self.style.hide_when_idle {
            alpha = self.track.idle_opacity(time, self.style.idle_delay);
        }
        if self.style.hide_while_typing {
            alpha = alpha.min(self.track.typing_opacity(time, &self.keys));
        }
        alpha
    }
}

/// Everything needed to draw any frame, prepared once per edit.
pub struct Scene {
    pub layout: Layout,
    frame: FrameStyle,
    background_image: Option<PathBuf>,
    camera: CameraPath,
    camera_blur: f64,
    pointer: Option<Pointer>,
    keystrokes: Vec<Label>,
    keystroke_style: KeystrokeStyle,
    captions: Vec<Caption>,
    caption_style: CaptionStyle,
    webcam: CameraStyle,
    placement: Option<CameraTrack>,
    camera_offset: f64,
    censors: Vec<Censor>,
    texts: Vec<Text>,
}

/// Artwork and text that stay the same from frame to frame.
#[derive(Default)]
pub struct Cache {
    art: Option<(String, Arc<Image>)>,
    picture: Option<(PathBuf, Option<Arc<Image>>)>,
    sprites: HashMap<String, Arc<Image>>,
}

impl Cache {
    fn sprite(&mut self, key: String, make: impl FnOnce() -> Image) -> Arc<Image> {
        if self.sprites.len() >= 256 && !self.sprites.contains_key(&key) {
            self.sprites.clear();
        }
        self.sprites
            .entry(key)
            .or_insert_with(|| Arc::new(make()))
            .clone()
    }

    fn picture(&mut self, path: &Path) -> Option<Arc<Image>> {
        if self
            .picture
            .as_ref()
            .is_none_or(|(cached, _)| cached != path)
        {
            self.picture = Some((path.into(), load_picture(path, 4096).map(Arc::new)));
        }
        self.picture.as_ref().and_then(|(_, image)| image.clone())
    }
}

/// Decodes a background picture and shrinks it to at most `max` pixels on its longer side.
pub fn load_picture(path: &Path, max: u32) -> Option<Image> {
    // Use the same bounded, orientation-aware decoder as the screenshot
    // editor, including the installed Windows codec for HEIC.
    let mut picture = image::DynamicImage::ImageRgba8(winshot_storage::load_image(path).ok()?);
    if picture.width().max(picture.height()) > max {
        picture = picture.thumbnail(max, max);
    }
    let picture = picture.into_rgba8();
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let mut px = picture.into_raw();
    for p in px.chunks_exact_mut(4).filter(|p| p[3] < 255) {
        let a = p[3] as u32;
        (0..3).for_each(|i| p[i] = (p[i] as u32 * a / 255) as u8);
    }
    Some(Image { w, h, px })
}

impl Scene {
    /// `directory` holds the images the user imported into this project.
    pub fn new(
        project: &Project,
        telemetry: &Telemetry,
        content: (f64, f64),
        options: Options,
        directory: &Path,
    ) -> Self {
        let look = &project.look;
        let layout = layout(project, content, options);
        let track = CursorTrack::new(telemetry, look.cursor.smoothing);
        let has_pointer = telemetry.has_pointer();
        let camera = if options.still_camera || options.uncropped {
            CameraPath::default()
        } else {
            CameraPath::new(
                &project.zooms,
                &layout,
                has_pointer.then_some(&track),
                &look.zoom,
            )
        };
        let pointer =
            (has_pointer && !telemetry.cursor_in_video && look.cursor.show && !options.uncropped)
                .then(|| Pointer {
                    track,
                    shapes: telemetry.cursor_shapes.clone(),
                    clicks: if telemetry.clicks_in_video {
                        vec![]
                    } else {
                        telemetry.clicks.clone()
                    },
                    keys: telemetry.keys.clone(),
                    style: look.cursor.clone(),
                    display_scale: telemetry.scale,
                    home: look
                        .cursor
                        .loop_to_start
                        .then_some((project.trim_start, project.trim_end)),
                });
        let mut captions = project.captions.clone();
        captions.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        let background = &look.frame.background;
        let background_image = match (background.kind, &background.image_name) {
            (BackgroundKind::Wallpaper, Some(name)) if Path::new(name).is_absolute() => {
                Some(name.into())
            }
            // Only a plain file name: a project file must not reach outside its directory.
            (BackgroundKind::Image, Some(name))
                if Path::new(name).file_name() == Some(name.as_ref()) =>
            {
                Some(directory.join(name))
            }
            _ => None,
        };
        let overlays = !options.uncropped;
        Self {
            layout,
            frame: if options.uncropped {
                FrameStyle::default()
            } else {
                look.frame.clone()
            },
            background_image,
            camera,
            camera_blur: look.zoom.motion_blur,
            pointer,
            keystrokes: if overlays && look.keystrokes.show && !telemetry.shortcuts_in_video {
                key_labels(&telemetry.keys, look.keystrokes.shortcuts_only)
            } else {
                vec![]
            },
            keystroke_style: look.keystrokes.clone(),
            captions: if overlays && look.captions.show {
                captions
            } else {
                vec![]
            },
            caption_style: look.captions.clone(),
            webcam: CameraStyle {
                show: look.camera.show && overlays,
                mirror: look.camera.mirror ^ telemetry.camera_mirror_baked(project),
                ..look.camera.clone()
            },
            placement: telemetry.camera_track(project).cloned(),
            camera_offset: project.camera_offset,
            censors: project.censors.clone(),
            texts: if overlays {
                project
                    .texts
                    .iter()
                    .filter(|t| Some(t.id) != options.hidden_text)
                    .cloned()
                    .collect()
            } else {
                vec![]
            },
        }
    }

    /// `content` is the recording's frame at `time`, at any resolution.
    pub fn render(
        &self,
        cache: &mut Cache,
        content: &Image,
        webcam: Option<&Image>,
        time: f64,
    ) -> Image {
        let art = self.artwork(cache);
        let content = self.censored(content, time);
        let camera = self.camera(time);
        let mut out = self.compose(&art, &content, camera, time);
        self.overlays(cache, webcam, camera, time, &mut |overlay| {
            overlay.paint(&mut out);
            Ok::<_, std::convert::Infallible>(())
        })
        .unwrap();
        out
    }

    pub(crate) fn camera(&self, time: f64) -> Camera {
        self.camera.state(time)
    }

    pub(crate) fn overlays<E>(
        &self,
        cache: &mut Cache,
        webcam: Option<&Image>,
        camera: Camera,
        time: f64,
        draw: &mut impl FnMut(Overlay<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let zoom = camera.transform(&self.layout);
        for text in &self.texts {
            let opacity = fade_opacity(
                time,
                text.start_time,
                text.end_time,
                text.fade_in,
                text.fade_out,
            );
            if opacity > 0.001 {
                let image = self.text_image(cache, text);
                draw(Overlay::Image {
                    from: image.bounds(),
                    picture: Picture::Cached(image),
                    to: zoom.rect(self.layout.canvas_rect(text.rect)),
                    opacity,
                    mirror: false,
                    radius: 0.0,
                })?;
            }
        }
        if let Some(pointer) = &self.pointer {
            self.draw_click(pointer, camera, time, draw)?;
            if let Some(cursor) = self.cursor(pointer, camera, time) {
                draw(Overlay::Cursor(cursor))?;
            }
        }
        if let Some(webcam) = webcam.filter(|_| self.webcam.show && time >= self.camera_offset) {
            self.draw_webcam(webcam, camera.zoom, time - self.camera_offset, draw)?;
        }
        let mut taken = 0.0;
        if let Some(caption) = self
            .captions
            .iter()
            .rev()
            .find(|c| c.start_time <= time && time < c.end_time)
        {
            let opacity =
                ((time - caption.start_time).min(caption.end_time - time) / 0.12).min(1.0);
            let image = self.label_image(cache, &caption.text, true);
            if self.caption_style.position == self.keystroke_style.position {
                taken = image.h as f64 + self.layout.short_side() * 0.015;
            }
            draw(self.label(image, self.caption_style.position, opacity, 0.0))?;
        }
        if let Some((label, opacity)) = active_label(time, &self.keystrokes) {
            let image = self.label_image(cache, &label.text, false);
            draw(self.label(image, self.keystroke_style.position, opacity, taken))?;
        }
        Ok(())
    }

    /// The background with the recording's shadow on it.
    pub(crate) fn artwork(&self, cache: &mut Cache) -> Arc<Image> {
        let (w, h) = (self.layout.width as usize, self.layout.height as usize);
        let key = format!(
            "{w}x{h} {:?} {:?} {:?}",
            self.layout.video, self.frame, self.background_image
        );
        if let Some((cached, image)) = &cache.art
            && *cached == key
        {
            return image.clone();
        }
        let mut art = Image::new(w, h);
        let area = art.bounds();
        let background = &self.frame.background;
        if !self.layout.background {
            art.fill_round(area, 0.0, premultiplied(Rgba::BLACK, 1.0));
        } else if let Some(picture) = self
            .background_image
            .as_ref()
            .and_then(|path| cache.picture(path))
        {
            art.fill_round(area, 0.0, premultiplied(Rgba::BLACK, 1.0));
            let from = aspect_fill(picture.w as f64, picture.h as f64, area);
            // Shrinking a large picture with single samples would alias, so blur it to the output's detail.
            let ratio = from.w / area.w;
            if ratio > 1.5 {
                let soft = Blurred::new(&picture, picture.bounds(), ratio * 0.4);
                let (ox, oy, k) = (from.x as f32, from.y as f32, ratio as f32);
                art.paint(area, |x, y, under| {
                    over(soft.sample(ox + x * k, oy + y * k), under)
                });
            } else {
                art.draw(&picture, from, area, 1.0, false, 0.0);
            }
        } else if background.kind == BackgroundKind::Color {
            art.fill_round(
                area,
                0.0,
                premultiplied(
                    Rgba {
                        a: 1.0,
                        ..background.color
                    },
                    1.0,
                ),
            );
        } else {
            let id = if background.kind == BackgroundKind::Gradient {
                &background.gradient_id
            } else {
                "linear-0"
            };
            gradient(&mut art, id);
        }
        let short = self.layout.short_side();
        let blur = background.blur * short * 0.045;
        if self.layout.background && blur > 0.3 {
            let soft = Blurred::new(&art, area, blur);
            art.paint(area, |x, y, _| soft.sample(x, y));
        }
        if self.frame.enabled && self.frame.shadow > 0.001 {
            let (strength, unit) = (self.frame.shadow, short / 1080.0);
            let mut shape = Image::new(w, h);
            shape.fill_round(
                self.layout.video,
                self.layout.radius,
                premultiplied(Rgba::BLACK, 1.0),
            );
            for (sigma, offset, opacity) in [
                (
                    18.0 + 70.0 * strength,
                    4.0 + 18.0 * strength,
                    0.28 + 0.4 * strength,
                ),
                (6.0 + 8.0 * strength, 3.0, 0.18 + 0.2 * strength),
            ] {
                let soft = Blurred::new(&shape, area, sigma * unit);
                let (offset, opacity) = ((offset * unit) as f32, opacity as f32);
                art.paint(area, |x, y, under| {
                    over(scaled(soft.sample(x, y - offset), opacity), under)
                });
            }
        }
        let art = Arc::new(art);
        cache.art = Some((key, art.clone()));
        art
    }

    pub(crate) fn masks(&self, w: usize, h: usize, time: f64) -> impl Iterator<Item = Mask> {
        let (w, h) = (w as f64, h as f64);
        // Block and blur sizes are in recording pixels, so the preview matches the export.
        let scale = w / self.layout.content.0;
        self.censors.iter().filter_map(move |censor| {
            let opacity = fade_opacity(
                time,
                censor.start_time,
                censor.end_time,
                censor.fade_in,
                censor.fade_out,
            ) as f32;
            if opacity <= 0.001 {
                return None;
            }
            let r = censor.rect;
            let (x0, y0) = ((r.x * w).floor(), (r.y * h).floor());
            let area = Rect::new(
                x0,
                y0,
                (r.right() * w).ceil() - x0,
                (r.bottom() * h).ceil() - y0,
            );
            let block = (PIXELATE_BLOCK * scale).max(2.0) as f32;
            let sigma = match censor.style {
                CensorStyle::Solid => 0.0,
                CensorStyle::Blur => CENSOR_SIGMA * scale,
                CensorStyle::Pixelate => block as f64 * 0.5,
            };
            Some(Mask {
                area,
                opacity,
                style: censor.style,
                sigma,
                block,
            })
        })
    }

    fn censored<'a>(&self, content: &'a Image, time: f64) -> Cow<'a, Image> {
        let mut content = Cow::Borrowed(content);
        for Mask {
            area,
            opacity,
            style,
            sigma,
            block,
        } in self.masks(content.w, content.h, time)
        {
            let (ox, oy) = (area.x as f32, area.y as f32);
            match style {
                CensorStyle::Solid => {
                    let black = premultiplied(Rgba::BLACK, opacity as f64);
                    content
                        .to_mut()
                        .paint(area, |_, _, under| over(black, under));
                }
                CensorStyle::Blur => {
                    let soft = Blurred::new(&content, area, sigma);
                    content.to_mut().paint(area, |x, y, under| {
                        mix(under, soft.sample(x - ox, y - oy), opacity)
                    });
                }
                CensorStyle::Pixelate => {
                    // Averaging a block keeps less of the original than picking one of its pixels.
                    let soft = Blurred::new(&content, area, sigma);
                    content.to_mut().paint(area, |x, y, under| {
                        let centre = |v: f32| ((v / block).floor() + 0.5) * block;
                        mix(under, soft.sample(centre(x - ox), centre(y - oy)), opacity)
                    });
                }
            }
        }
        content
    }

    /// The transforms to average for a frame, one unless the camera moves fast enough to blur.
    fn blur_transforms(&self, camera: Camera, time: f64) -> Vec<Transform> {
        let now = camera.transform(&self.layout);
        let shutter = SHUTTER * self.camera_blur;
        let at = |t: f64| self.camera.state(t).transform(&self.layout);
        let before = at(time - shutter);
        let moved = |x: f64, y: f64| {
            let (a, b) = (now.point(Point::new(x, y)), before.point(Point::new(x, y)));
            (a.x - b.x).hypot(a.y - b.y)
        };
        let distance = moved(0.0, 0.0).max(moved(self.layout.width, self.layout.height));
        if shutter <= 0.0 || distance < 1.5 {
            return vec![now];
        }
        let samples = ((distance / 3.0) as usize).clamp(3, 10);
        (0..samples)
            .map(|i| at(time - shutter * (1.0 - i as f64 / (samples - 1) as f64)))
            .collect()
    }

    pub(crate) fn composition(&self, content: &Image, camera: Camera, time: f64) -> Composition {
        let l = &self.layout;
        let transforms = self.blur_transforms(camera, time);
        let passthrough = l.crop == Rect::UNIT
            && !l.background
            && (content.w, content.h) == (l.width as usize, l.height as usize)
            && transforms == [Camera::IDENTITY.transform(l)];
        let (cw, ch) = (content.w as f64, content.h as f64);
        let (kx, ky) = (
            (l.crop.w * cw / l.video.w) as f32,
            (l.crop.h * ch / l.video.h) as f32,
        );
        let (cx, cy) = ((l.crop.x * cw) as f32, (l.crop.y * ch) as f32);
        let line = (l.short_side() / 1080.0 * 1.5).max(1.0) as f32;
        let border = self.frame.enabled && self.frame.border;
        let steps: Vec<_> = transforms
            .iter()
            .map(|t| {
                let scale = t.scale as f32;
                let offset = if kx.max(ky) / scale > 1.25 {
                    0.25 / scale
                } else {
                    0.0
                };
                [scale, t.dx as f32, t.dy as f32, offset]
            })
            .collect();
        Composition {
            crop: [cx, cy],
            ratio: [kx, ky],
            border,
            line,
            steps,
            passthrough,
        }
    }

    fn compose(&self, art: &Image, content: &Image, camera: Camera, time: f64) -> Image {
        let l = &self.layout;
        let (w, h) = (l.width as usize, l.height as usize);
        let Composition {
            crop: [cx, cy],
            ratio: [kx, ky],
            border,
            line,
            steps,
            passthrough,
        } = self.composition(content, camera, time);
        if passthrough {
            return content.clone();
        }
        let inside = round_rect(l.video, l.radius);
        let (vx, vy) = (l.video.x as f32, l.video.y as f32);
        let sample = |x: f32, y: f32| content.sample(cx + (x - vx) * kx, cy + (y - vy) * ky);
        let shade = |x: f32, y: f32, scale: f32, offset: f32| -> Pixel {
            let d = if l.background {
                inside(x, y) * scale
            } else {
                -1e6
            };
            let c = coverage(d);
            let mut video = [0f32; 4];
            if c > 0.0 {
                // Four taps when shrinking the recording keeps fine detail from shimmering.
                video = if offset > 0.0 {
                    let a = sample(x - offset, y - offset);
                    let b = sample(x + offset, y - offset);
                    let c = sample(x - offset, y + offset);
                    let d = sample(x + offset, y + offset);
                    std::array::from_fn(|i| (a[i] + b[i] + c[i] + d[i]) * 0.25)
                } else {
                    sample(x, y)
                };
                if border {
                    let edge = coverage((d + line * scale / 2.0).abs() - line * scale / 2.0);
                    video = mix(video, [255.0; 4], edge * 0.22);
                }
            }
            if c >= 1.0 {
                video
            } else {
                mix(art.sample(x, y), video, c)
            }
        };
        let share = 1.0 / steps.len() as f32;
        let mut out = Image::new(w, h);
        out.px
            .par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(row, line)| {
                let y = row as f32 + 0.5;
                for (column, px) in line.chunks_exact_mut(4).enumerate() {
                    let x = column as f32 + 0.5;
                    let mut sum = [0f32; 4];
                    for &[scale, dx, dy, offset] in &steps {
                        let p = shade((x - dx) / scale, (y - dy) / scale, scale, offset);
                        (0..4).for_each(|k| sum[k] += p[k] * share);
                    }
                    sum[3] = 255.0;
                    store(px, sum);
                }
            });
        out
    }

    fn output_point(&self, p: Point, camera: Camera) -> Point {
        camera
            .transform(&self.layout)
            .point(self.layout.canvas_point(p))
    }

    fn pointer_scale(&self, pointer: &Pointer, camera: Camera) -> f64 {
        pointer.display_scale * self.layout.content_scale() * camera.zoom * pointer.style.size
    }

    fn cursor<'a>(&self, pointer: &'a Pointer, camera: Camera, time: f64) -> Option<Cursor<'a>> {
        let opacity = pointer.opacity(time) as f32;
        let position = pointer.position(time).filter(|_| opacity > 0.01)?;
        let mut scale = self.pointer_scale(pointer, camera);
        if pointer.style.press_bounce {
            scale *= press_scale(time, &pointer.clicks);
        }
        let shutter = SHUTTER * pointer.style.motion_blur;
        let now = self.output_point(position, camera);
        let at = |t: f64| {
            pointer
                .position(t)
                .map(|p| self.output_point(p, self.camera.state(t)))
        };
        let distance = at(time - shutter).map_or(0.0, |p| (p.x - now.x).hypot(p.y - now.y));
        let mut spots = vec![now];
        if shutter > 0.0 && distance > 4.0 * (scale / 2.0).max(1.0) {
            let samples = ((distance / 6.0) as usize).clamp(3, 12);
            spots = (0..samples)
                .filter_map(|i| at(time - shutter * (1.0 - i as f64 / (samples - 1) as f64)))
                .collect();
        }
        let aspect = self.layout.content.0 / self.layout.content.1;
        let (sin, cos) = (pointer.track.sway(time, pointer.style.sway, aspect) as f32).sin_cos();
        let appearance = pointer.style.appearance;
        let shape = pointer
            .shapes
            .at(time)
            .filter(|_| appearance == CursorAppearance::System);
        let reach = shape.map_or(25.0, |s| s.radius()) * scale;
        let (x0, x1) = spots
            .iter()
            .fold((f64::MAX, f64::MIN), |b, p| (b.0.min(p.x), b.1.max(p.x)));
        let (y0, y1) = spots
            .iter()
            .fold((f64::MAX, f64::MIN), |b, p| (b.0.min(p.y), b.1.max(p.y)));
        let area = grown(Rect::new(x0, y0, x1 - x0, y1 - y0), reach);
        let (scale, share) = (scale as f32, opacity / spots.len() as f32);
        Some(Cursor {
            area,
            spots,
            scale,
            reach: reach as f32,
            sin,
            cos,
            share,
            appearance,
            sprite: shape,
        })
    }

    fn draw_click<E>(
        &self,
        pointer: &Pointer,
        camera: Camera,
        time: f64,
        draw: &mut impl FnMut(Overlay<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let style = &pointer.style;
        let Some((click, progress)) = active_click(time, &pointer.clicks) else {
            return Ok(());
        };
        let Some(position) = pointer.position(click.time) else {
            return Ok(());
        };
        let o = self.output_point(position, camera);
        let scale = self.pointer_scale(pointer, camera);
        let eased = 1.0 - (1.0 - progress).powi(3);
        let mut ellipse = |radius: f64, line: Option<f64>, opacity: f64| {
            let reach = radius + line.unwrap_or(0.0);
            let area = grown(Rect::new(o.x, o.y, 0.0, 0.0), reach);
            draw(Overlay::Ellipse {
                area,
                center: o,
                radius: radius as f32,
                half_line: line.map(|l| l as f32 / 2.0),
                color: premultiplied(style.click_color, opacity),
            })
        };
        match style.click_effect {
            ClickEffect::None => {}
            ClickEffect::Ripple => {
                let diameter = (14.0 + 46.0 * eased) * scale;
                let opacity = (1.0 - progress).powf(1.6) * 0.85;
                let thickness = diameter * 10.0 / 256.0;
                let radius = diameter / 2.0 - thickness;
                ellipse(radius, None, opacity * 0.32)?;
                ellipse(radius, Some(thickness), opacity * 0.95)?;
            }
            ClickEffect::Ring => {
                let diameter = (52.0 - 30.0 * eased) * scale;
                let thickness = diameter * 16.0 / 256.0;
                let opacity = (progress * std::f64::consts::PI).sin() * 0.95;
                ellipse(diameter / 2.0 - thickness, Some(thickness), opacity)?;
            }
            ClickEffect::Spotlight => {
                let strength =
                    ((progress * 1.3).min(1.0) * std::f64::consts::PI).sin() as f32 * 0.42;
                let (inner, outer) = ((60.0 * scale) as f32, (114.0 * scale) as f32);
                if strength > 0.005 {
                    draw(Overlay::Spotlight {
                        center: o,
                        inner,
                        outer,
                        strength,
                    })?;
                }
            }
        }
        Ok(())
    }

    fn draw_webcam<E>(
        &self,
        image: &Image,
        zoom: f64,
        time: f64,
        draw: &mut impl FnMut(Overlay<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let style = &self.webcam;
        let r = self
            .layout
            .camera_rect(style, zoom, self.placement.as_ref(), time);
        if r.w <= 1.0 || r.h <= 1.0 {
            return Ok(());
        }
        let short = self.layout.short_side();
        let radius = r.w.min(r.h)
            * if style.shape == CameraShape::Circle {
                0.5
            } else {
                0.16
            };
        if style.shadow {
            let (spread, drop) = (short * 0.012, short * 0.006);
            for i in (1..=6).rev() {
                let grow = spread * i as f64 / 6.0;
                let shadow = Rect { y: r.y + drop, ..r };
                draw(Overlay::Round(
                    grown(shadow, grow),
                    radius + grow,
                    premultiplied(Rgba::BLACK, 0.09),
                ))?;
            }
        }
        let rim = (short * 0.002).max(1.0);
        draw(Overlay::Round(
            grown(r, rim),
            radius + rim,
            premultiplied(Rgba::WHITE, 0.35),
        ))?;
        let from = aspect_fill(image.w as f64, image.h as f64, r);
        draw(Overlay::Image {
            picture: Picture::Webcam(image),
            from,
            to: r,
            opacity: 1.0,
            mirror: style.mirror,
            radius,
        })
    }

    fn text_image(&self, cache: &mut Cache, t: &Text) -> Arc<Image> {
        let r = self.layout.canvas_rect(t.rect);
        let clamp = |v: f64| (v.round() as usize).clamp(2, 8192);
        let (width, height) = (clamp(r.w), clamp(r.h));
        // Font sizes are for a 1080 pixel tall recording, whatever the crop.
        let scale = self.layout.video.h / self.layout.crop.h / 1080.0;
        let size = (t.font_size * scale).clamp(4.0, (height as f64 * 0.78).max(4.0));
        let look = Text {
            id: Id::nil(),
            start_time: 0.0,
            end_time: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            ..t.clone()
        };
        cache.sprite(format!("{width}x{height} {scale} {look:?}"), || {
            text::text_box(&text::TextBox {
                text: &t.text,
                width,
                height,
                font: text::Font {
                    family: &t.font_family,
                    weight: if t.bold { 700 } else { 400 },
                    italic: t.italic,
                    size,
                },
                align: t.alignment,
                color: t.text_color,
                background: match t.bg_style {
                    TextBackground::None => None,
                    TextBackground::Solid => Some((t.bg_color, 0.0)),
                    TextBackground::Rounded => Some((
                        t.bg_color,
                        (width.min(height) as f64 * 0.25).min(height as f64 * 0.3),
                    )),
                },
                outline: t.outline_enabled.then_some(text::Outline {
                    width: t.outline_width * scale,
                    color: t.outline_color,
                }),
            })
        })
    }

    fn label_image(&self, cache: &mut Cache, value: &str, caption: bool) -> Arc<Image> {
        let unit = self.layout.short_side() / 1080.0;
        let boxed = !caption || self.caption_style.background;
        let light = !caption && self.keystroke_style.light_appearance;
        let size = unit
            * if caption {
                self.caption_style.font_size
            } else {
                34.0 * self.keystroke_style.size
            };
        let padding = if caption {
            (size * 0.44, size * 0.2)
        } else {
            (size * 0.65, size * 0.36)
        };
        let max_width = self.layout.width * 0.86 - padding.0 * 2.0;
        cache.sprite(
            format!("{caption} {boxed} {light} {size} {max_width} {value}"),
            || {
                text::label(&text::Label {
                    text: value,
                    size,
                    max_width,
                    padding,
                    radius: size * if caption { 0.2 } else { 0.42 },
                    color: if light {
                        Rgba::new(0.08, 0.08, 0.08, 1.0)
                    } else {
                        Rgba::WHITE
                    },
                    background: boxed.then_some(if light {
                        Rgba::new(1.0, 1.0, 1.0, 0.92)
                    } else {
                        Rgba::new(0.08, 0.08, 0.09, 0.82)
                    }),
                    outline: (!boxed).then_some(text::Outline {
                        width: (size * 0.07).max(0.75),
                        color: Rgba::BLACK,
                    }),
                })
            },
        )
    }

    /// `taken` is the height another label already uses at the same place.
    fn label(
        &self,
        image: Arc<Image>,
        position: Position,
        opacity: f64,
        taken: f64,
    ) -> Overlay<'static> {
        let margin = self.layout.short_side() * 0.05;
        let anchor = position.anchor();
        let (w, h) = (image.w as f64, image.h as f64);
        let x = (margin + (self.layout.width - w - 2.0 * margin) * anchor.x).round();
        let taken = if anchor.y > 0.0 { -taken } else { taken };
        let y = (margin + (self.layout.height - h - 2.0 * margin) * anchor.y + taken).round();
        Overlay::Image {
            from: image.bounds(),
            picture: Picture::Cached(image),
            to: Rect::new(x, y, w, h),
            opacity,
            mirror: false,
            radius: 0.0,
        }
    }
}

const ARROW: [[f32; 2]; 7] = [
    [0.0, 0.0],
    [0.0, 17.0],
    [4.0, 13.2],
    [6.9, 19.8],
    [9.6, 18.6],
    [6.8, 12.2],
    [12.4, 12.2],
];

/// The pointer's color at an offset from its hot spot. `scale` is output pixels per unit.
fn pointer_color(appearance: CursorAppearance, x: f32, y: f32, scale: f32) -> Pixel {
    let white = [255.0; 4];
    match appearance {
        CursorAppearance::System => {
            let d = polygon(&ARROW, x, y) * scale;
            let outline = coverage(d - 0.9 * scale);
            if outline <= 0.0 {
                return [0.0; 4];
            }
            over(
                scaled(white, coverage(d + 0.1 * scale)),
                [0.0, 0.0, 0.0, 255.0 * outline],
            )
        }
        CursorAppearance::Dot => {
            let d = x.hypot(y);
            let dark = scaled(
                [20.0, 20.0, 20.0, 255.0],
                0.92 * coverage((d - 5.0) * scale),
            );
            over(dark, scaled(white, coverage((d - 7.0) * scale)))
        }
        CursorAppearance::Ring => scaled(white, coverage(((x.hypot(y) - 5.7).abs() - 1.3) * scale)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize, color: [u8; 3]) -> Image {
        Image {
            w,
            h,
            px: (0..w * h)
                .flat_map(|_| [color[0], color[1], color[2], 255])
                .collect(),
        }
    }

    fn at(image: &Image, x: usize, y: usize) -> [u8; 3] {
        let i = (y * image.w + x) * 4;
        [image.px[i], image.px[i + 1], image.px[i + 2]]
    }

    fn scene(project: &Project, telemetry: &Telemetry) -> Scene {
        Scene::new(
            project,
            telemetry,
            (320.0, 180.0),
            Options::export(1.0),
            Path::new(""),
        )
    }

    fn render(project: &Project, telemetry: &Telemetry, content: &Image, time: f64) -> Image {
        scene(project, telemetry).render(&mut Cache::default(), content, None, time)
    }

    #[test]
    fn halving_the_canvas_averages_all_four_source_pixels() {
        let mut input = flat(32, 24, [0; 3]);
        for (i, pixel) in input.px.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % 2) as u8, (i / 32 % 2) as u8);
            pixel[..3].copy_from_slice(&[64 * x, 128 * y, 64 * x * y]);
        }
        let scene = Scene::new(
            &Project::new(1.0, Look::default()),
            &Telemetry::default(),
            (32.0, 24.0),
            Options::export(0.5),
            Path::new(""),
        );
        let output = scene.render(&mut Cache::default(), &input, None, 0.0);
        assert_eq!(output, flat(16, 12, [32, 64, 16]));
    }

    #[test]
    fn camera_mirror_matches_for_wpf_baked_and_replacement_pixels() {
        let raw = Telemetry::parse(br#"{"camera":"camera.mp4"}"#, 320., 180.).unwrap();
        let baked = Telemetry::parse(br#"{"camera":"Screen.camera.mp4"}"#, 320., 180.).unwrap();
        let mut project = Project::new(5., Look::default());
        project.look.camera.position = Position::Center;
        project.look.camera.size = 0.5;
        let red = [255, 0, 0];
        let blue = [0, 0, 255];
        let draw = |project: &Project, telemetry: &Telemetry, left, right: [u8; 3]| {
            let mut camera = flat(32, 32, left);
            for row in camera.px.chunks_exact_mut(32 * 4) {
                for pixel in row[16 * 4..].chunks_exact_mut(4) {
                    pixel[..3].copy_from_slice(&right);
                }
            }
            let mut image = flat(320, 180, [0; 3]);
            scene(project, telemetry)
                .draw_webcam(&camera, 1., 0., &mut |overlay| {
                    overlay.paint(&mut image);
                    Ok::<_, std::convert::Infallible>(())
                })
                .unwrap();
            [at(&image, 140, 90), at(&image, 180, 90)]
        };
        for mirror in [true, false] {
            project.look.camera.mirror = mirror;
            let expected = if mirror { [blue, red] } else { [red, blue] };
            assert_eq!(draw(&project, &raw, red, blue), expected);
            assert_eq!(draw(&project, &baked, blue, red), expected);
            project.camera_path = Some("import.mp4".into());
            assert_eq!(draw(&project, &baked, red, blue), expected);
            project.camera_path = None;
        }
    }

    #[test]
    fn studio_uses_recorded_cursor_pixels_only_for_the_system_appearance() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use image::ImageEncoder;
        let mut png = vec![];
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &[17, 240, 23, 255].repeat(64),
                8,
                8,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        let mut json = serde_json::json!({
            "cursor":[{"ms":0,"x":160,"y":90}],
            "scale":2,
            "cursor_shapes":{
                "images":[{"png":STANDARD.encode(png),"hotspot":[6,2]},{"png":"bad","hotspot":[0,0]}],
                "events":[{"ms":0,"id":1},{"ms":1000,"id":2}]
            }
        });
        let parse = |json: &serde_json::Value| {
            Telemetry::parse(&serde_json::to_vec(json).unwrap(), 320., 180.).unwrap()
        };
        let content = flat(320, 180, [0; 3]);
        let mut project = Project::new(5., Look::default());
        project.look.cursor.size = 1.;
        let telemetry = parse(&json);
        let frame = render(&project, &telemetry, &content, 0.5);
        // Both edges follow the physical 8px cursor regardless of the 2x scale.
        assert_eq!(at(&frame, 154, 88), [17, 240, 23]);
        assert_eq!(at(&frame, 161, 95), [17, 240, 23]);
        assert_eq!(at(&frame, 153, 88), [0; 3]);
        assert_eq!(at(&frame, 162, 95), [0; 3]);
        let arrow = render(&project, &telemetry, &content, 1.25);
        assert_ne!(arrow, frame);
        json["cursor_shapes"] = serde_json::Value::Null;
        assert_eq!(render(&project, &parse(&json), &content, 0.5), arrow);
        project.look.cursor.appearance = CursorAppearance::Ring;
        assert_eq!(
            render(&project, &telemetry, &content, 0.5),
            render(&project, &parse(&json), &content, 0.5)
        );
    }

    #[test]
    fn camera_placement_follows_the_same_clip_time_in_preview_and_encoded_export() {
        use crate::document::testing::Fixture;
        use crate::export::{Job, Settings};
        use crate::media::{Frames, Media};
        use crate::source::{Quality, Renderer};

        let fixture = Fixture::recorded_camera();
        let mut doc = fixture.open();
        assert!(doc.project.look.camera.follows_recording);
        doc.project.trim_start = 0.25;
        doc.project.camera_offset = 0.125;
        doc.project.cuts.push(Cut {
            start_time: 0.4,
            end_time: 0.65,
            ..Default::default()
        });
        doc.project.freezes.push(Freeze {
            at_time: 1.,
            hold_duration: 0.4,
            ..Default::default()
        });
        let project = Arc::new(doc.project.clone());
        let mut preview = Renderer::new(
            doc.source.clone(),
            project.clone(),
            Options::export(0.5),
            Quality::Preview,
        );
        let path = Job::start(
            doc.source.clone(),
            project,
            Settings::default(),
            fixture.root.join("export.mp4"),
            crate::export::Publication::New,
            || {},
        )
        .wait()
        .unwrap();
        let media = Media::open(&path).unwrap();
        assert_eq!(media.audio_streams, 0);
        let mut output = Frames::new(media, 160, 90, 1 << 20);
        let positions = [(0.2, 0.25), (0.5, 0.5), (0.8, 0.75)];
        let blue = |image: &Image, index: usize| {
            let (x, y) = positions[index];
            let rgb = at(
                image,
                (image.w as f64 * x) as usize,
                (image.h as f64 * y) as usize,
            );
            rgb[2] > 180 && rgb[0] < 60
        };
        assert!(
            !blue(&preview.render(0.05).unwrap(), 0),
            "before the camera starts"
        );
        // Trimming and cutting advance the recording clock by 0.5 s.
        // The freeze holds it at 1 s for 0.4 s, halfway through the move.
        for (out_time, recording_time, selected) in [(0., 0.25, 0), (0.7, 1., 1), (1.1, 1.2, 2)] {
            let live = preview.render(recording_time).unwrap();
            let saved = output.at(out_time).unwrap();
            for index in 0..3 {
                assert_eq!(
                    blue(&live, index),
                    index == selected,
                    "preview {recording_time}, point {index}"
                );
                assert_eq!(
                    blue(&saved, index),
                    index == selected,
                    "export {out_time}, point {index}"
                );
            }
        }
        // A replacement video gets its own manual placement. Changing back
        // to the recorded camera restores its movement.
        doc.project.camera_path = Some(fixture.root.join("camera.mp4"));
        preview.update(Arc::new(doc.project.clone()), Options::export(0.5));
        assert!(!blue(&preview.render(1.2).unwrap(), 2));
        doc.project.camera_path = None;
        preview.update(
            Arc::new(doc.project.clone()),
            Options {
                uncropped: true,
                ..Options::export(0.5)
            },
        );
        assert!(!blue(&preview.render(1.2).unwrap(), 2));
        preview.update(Arc::new(doc.project.clone()), Options::export(0.5));
        assert!(blue(&preview.render(1.2).unwrap(), 2));
    }

    #[test]
    fn an_unedited_recording_passes_through_untouched() {
        let content = flat(320, 180, [10, 200, 30]);
        assert_eq!(
            render(
                &Project::new(5.0, Look::default()),
                &Telemetry::default(),
                &content,
                1.0
            ),
            content
        );
    }

    #[test]
    fn a_solid_censor_leaves_nothing_of_the_original() {
        let mut project = Project::new(5.0, Look::default());
        project.censors.push(Censor {
            end_time: 2.0,
            style: CensorStyle::Solid,
            rect: Rect::new(0.25, 0.25, 0.5, 0.5),
            ..Default::default()
        });
        let content = flat(320, 180, [255, 255, 255]);
        let out = render(&project, &Telemetry::default(), &content, 0.0);
        assert_eq!(
            at(&out, 160, 90),
            [0, 0, 0],
            "covered from its very first frame"
        );
        assert_eq!(at(&out, 80, 45), [0, 0, 0]);
        assert_eq!(at(&out, 10, 10), [255, 255, 255]);
        assert_eq!(
            at(
                &render(&project, &Telemetry::default(), &content, 2.0),
                160,
                90
            ),
            [255, 255, 255]
        );
    }

    #[test]
    fn blur_and_pixelate_flatten_detail() {
        let mut content = flat(320, 180, [0, 0, 0]);
        for (i, p) in content.px.chunks_exact_mut(4).enumerate() {
            if (i % 320 + i / 320) % 2 == 0 {
                p[..3].fill(255);
            }
        }
        for style in [CensorStyle::Blur, CensorStyle::Pixelate] {
            let mut project = Project::new(5.0, Look::default());
            project.censors.push(Censor {
                end_time: 5.0,
                style,
                ..Default::default()
            });
            let out = render(&project, &Telemetry::default(), &content, 1.0);
            for x in 140..180 {
                assert!(
                    (at(&out, x, 90)[0] as i32 - 127).abs() < 12,
                    "{style:?} {:?}",
                    at(&out, x, 90)
                );
            }
            assert!([0, 255].contains(&at(&out, 2, 2)[0]));
        }
    }

    #[test]
    fn the_frame_puts_the_recording_on_a_background() {
        let mut project = Project::new(5.0, Look::default());
        project.look.frame = FrameStyle {
            enabled: true,
            padding: 0.2,
            shadow: 0.0,
            ..Default::default()
        };
        project.look.frame.background = BackgroundStyle {
            kind: BackgroundKind::Color,
            color: Rgba::new(0.0, 0.0, 1.0, 1.0),
            ..Default::default()
        };
        let out = render(
            &project,
            &Telemetry::default(),
            &flat(320, 180, [255, 0, 0]),
            1.0,
        );
        assert_eq!((out.w, out.h), (392, 252));
        assert_eq!(at(&out, 5, 5), [0, 0, 255]);
        assert_eq!(at(&out, 196, 126), [255, 0, 0]);
        assert_eq!(at(&out, 37, 126), [255, 0, 0]);
        assert_eq!(at(&out, 34, 126), [0, 0, 255]);
    }

    #[test]
    fn zoom_shows_the_chosen_part() {
        let mut content = flat(320, 180, [255, 0, 0]);
        for (i, p) in content.px.chunks_exact_mut(4).enumerate() {
            if i % 320 >= 160 {
                p[..3].copy_from_slice(&[0, 255, 0]);
            }
        }
        let mut project = Project::new(5.0, Look::default());
        project.zooms.push(Zoom {
            end_time: 5.0,
            zoom_level: 2.0,
            center: Point::new(0.8, 0.5),
            ..Default::default()
        });
        let out = render(&project, &Telemetry::default(), &content, 2.5);
        assert_eq!(
            at(&out, 5, 90),
            [0, 255, 0],
            "only the right half is in view"
        );
    }

    #[test]
    fn overlays_draw_where_they_should() {
        let telemetry = Telemetry::parse(
            br#"{"cursor":[{"ms":0,"x":160,"y":90,"click":false},{"ms":1000,"x":160,"y":90,"click":true}],
                "keys":[{"ms":3000,"label":"Ctrl+S"}]}"#,
            320.0,
            180.0,
        )
        .unwrap();
        let mut project = Project::new(8.0, Look::default());
        let content = flat(320, 180, [90, 90, 90]);
        let grey = [90, 90, 90];
        assert_ne!(
            at(&render(&project, &telemetry, &content, 0.5), 162, 100),
            grey,
            "pointer"
        );
        assert_ne!(
            at(&render(&project, &telemetry, &content, 1.1), 150, 90),
            grey,
            "click ripple"
        );
        assert_ne!(
            at(&render(&project, &telemetry, &content, 3.5), 160, 165),
            grey,
            "keystroke"
        );
        project.look.keystrokes.show = false;
        project.look.cursor.show = false;
        assert_eq!(render(&project, &telemetry, &content, 3.5), content);

        project.captions.push(Caption {
            start_time: 5.0,
            end_time: 7.0,
            text: "Hello".into(),
            ..Default::default()
        });
        project.texts.push(Text {
            start_time: 5.0,
            end_time: 7.0,
            text: "A".into(),
            rect: Rect::new(0.0, 0.0, 0.3, 0.3),
            ..Default::default()
        });
        let out = render(&project, &telemetry, &content, 6.0);
        assert_ne!(at(&out, 160, 165), grey, "caption");
        assert_ne!(at(&out, 20, 20), grey, "text box");

        project.look.keystrokes.show = true;
        project.captions[0].start_time = 3.0;
        let both = render(&project, &telemetry, &content, 3.5);
        project.look.keystrokes.show = false;
        let caption = render(&project, &telemetry, &content, 3.5);
        let row = |image: &Image, y: usize| image.px[y * 320 * 4..(y + 1) * 320 * 4].to_vec();
        assert!(
            (0..150).any(|y| row(&both, y) != row(&caption, y)),
            "the shortcut moves above the caption"
        );
        assert_eq!(row(&both, 165), row(&caption, 165));

        let webcam = flat(64, 48, [0, 0, 255]);
        let out =
            scene(&project, &telemetry).render(&mut Cache::default(), &content, Some(&webcam), 0.5);
        assert_eq!(at(&out, 290, 150), [0, 0, 255], "camera");
    }

    #[test]
    fn windows_studio_background_imports_include_bmp_and_tiff() {
        let original = image::RgbaImage::from_pixel(8, 4, image::Rgba([200, 150, 80, 255]));
        for (extension, format) in [
            ("bmp", image::ImageFormat::Bmp),
            ("tif", image::ImageFormat::Tiff),
            ("tiff", image::ImageFormat::Tiff),
        ] {
            let file = crate::media::Temp::new(&format!("background.{extension}")).unwrap();
            original.save_with_format(&file.0, format).unwrap();
            let picture = load_picture(&file.0, 4).unwrap();
            assert_eq!((picture.w, picture.h), (4, 2));
            assert_eq!(&picture.px[..4], &[200, 150, 80, 255]);
        }
    }

    #[test]
    fn a_project_cannot_read_images_outside_its_directory() {
        let mut project = Project::new(5.0, Look::default());
        project.look.frame.background.kind = BackgroundKind::Image;
        project.look.frame.background.image_name = Some("..\\secret.png".into());
        assert!(
            scene(&project, &Telemetry::default())
                .background_image
                .is_none()
        );
    }
}
