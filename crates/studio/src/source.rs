//! Everything read from disk about the recording being edited, shared between threads.

#[cfg(windows)]
use crate::card::Video;
#[cfg(windows)]
use crate::gpu::{Content, Gpu};
use crate::media::{Frames, Media};
use crate::model::{BackgroundKind, Project};
use crate::player::{OpenTexture, Shown};
use crate::raster::Image;
use crate::render::{Cache, Options, Scene};
use crate::scene::even;
use crate::telemetry::{Telemetry, session_directory, valid_file_name};
use anyhow::{Context as _, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug)]
pub struct Source {
    pub media: Media,
    pub telemetry: Telemetry,
    /// Where imported background images live.
    pub directory: PathBuf,
}

impl Source {
    /// Older projects can refer to an image in the recording's original
    /// session. Preview and export resolve it identically before the first edit
    /// copies it into the new project directory.
    pub fn background_directory(&self, project: &Project) -> &Path {
        let background = &project.look.frame.background;
        if background.kind == BackgroundKind::Image
            && let Some(name) = &background.image_name
            && valid_file_name(name)
            && !self.directory.join(name).exists()
            && let Some(session) = session_directory(&self.media.path)
            && std::fs::symlink_metadata(session.join(name)).is_ok_and(|m| m.is_file())
        {
            return session;
        }
        &self.directory
    }
}

/// A finished picture: packed RGB, or a texture for the window.
pub enum Picture {
    Rgb(Vec<u8>),
    Shown(Arc<Shown>),
}

/// Decodes and draws a project's frames. Preview and export each own one.
pub struct Renderer {
    source: Arc<Source>,
    project: Arc<Project>,
    pub scene: Scene,
    cache: Cache,
    /// The size of the recording's RGBA picture that the scene is composed from.
    size: (usize, usize),
    frames: Frames,
    camera: Option<(PathBuf, Option<Frames>)>,
    options: Options,
    quality: Quality,
    /// Where pictures are shown without leaving the graphics card.
    pub window: Option<OpenTexture>,
    /// Decodes instead of `frames` where it can.
    #[cfg(windows)]
    video: Option<Video>,
    #[cfg(windows)]
    gpu: Option<Gpu>,
    #[cfg(windows)]
    tried_gpu: bool,
    _fonts: crate::text::CacheLease,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    /// Decodes about as many pixels as the preview shows, and keeps recent frames for scrubbing.
    Preview,
    Export,
}

impl Quality {
    fn budget(self) -> usize {
        if self == Self::Preview { 288 << 20 } else { 1 }
    }
}

/// How large to decode the recording: enough for the output, never more than there is.
fn decode_size(
    source: &Source,
    scene: &Scene,
    project: &Project,
    quality: Quality,
) -> (usize, usize) {
    let zoom = project
        .zooms
        .iter()
        .fold(1.0, |z: f64, s| z.max(s.zoom_level));
    let zoom = if quality == Quality::Preview {
        zoom.min(2.0)
    } else {
        zoom
    };
    let mut scale = (scene.layout.content_scale() * zoom).min(1.0);
    let (w, h) = source.media.size();
    if quality == Quality::Preview {
        scale = scale.min(1920.0 / w.max(h));
    }
    if scale > 0.97 {
        return (w as usize, h as usize);
    }
    (even(w * scale) as usize, even(h * scale) as usize)
}

/// Leaves the conversion to RGBA, and the scaling, to the graphics card if there is one.
fn decoder(media: &Media, (w, h): (usize, usize), quality: Quality, gpu: bool) -> Frames {
    let (media, budget) = (media.clone(), quality.budget());
    if gpu && let Some(frames) = Frames::planes(media.clone(), budget) {
        return frames;
    }
    Frames::new(media, w, h, budget)
}

