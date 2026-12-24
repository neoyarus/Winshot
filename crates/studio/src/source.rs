//! Everything read from disk about the recording being edited, shared between threads.

use crate::media::{Frames, Media};
use crate::model::{BackgroundKind, Project};
use crate::raster::{Channels, Image};
use crate::render::{Cache, Options, Scene};
use crate::scene::even;
use crate::telemetry::{Telemetry, session_directory, valid_file_name};
use anyhow::Result;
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

/// Decodes and draws a project's frames. Preview and export each own one.
pub struct Renderer {
    source: Arc<Source>,
    project: Arc<Project>,
    pub scene: Scene,
    cache: Cache,
    frames: Frames,
    camera: Option<(PathBuf, Option<Frames>)>,
    options: Options,
    quality: Quality,
    #[cfg(windows)]
    gpu: Option<crate::gpu::Gpu>,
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
        if self == Self::Preview { 192 << 20 } else { 1 }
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
        let (w, h) = decode_size(&source, &scene, &project, quality);
        let frames = Frames::new(source.media.clone(), w, h, quality.budget());
        Self {
            source,
            project,
            scene,
            cache: Cache::default(),
            frames,
            camera: None,
            options,
            quality,
            #[cfg(windows)]
            gpu: None,
            #[cfg(windows)]
            tried_gpu: false,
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
        let (w, h) = decode_size(source, &self.scene, &project, self.quality);
        if (w, h) != (self.frames.w, self.frames.h) {
            self.frames = Frames::new(source.media.clone(), w, h, self.quality.budget());
        }
        (self.project, self.options) = (project, options);
    }

    /// Gets ready to jump to a moment of the recording.
    pub fn prepare(&mut self, time: f64) {
        self.frames.prepare(time);
    }

    pub fn seek(&mut self, time: f64) {
        self.frames.seek(time);
        if let Some((_, Some(camera))) = &mut self.camera {
            camera.seek((time - self.project.camera_offset).max(0.0));
        }
    }

    /// Draws the finished picture for a moment of the recording.
    pub fn render(&mut self, time: f64) -> Result<Image> {
        let frame = self.decode(time)?;
        let target = (0, Channels::Rgba);
        let submitted = self.submit(&frame, target);
        let px = self.finish(frame, target, submitted);
        Ok(Image {
            w: self.scene.layout.width as usize,
            h: self.scene.layout.height as usize,
            px,
        })
    }

    /// Keep work for two frames in flight while preserving the decoder and encoder order.
    pub fn render_sequence(
        &mut self,
        times: impl Iterator<Item = f64>,
        channels: Channels,
    ) -> impl Iterator<Item = Result<Vec<u8>>> {
        let mut times = times;
        let mut pending = None;
        let mut slot = 0;
        std::iter::from_fn(move || {
            let work = pending
                .take()
                .or_else(|| times.next().map(|time| self.queue(time, (slot, channels))))?;
            Some(work.map(|(frame, submitted)| {
                let previous = slot;
                if submitted {
                    slot = 1 - slot;
                    pending = times.next().map(|time| self.queue(time, (slot, channels)));
                }
                self.finish(frame, (previous, channels), submitted)
            }))
        })
    }

    fn queue(&mut self, time: f64, target: (usize, Channels)) -> Result<(Frame, bool)> {
        self.decode(time).map(|frame| {
            let submitted = self.submit(&frame, target);
            (frame, submitted)
        })
    }

    fn decode(&mut self, time: f64) -> Result<Frame> {
        // The end of the recording is after its last frame.
        let time = time.clamp(0.0, (self.source.media.duration - 1e-4).max(0.0));
        #[cfg(windows)]
        self.prepare_gpu(time);
        let content = self.frames.at(time)?;
        let webcam = self.webcam(time);
        Ok(Frame {
            content,
            webcam,
            time,
        })
    }

    #[cfg(windows)]
    fn prepare_gpu(&mut self, time: f64) {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        if self.tried_gpu {
            return;
        }
        self.tried_gpu = true;
        if std::env::var_os("WINSHOT_SOFTWARE").is_some() {
            return;
        }
        self.frames.prepare(time);
        self.gpu = crate::gpu::Gpu::new(D3D_DRIVER_TYPE_HARDWARE).ok();
    }

    fn submit(&mut self, frame: &Frame, target: (usize, Channels)) -> bool {
        #[cfg(windows)]
        {
            if let Some(gpu) = &mut self.gpu {
                if gpu
                    .submit(
                        &self.scene,
                        &mut self.cache,
                        &frame.content,
                        frame.webcam.as_deref(),
                        frame.time,
                        target,
                    )
                    .is_ok()
                {
                    return true;
                }
                self.gpu = None;
            }
        }
        #[cfg(not(windows))]
        let _ = (frame, target);
        false
    }

    fn finish(
        &mut self,
        frame: Frame,
        (slot, channels): (usize, Channels),
        submitted: bool,
    ) -> Vec<u8> {
        #[cfg(windows)]
        if submitted && let Some(gpu) = &self.gpu {
            let stride = self.scene.layout.width as usize * channels.width();
            if let Ok(bytes) = gpu.read_bytes(slot, stride) {
                return bytes;
            }
            self.gpu = None;
        }
        #[cfg(not(windows))]
        let _ = (slot, submitted);
        channels.bytes(self.scene.render(
            &mut self.cache,
            &frame.content,
            frame.webcam.as_deref(),
            frame.time,
        ))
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

struct Frame {
    content: Arc<Image>,
    webcam: Option<Arc<Image>>,
    time: f64,
}

#[cfg(all(test, windows))]
#[test]
fn losing_readback_replays_the_submitted_frames_on_cpu() {
    use crate::media::testing;
    use crate::model::{Censor, CensorStyle, Look, Rect};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;

    let gpu = match crate::gpu::Gpu::new(D3D_DRIVER_TYPE_WARP) {
        Ok(gpu) => gpu,
        Err(error) => {
            eprintln!("Skipping simulated readback loss: WARP is unavailable ({error:#})");
            return;
        }
    };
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
    let source = Arc::new(Source {
        media,
        telemetry: Telemetry::default(),
        directory: PathBuf::new(),
    });
    let mut renderer = Renderer::new(
        source,
        Arc::new(project),
        Options::export(1.0),
        Quality::Export,
    );
    renderer.tried_gpu = true;
    renderer.gpu = Some(gpu);
    let (first, submitted) = renderer.queue(0.1, (0, Channels::Rgb)).unwrap();
    assert!(submitted);
    let (second, submitted) = renderer.queue(0.2, (0, Channels::Rgb)).unwrap();
    assert!(submitted);
    // An unavailable staging slot exercises the same readback failure path as a device reset.
    let first = renderer.finish(first, (1, Channels::Rgb), true);
    assert!(renderer.gpu.is_none());
    let second = renderer.finish(second, (0, Channels::Rgb), true);
    for image in [first, second] {
        assert_eq!(
            image.len(),
            renderer.scene.layout.width as usize * renderer.scene.layout.height as usize * 3
        );
        assert!(image.iter().all(|&v| v == 0));
    }
    assert!(testing::number(&renderer.render(0.5).unwrap()) > 0);
}
