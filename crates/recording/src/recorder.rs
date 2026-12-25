use crate::{
    clock::{self, lock},
    config::{AudioTracks, Config, Region, WebcamOutput},
    engine::{self, Engine, Job, Message, Outcome, Shared},
    input,
    media::{convert_to_gif, mix_audio, sibling},
    mf::Com,
    screen::{FrameSource, ScreenSource, Target},
    sidecar::Sidecar,
    webcam,
};
use anyhow::{Context, Result, anyhow, ensure};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// A recording in progress. It can be moved to and used from any thread.
///
/// Dropping it stops the recording and keeps the MP4.
pub struct Recorder {
    config: Config,
    path: PathBuf,
    /// The MP4 being written. Differs from `path` for a GIF.
    video: PathBuf,
    region: Region,
    live: Option<crate::LiveCamera>,
    shared: Shared,
    thread: Option<JoinHandle<Finished>>,
}

#[derive(Clone, Default)]
pub struct StartCancellation(Arc<AtomicBool>);

impl StartCancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.is_cancelled(), "Recording start cancelled");
        Ok(())
    }
}

type Finished = (Result<Outcome>, Option<anyhow::Error>);

/// The recording ended early or could not be processed, but what was recorded is saved.
///
/// Find it with `error.downcast_ref::<Interrupted>()`.
#[derive(Debug)]
pub struct Interrupted {
    /// A playable MP4.
    pub path: PathBuf,
    pub reason: String,
}

impl fmt::Display for Interrupted {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let path = self.path.display();
        let reason = self.reason.trim_end_matches('.');
        write!(f, "{reason}. The recording was kept at {path}")
    }
}

impl std::error::Error for Interrupted {}

type MakeSource = Box<dyn FnOnce(&Config) -> Result<(Region, f32, Box<dyn FrameSource>)> + Send>;

impl Recorder {
    /// Records part of one screen, in physical pixels of the virtual desktop. Returns once capturing has begun.
    ///
    /// A path ending in `.gif` makes a GIF, anything else an MP4. The file must not exist. The part of the region
    /// outside the screen it mostly covers is left out, and an odd width or height loses one pixel;
    /// [`Self::region`] tells what is recorded.
    pub fn start(
        config: Config,
        path: PathBuf,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let region = Region {
            x,
            y,
            width,
            height,
        };
        Self::start_cancellable(config, path, region, StartCancellation::default(), None)
    }

    pub fn start_cancellable(
        config: Config,
        path: PathBuf,
        region: Region,
        cancel: StartCancellation,
        preview: Option<crate::WebcamPreview>,
    ) -> Result<Self> {
        let start_cancel = cancel.clone();
        Self::start_with(
            config,
            path,
            cancel,
            preview,
            Box::new(move |config| {
                input::use_physical_pixels();
                let target = Target::find(region)?;
                let borderless = ScreenSource::request_borderless(&start_cancel)?;
                let source = ScreenSource::new(target, config.fps, config.show_cursor, borderless)?;
                Ok((target.region, target.scale, Box::new(source)))
            }),
        )
    }

    pub(crate) fn start_with(
        mut config: Config,
        path: PathBuf,
        cancel: StartCancellation,
        mut preview: Option<crate::WebcamPreview>,
        make_source: MakeSource,
    ) -> Result<Self> {
        cancel.check()?;
        ensure!(
            (1..=120).contains(&config.fps),
            "the frame rate must be between 1 and 120"
        );
        let path = std::path::absolute(&path)?;
        let is_gif = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("gif"));
        let video = if is_gif {
            // A GIF has no sound, no Studio data and no separate camera file.
            config.microphone = false;
            config.system_audio = false;
            config.write_sidecar = false;
            if let Some(camera) = &mut config.webcam {
                camera.output = WebcamOutput::Baked;
            }
            sibling(&path.with_extension("mp4"), "recording")
        } else {
            path.clone()
        };
        let camera = config
            .webcam
            .as_ref()
            .and_then(|camera| webcam::separate_file(camera, &video));
        let sidecar = config.write_sidecar.then(|| Sidecar::path_for(&video));
        let partial = sidecar.as_ref().map(|path| path.with_extension("partial"));
        for file in [
            Some(&path),
            Some(&video),
            camera.as_ref(),
            sidecar.as_ref(),
            partial.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            ensure!(!file.try_exists()?, "{} already exists", file.display());
        }
        let folder = path.parent().context("the file has no folder")?;
        std::fs::create_dir_all(folder)
            .with_context(|| format!("could not create {}", folder.display()))?;