impl Renderer {
    pub fn new(
        source: Arc<Source>,
        project: Arc<Project>,
        options: Options,
        quality: Quality,
    ) -> Self {
        let scene = Scene::new(
            &project,
            &source.telemetry,
            source.media.size(),
            options,
            source.background_directory(&project),
        );
        let size = decode_size(&source, &scene, &project, quality);
        let gpu = cfg!(windows) && std::env::var_os("WINSHOT_SOFTWARE").is_none();
        let frames = decoder(&source.media, size, quality, gpu);
        Self {
            source,
            project,
            scene,
            cache: Cache::default(),
            size,
            frames,
            camera: None,
            options,
            quality,
            window: None,
            #[cfg(windows)]
            video: None,
            #[cfg(windows)]
            gpu: None,
            #[cfg(windows)]
            tried_gpu: !gpu,
            _fonts: crate::text::CacheLease::new(),
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The recording's frames per second.
    pub fn rate(&self) -> f64 {
        self.source.media.rate.fps()
    }

    pub fn update(&mut self, project: Arc<Project>, options: Options) {
        if *self.project == *project && self.options == options {
            return;
        }
        let source = &self.source;
        self.scene = Scene::new(
            &project,
            &source.telemetry,
            source.media.size(),
            options,
            source.background_directory(&project),
        );
        let size = decode_size(source, &self.scene, &project, self.quality);
        if size != self.size {
            self.size = size;
            if self.frames.yuv.is_none() {
                self.frames = decoder(&source.media, size, self.quality, false);
            }
        }
        (self.project, self.options) = (project, options);
    }

    /// Gets ready to jump to a moment of the recording.
    pub fn prepare(&mut self, time: f64) {
        #[cfg(windows)]
        if let Some(video) = &mut self.video {
            return video.prepare(time);
        }
        self.frames.prepare(time);
    }

    pub fn seek(&mut self, time: f64) {
        self.frames.seek(time);
        if let Some((_, Some(camera))) = &mut self.camera {
            camera.seek((time - self.project.camera_offset).max(0.0));
        }
    }

    /// Draws the finished picture for a moment of the recording, as packed RGB.
    pub fn render(&mut self, time: f64) -> Result<Vec<u8>> {
        match self.draw(time)? {
            Picture::Rgb(rgb) => Ok(rgb),
            Picture::Shown(_) => unreachable!("only the player has a window"),
        }
    }

    pub fn draw(&mut self, time: f64) -> Result<Picture> {
        // The end of the recording is after its last frame.
        let time = time.clamp(0.0, (self.source.media.duration - 1e-4).max(0.0));
        #[cfg(windows)]
        self.start_gpu(time);
        let webcam = self.webcam(time);
        let webcam = webcam.as_deref();
        #[cfg(windows)]
        if let Some(picture) = self.draw_decoded(webcam, time) {
            return Ok(picture);
        }
        let content = self.frames.at(time)?;
        let yuv = self.frames.yuv;
        #[cfg(windows)]
        if self.gpu.is_some() {
            let content = match yuv {
                Some(matrix) => Content::Yuv(&content, matrix, self.size.into()),
                None => Content::Rgba(&content),
            };
            if let Ok(picture) = self.draw_on_card(content, webcam, time) {
                return Ok(picture);
            }
            self.gpu = None;
            self.decode_to_rgba();
        }
        let converted = yuv.map(|matrix| Image::from_yuv(&content, matrix));
        let content = converted.as_ref().unwrap_or(&content);
        let image = self.scene.render(&mut self.cache, content, webcam, time);
        Ok(Picture::Rgb(image.to_rgb()))
    }

    #[cfg(windows)]
    fn draw_on_card(
        &mut self,
        content: Content<'_>,
        webcam: Option<&Image>,
        time: f64,
    ) -> Result<Picture> {
        let gpu = self.gpu.as_mut().context("No graphics card")?;
        if let Some(open) = &self.window {
            match gpu.share(&self.scene, open) {
                Ok(room) => {
                    let (scene, cache) = (&self.scene, &mut self.cache);
                    let shown = gpu.show(scene, cache, content, webcam, time, room)?;
                    return Ok(Picture::Shown(shown));
                }
                // It is drawn by the processor or by another card.
                Err(_) => self.window = None,
            }
        }
        let rgb = gpu.render(&self.scene, &mut self.cache, content, webcam, time)?;
        Ok(Picture::Rgb(rgb))
    }

    /// Draws a frame that the graphics card decodes. If that fails, FFmpeg takes over.
    #[cfg(windows)]
    fn draw_decoded(&mut self, webcam: Option<&Image>, time: f64) -> Option<Picture> {
        let matrix = self.source.media.yuv?;
        let drawn = self.video.as_mut()?.at(time).and_then(|planes| {
            let content = Content::Decoded(&planes, matrix, self.size.into());
            self.draw_on_card(content, webcam, time)
        });
        if drawn.is_err() {
            self.video = None;
        }
        drawn.ok()
    }

    /// Starts Direct3D while a decoder gets ready for the first frame.
    #[cfg(windows)]
    fn start_gpu(&mut self, time: f64) {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        if std::mem::replace(&mut self.tried_gpu, true) {
            return;
        }
        let media = &self.source.media;
        let decodes = self.frames.yuv.is_some() && media.first_frame.is_some();
        let start = || Gpu::new(D3D_DRIVER_TYPE_HARDWARE).ok();
        self.gpu = if decodes {
            std::thread::scope(|scope| {
                scope.spawn(|| Video::warm_up(media));
                start()
            })
        } else {
            self.frames.prepare(time);
            start()
        };
        match &self.gpu {
            Some(gpu) if gpu.is_card() => {
                if decodes {
                    // Graphics memory is scarcer.
                    let budget = self.quality.budget() / 3;
                    self.video = Video::open(&gpu.device, media, budget).ok();
                }
            }
            _ => self.decode_to_rgba(),
        }
    }

    /// Lets the decoder convert when there is no graphics card for it, or no longer.
    #[cfg(windows)]
    fn decode_to_rgba(&mut self) {
        if self.frames.yuv.is_some() {
            self.frames = decoder(&self.source.media, self.size, self.quality, false);
        }
    }

    #[cfg(test)]
    pub fn picture(&mut self, time: f64) -> Image {
        let layout = self.scene.layout;
        let rgb = self.render(time).unwrap();
        Image::from_rgb(layout.width as usize, layout.height as usize, &rgb)
    }

    fn webcam(&mut self, time: f64) -> Option<Arc<Image>> {
        if !self.project.look.camera.show || self.options.uncropped {
            return None;
        }
        let path = self.project.camera_path.clone().or_else(|| {
            self.source
                .telemetry
                .camera
                .as_ref()
                .map(|c| c.path.clone())
        })?;
        if self.camera.as_ref().is_none_or(|(open, _)| *open != path) {
            let budget = self.quality.budget() / 8;
            let frames = Media::open(&path).ok().map(|media| {
                let limit = if self.quality == Quality::Preview {
                    480.0
                } else {
                    1080.0
                };
                let scale = (limit / media.height).min(1.0);
                let (w, h) = (
                    even(media.width * scale) as usize,
                    even(media.height * scale) as usize,
                );
                Frames::new(media, w, h, budget)
            });
            self.camera = Some((path, frames));
        }
        let time = time - self.project.camera_offset;
        let (_, frames) = self.camera.as_mut()?;
        // A camera that cannot be read is left out rather than failing the whole video.
        frames.as_mut().filter(|_| time >= 0.0)?.at(time).ok()
    }
}

#[cfg(all(test, windows))]
#[test]
fn a_frame_the_graphics_card_loses_is_drawn_on_the_cpu() {
    use crate::media::testing;
    use crate::model::{Censor, CensorStyle, Look, Rect};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

    let file = testing::video(1);
    let media = Media::open(&file.0).unwrap();
    let mut project = Project::new(media.duration, Look::default());
    project.censors.push(Censor {
        start_time: 0.1,
        end_time: 0.5,
        rect: Rect::UNIT,
        style: CensorStyle::Solid,
        ..Default::default()
    });
    let project = Arc::new(project);
    let source = Arc::new(Source {
        media,
        telemetry: Telemetry::default(),
        directory: PathBuf::new(),
    });
    for (planes, time) in [(true, 0.2), (true, 0.6), (false, 0.2)] {
        let gpu = match Gpu::new(D3D_DRIVER_TYPE_WARP) {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("Skipping a lost graphics card: WARP is unavailable ({error:#})");
                return;
            }
        };
        let mut renderer = Renderer::new(
            source.clone(),
            project.clone(),
            Options::export(1.0),
            Quality::Export,
        );
        renderer.frames = decoder(&source.media, renderer.size, Quality::Export, planes);
        renderer.tried_gpu = true;
        renderer.gpu = Some(gpu);
        let black = |image: Image| image.px.chunks_exact(4).all(|p| p == [0, 0, 0, 255]);
        assert!(black(renderer.picture(0.1)));
        assert_eq!(renderer.frames.yuv.is_some(), planes);
        renderer.gpu.as_mut().unwrap().break_readback();
        let image = renderer.picture(time);
        assert!(renderer.gpu.is_none() && renderer.frames.yuv.is_none());
        if time < 0.5 {
            assert!(black(image));
        } else {
            assert_eq!(testing::number(&image), 18);
        }
        // The decoder goes on in RGBA from the next frame.
        assert_eq!(testing::number(&renderer.picture(0.7)), 21);
    }
}

#[cfg(all(test, windows))]
mod decoding {
    use super::*;
    use crate::media::{Process, Temp, ffmpeg, file_arg, testing, testing::encode};
    use crate::model::Look;

