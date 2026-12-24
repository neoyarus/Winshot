//! Everything read from disk about the recording being edited, shared between threads.

use crate::media::{Frames, Media};
use crate::model::{BackgroundKind, Project};
use crate::raster::Image;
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

    /// Draws the finished picture for a moment of the recording.
    pub fn render(&mut self, time: f64) -> Result<Image> {
        // The end of the recording is after its last frame.
        let time = time.clamp(0.0, (self.source.media.duration - 1e-4).max(0.0));
        let content = self.frames.at(time)?;
        let webcam = self.webcam(time);
        Ok(self
            .scene
            .render(&mut self.cache, &content, webcam.as_deref(), time))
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