        let (sender, messages) = mpsc::sync_channel(engine::QUEUE);
        let shared = Shared::new(sender);
        let (ready, started) = mpsc::channel();
        let job = (config.clone(), video.clone(), shared.clone());
        let thread = thread::Builder::new()
            .name("winshot recording".into())
            .spawn(move || {
                let (config, video, shared) = job;
                let engine = (|| {
                    cancel.check()?;
                    let _com = Com::new();
                    if let Some(stream) = preview.as_mut()
                        && !stream.can_record(config.webcam.as_ref())
                    {
                        stream.wait_for_stop(&cancel)?;
                        preview = None;
                    }
                    cancel.check()?;
                    let (region, scale, source) = make_source(&config)?;
                    let job = Job {
                        config,
                        video,
                        region,
                        scale,
                    };
                    let engine = Engine::start(job, shared, messages, source, &cancel, preview)?;
                    cancel.check()?;
                    log::info!(target: "winshot_diagnostics", "Recording started: {}x{}", region.width, region.height);
                    let _ = ready.send(Ok((region, engine.live_camera())));
                    Ok(engine.run())
                })();
                engine.unwrap_or_else(|error| {
                    let _ = ready.send(Err(error));
                    (Ok(Outcome::Cancelled), None)
                })
            })?;
        let region = started
            .recv()
            .unwrap_or_else(|_| Err(anyhow!("the recording could not start")));
        match region {
            Ok((region, live)) => Ok(Self {
                config,
                path,
                video,
                region,
                live,
                shared,
                thread: Some(thread),
            }),
            Err(error) => {
                let _ = thread.join();
                delete(&video);
                Err(error)
            }
        }
    }

    /// The part of the screen being recorded. Its size is the video's size.
    pub fn region(&self) -> Region {
        self.region
    }

    /// A handle to the same camera being recorded, if enabled. Device startup
    /// is asynchronous. Poll the handle's `is_finished` for an early failure.
    pub fn live_camera(&self) -> Option<crate::LiveCamera> {
        self.live.clone()
    }

    /// Watch the existing recording input without registering another hook.
    /// Returns a single preview handle, only for explicitly enabled effects.
    pub fn live_effects(&self, highlight: bool, scale: f32) -> Option<crate::LiveEffects> {
        let clicks = self.config.highlight_clicks || (highlight && self.config.write_sidecar);
        let shortcuts = self.config.show_shortcuts
            || (self.config.write_sidecar && self.config.record_shortcuts);
        if !clicks && !shortcuts {
            return None;
        }
        let (send, receive) = mpsc::sync_channel(32);
        self.shared.preview.set((send, clicks)).ok()?;
        Some(crate::LiveEffects::new(
            receive,
            self.region,
            scale,
            clicks,
            shortcuts,
            self.config.show_all_keystrokes,
        ))
    }

    pub fn pause(&self) {
        lock(&self.shared.timeline).pause(clock::now());
    }

    pub fn resume(&self) {
        lock(&self.shared.timeline).resume(clock::now());
        self.shared.wake();
    }

    pub fn is_paused(&self) -> bool {
        !lock(&self.shared.timeline).is_running()
    }

    /// Length of the recording so far, without pauses.
    pub fn elapsed(&self) -> Duration {
        let ticks = lock(&self.shared.timeline).duration(clock::now());
        Duration::from_nanos(ticks as u64 * 100)
    }

    /// True when the recording ended by itself, for example because the disk is full or the screen was unplugged.
    /// [`Self::stop`] then tells why.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Problems that did not end the recording, such as a camera that would not start. Grows while recording.
    pub fn warnings(&self) -> Vec<String> {
        lock(&self.shared.warnings).clone()
    }

    /// Finishes the file and returns its path. Mixing sound or making a GIF can take a while, so call it away from
    /// the UI thread.
    pub fn stop(self) -> Result<PathBuf> {
        self.stop_with_progress(|_| {})
    }

    /// Includes warnings emitted while flushing the final samples or sidecar.
    pub fn stop_with_warnings(self) -> (Result<PathBuf>, Vec<String>) {
        let warnings = self.shared.warnings.clone();
        let result = self.stop();
        let final_warnings = std::mem::take(&mut *lock(&warnings));
        (result, final_warnings)
    }

    /// Like [`Self::stop`]. `progress` gets 0 to 1 while a GIF is made.
    pub fn stop_with_progress(mut self, mut progress: impl FnMut(f64)) -> Result<PathBuf> {
        let audio_tracks = self.finish()?;
        if self.video != self.path {
            let gif = &self.config.gif;
            convert_to_gif(&self.video, &self.path, gif.fps, gif.scale, |value| {
                progress(value);
                true
            })
            .map_err(|error| self.interrupted(error))?;
            let _ = std::fs::remove_file(&self.video);
        } else if audio_tracks > 1 && self.config.audio_tracks == AudioTracks::Mixed {
            let volumes = [self.config.microphone_volume, self.config.system_volume];
            let mixed = self
                .video
                .with_file_name(format!("{:?}.mixed.mp4", windows::core::GUID::new()?));
            mix_audio(&self.video, &mixed, &volumes)
                .and_then(|()| Ok(std::fs::rename(&mixed, &self.video)?))
                .map_err(|error| {
                    let _ = std::fs::remove_file(&mixed);
                    self.interrupted(error)
                })?;
        }
        Ok(self.path.clone())
    }

    /// Stops and deletes everything that was recorded.
    pub fn cancel(mut self) {
        if let Some(camera) = &self.live {
            camera.stop();
        }
        let _ = self.shared.sender.send(Message::Cancel);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        delete(&self.video);
        if let Some(camera) = &self.config.webcam
            && let Some(file) = webcam::separate_file(camera, &self.video)
        {
            delete(&file);
        }
        // Exists when the recording had already ended by itself.
        if self.config.write_sidecar {
            delete(&Sidecar::path_for(&self.video));
        }
    }

    /// Ends the recording thread and returns the number of audio tracks.
    fn finish(&mut self) -> Result<usize> {
        lock(&self.shared.timeline).stop(clock::now());
        if let Some(camera) = &self.live {
            camera.stop();
        }
        let _ = self.shared.sender.send(Message::Stop);
        let thread = self
            .thread
            .take()
            .context("the recording already stopped")?;
        match engine::join(thread)? {
            (Ok(Outcome::Saved { audio_tracks }), None) => Ok(audio_tracks),
            (Ok(_), Some(failure)) => Err(self.interrupted(failure)),
            (Ok(Outcome::Cancelled), None) => Err(anyhow!("the recording was cancelled")),
            // The fragments written before the failure may still be playable.
            (Err(error), failure) => Err(self.interrupted(failure.unwrap_or(error))),
        }
    }

    fn interrupted(&self, error: anyhow::Error) -> anyhow::Error {
        if crate::video_info(&self.video).is_ok_and(|info| !info.duration.is_zero()) {
            Interrupted {
                path: self.video.clone(),
                reason: format!("{error:#}"),
            }
            .into()
        } else {
            // Only a file without any pictures is this small. Anything larger may still be repaired.
            if std::fs::metadata(&self.video).is_ok_and(|file| file.len() < 16 * 1024) {
                delete(&self.video);
            }
            error
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.finish();
        }
    }
}

fn delete(path: &Path) {
    // Virus scanners can hold a new file for a moment.
    for _ in 0..20 {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                thread::sleep(Duration::from_millis(50))
            }
            _ => return,
        }
    }
}