    fn renderer(media: &Media, quality: Quality) -> Renderer {
        let source = Arc::new(Source {
            media: media.clone(),
            telemetry: Telemetry::default(),
            directory: PathBuf::new(),
        });
        let project = Arc::new(Project::new(media.duration, Look::default()));
        let options = Options::export(480.0 / media.width);
        let mut renderer = Renderer::new(source, project, options, quality);
        renderer.picture(0.0);
        renderer
    }

    /// Draws a file as the preview does, on the card or with FFmpeg.
    fn preview(media: &Media, card: bool) -> Renderer {
        let mut renderer = renderer(media, Quality::Preview);
        if !card {
            renderer.video = None;
        }
        renderer
    }

    #[test]
    fn the_card_and_ffmpeg_show_the_same_frames() {
        let large = "scale=640:360:flags=neighbor";
        let still = format!("select='lt(t,1)+not(mod(n,29))',{large}");
        let uneven = format!("setpts='(N+0.4*mod(N,3))/30/TB',{large}");
        let cases = [
            // The edit list of files with B-frames hides that they start late.
            ("B-frames", large, "-bf 3 -g 50 -c:a copy"),
            ("one key frame", large, "-bf 2 -g 500 -an"),
            ("still screen", &still, "-fps_mode vfr -bf 0 -g 30 -an"),
            (
                "uneven",
                &uneven,
                "-fps_mode passthrough -enc_time_base 1:90000 -an",
            ),
            // As Winshot records.
            (
                "fragments",
                large,
                "-bf 0 -g 30 -c:a copy -movflags +frag_keyframe+empty_moov",
            ),
            (
                "1088 rows",
                "scale=1920:1080:flags=neighbor",
                "-colorspace bt709 -color_range tv -g 30 -an",
            ),
            ("BT.601", large, "-colorspace smpte170m -g 30 -an"),
        ];
        std::thread::scope(|scope| {
            for (name, filter, options) in cases {
                scope.spawn(move || {
                    let file = encode(filter, options);
                    let media = Media::open(&file.0).unwrap();
                    let mut card = preview(&media, true);
                    if card.video.is_none() {
                        eprintln!("Skipping {name}: no card decodes it");
                        return;
                    }
                    let at = |i: i64| (i as f64 + 0.1) / media.rate.fps();
                    let count = (media.duration * media.rate.fps()).round() as i64;
                    let mut reference = preview(&media, false);
                    let expected: Vec<_> = (0..count).map(|i| reference.picture(at(i))).collect();
                    let check = |by: &mut Renderer, i: i64| {
                        let picture = by.picture(at(i));
                        let expected = &expected[i.min(count - 1) as usize];
                        let numbers = (testing::number(&picture), testing::number(expected));
                        assert_eq!(numbers.0, numbers.1, "{name}, frame {i}");
                        let off = picture.px.iter().zip(&expected.px);
                        let off = off.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                        assert!(off <= 1, "{name}, frame {i}: colors are {off} levels off");
                    };
                    let jumps = [7, 8, 9, 60, 59, 31, 34, 37, 95, 2, 1, 0, 45, 200];
                    for i in (0..count).chain((count - 40..count).rev()).chain(jumps) {
                        check(&mut card, i);
                    }
                    for i in jumps {
                        // Starts at this frame instead of reading up to it.
                        reference.frames = decoder(&media, reference.size, Quality::Preview, true);
                        check(&mut reference, i);
                    }
                    assert!(card.video.is_some(), "{name}");
                });
            }
        });
    }

    #[test]
    fn a_cut_is_ready_and_a_broken_decoder_hands_over_to_ffmpeg() {
        let file = encode("scale=640:360:flags=neighbor", "-bf 2 -g 60 -an");
        let media = Media::prepare(&file.0, |_| true).unwrap();
        let copy = media.input_path().to_owned();
        let mut closed = preview(&media, true);
        let mut preview = preview(&media, true);
        drop(media);
        if preview.video.is_none() {
            eprintln!("Skipping: no card decodes it");
            return;
        }
        // On the way to two cuts.
        closed.prepare(3.0);
        closed.prepare(2.0);
        drop(closed);
        let number = |preview: &mut Renderer, i: i64| {
            testing::number(&preview.picture((i as f64 + 0.1) / 30.0))
        };
        // Pixels are handed to a window that cannot draw textures.
        preview.window = Some(Box::new(|_| None));
        assert_eq!(number(&mut preview, 12), 12);
        assert!(preview.window.is_none());
        preview.prepare(3.0);
        for i in [13, 14, 91, 92, 95, 13] {
            assert_eq!(number(&mut preview, i), i);
        }
        preview.video.as_mut().unwrap().break_decoder();
        assert_eq!(number(&mut preview, 70), 70);
        assert!(preview.video.is_none() && preview.gpu.is_some());
        assert_eq!(number(&mut preview, 71), 71);
        // Nothing keeps the private copy open.
        assert!(copy.exists());
        drop(preview);
        assert!(!copy.exists());
    }

    #[test]
    fn an_export_goes_on_at_the_same_frame_when_the_decoder_breaks() {
        // From 2 s on, frames 87 and 116 are the only ones.
        let filter = "select='lt(t,2)+not(mod(n,29))',scale=640:360:flags=neighbor";
        let file = encode(filter, "-fps_mode vfr -bf 0 -g 30 -an");
        let media = Media::open(&file.0).unwrap();
        // While moving, and at a cut that leads to the middle of a still stretch.
        for broken in [Some(20), Some(75), None] {
            let mut export = renderer(&media, Quality::Export);
            if export.video.is_none() {
                eprintln!("Skipping: no card decodes it");
                return;
            }
            for i in (0..50).chain(75..100) {
                if broken == Some(i) {
                    export.video.as_mut().unwrap().break_decoder();
                }
                let expected = [i, 59, 87][(i >= 60) as usize + (i >= 87) as usize];
                let picture = export.picture((i as f64 + 0.1) / 30.0);
                assert_eq!(testing::number(&picture), expected, "{broken:?}, frame {i}");
            }
            assert_eq!(export.video.is_none(), broken.is_some());
            assert!(export.gpu.is_some());
        }
    }

    #[test]
    fn turned_and_trimmed_files_are_left_to_ffmpeg() {
        let whole = encode("scale=640:360:flags=neighbor", "-bf 2 -g 60 -an");
        for (before, after) in [("-display_rotation 180", ""), ("-ss 1.3", ""), ("", "-t 2")] {
            let file = Temp::new("changed.mp4").unwrap();
            let mut command = ffmpeg();
            command
                .args(before.split_whitespace())
                .arg("-i")
                .arg(file_arg(&whole.0))
                .args(after.split_whitespace())
                .args(["-c", "copy"])
                .arg(file_arg(&file.0));
            let process = Process::spawn(command).unwrap();
            process.finish(&testing::NEVER).unwrap();
            let media = Media::open(&file.0).unwrap();
            let left = media.first_frame.is_none();
            // Cutting the end off leaves nothing hidden.
            assert_eq!(left, after.is_empty(), "{before}{after}");
        }
    }
}
