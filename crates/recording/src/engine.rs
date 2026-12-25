//! The recording thread. It alone touches the encoder, so nothing here needs a lock around it.

use crate::input::Event as InputEvent;
use crate::{
    audio::{AudioCapture, Source},
    clock::{self, Pacer, SECOND, Timeline, lock},
    config::{AudioTracks, Config, Region, WebcamOutput},
    effects::Effects,
    input::{Hooks, Input, RecentInputs, RecordingScope, Tracker},
    pcm::{Pcm, Preroll},
    power,
    screen::{Canvas, FrameSource, Notify},
    sidecar::{SidecarInfo, SidecarWriter},
    webcam::{self, Camera},
    writer::{Mp4Writer, Options, Track},
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender},
    },
    time::Duration,
};
use winshot_elevated::RecordingGuard;

/// About five seconds of sound from two sources. More is dropped rather than kept in memory.
pub const QUEUE: usize = 1024;
const HEARTBEAT: i64 = SECOND / 4;
const STARTUP_LIMIT: i64 = 10 * SECOND;
const MIN_FREE_BYTES: u64 = 256 * 1024 * 1024;

pub enum Message {
    Wake,
    Audio(Track, Pcm),
    /// Ends the recording and keeps the file.
    Stop,
    /// Ends the recording without finishing the file.
    Cancel,
}

/// State that the recorder, the engine and the capture threads share.
#[derive(Clone)]
pub struct Shared {
    pub timeline: Arc<Mutex<Timeline>>,
    pub warnings: Arc<Mutex<Vec<String>>>,
    pub sender: SyncSender<Message>,
    /// Optional, bounded mirror of already-filtered recording events.
    pub preview: Arc<OnceLock<(SyncSender<Input>, bool)>>,
    bake_overlays: Arc<AtomicBool>,
    /// A wake-up or a frame is already waiting, so another message is not needed.
    awake: Arc<AtomicBool>,
    frame: Arc<AtomicBool>,
    /// Why the recording has to end, set by the first thread that finds out.
    failure: Arc<Mutex<Option<String>>>,
}

impl Shared {
    pub fn new(sender: SyncSender<Message>) -> Self {
        Self {
            timeline: Default::default(),
            warnings: Default::default(),
            preview: Default::default(),
            bake_overlays: Default::default(),
            sender,
            awake: Default::default(),
            frame: Default::default(),
            failure: Default::default(),
        }
    }

    pub fn wake(&self) {
        if !self.awake.swap(true, Ordering::SeqCst) {
            // A full queue wakes the engine as well.
            let _ = self.sender.try_send(Message::Wake);
        }
    }

    #[track_caller]
    pub fn warn(&self, text: String) {
        let at = std::panic::Location::caller();
        log::warn!(target: "winshot_diagnostics", "Recording continued after a capture failure at {}:{}", at.file(), at.line());
        lock(&self.warnings).push(text);
    }

    pub fn fail(&self, text: &str) {
        lock(&self.failure).get_or_insert_with(|| text.into());
        self.wake();
    }
}

impl Notify for Shared {
    fn frame(&self) {
        self.frame.store(true, Ordering::SeqCst);
        self.wake();
    }

    fn lost(&self) {
        self.fail("the recorded screen was disconnected");
    }
}

pub struct Job {
    pub config: Config,
    /// The MP4 being written.
    pub video: PathBuf,
    pub region: Region,
    pub scale: f32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved { audio_tracks: usize },
    Cancelled,
}

/// Everything that produces data. Dropping it stops every capture thread.
struct Inputs {
    audio: Vec<AudioCapture>,
    // Both input sources feed the effects worker, which holds a tracker sender.
    // Close them first on every exit, including cancellation and errors.
    elevated: Option<RecordingGuard>,
    hooks: Option<Hooks>,
    tracker: Option<Tracker>,
    camera: Option<Camera>,
}

pub struct Engine {
    job: Job,
    shared: Shared,
    messages: Receiver<Message>,
    source: Box<dyn FrameSource>,
    canvas: Canvas,
    writer: Mp4Writer,
    effects: Arc<Mutex<Effects>>,
    inputs: Inputs,
    tracks: Vec<Track>,
    preroll: [Preroll; 2],
    pacer: Pacer,
    /// When the picture in the canvas appeared, if it was not written yet.
    fresh: Option<i64>,
    signature: u64,
    started: i64,
    checked_disk: i64,
    _power: power::Awake,
    _suspend: Option<power::SuspendWatch>,
}

impl Engine {
    pub fn live_camera(&self) -> Option<crate::LiveCamera> {
        self.inputs
            .camera
            .as_ref()
            .map(|camera| camera.live.clone())
    }

    /// Opens the file and starts every capture. Fails if anything the user asked for cannot start, except the camera
    /// and the pointer data, which only cause a warning.
    pub fn start(
        mut job: Job,
        shared: Shared,
        messages: Receiver<Message>,
        mut source: Box<dyn FrameSource>,
        cancel: &crate::StartCancellation,
        preview: Option<crate::WebcamPreview>,
    ) -> Result<Self> {
        cancel.check()?;
        let config = &job.config;
        let folder = job.video.parent().context("the file has no folder")?;
        power::check_disk(folder, MIN_FREE_BYTES)?;
        let (width, height) = (job.region.width, job.region.height);
        let options = Options {
            width,
            height,
            fps: config.fps,
            quality: config.quality,
            bitrate: config
                .bitrate
                .unwrap_or_else(|| config.quality.bitrate(width, height, config.fps)),
            hardware: config.hardware_encoder,
            microphone: config.microphone,
            system: config.system_audio,
        };
        let writer = Mp4Writer::new(&job.video, &options, source.gpu())?;
        let canvas = Canvas::new(source.gpu(), width as usize, height as usize)?;
        let effects = Arc::new(Mutex::new(Effects::new(
            width as usize,
            height as usize,
            job.scale,
        )));
        cancel.check()?;
        let inputs = start_inputs(&job, &shared, &effects);
        cancel.check()?;
        let camera = start_camera(&job, &shared, &effects, preview, cancel);
        let inputs = Inputs { camera, ..inputs };

        let mut audio = Vec::new();
        let mut tracks = Vec::new();
        for (wanted, track, from) in [
            (
                config.microphone,
                Track::Microphone,
                Source::Microphone(config.microphone_device.clone()),
            ),
            (config.system_audio, Track::System, Source::System),
        ] {
            if wanted {
                cancel.check()?;
                let (sink, warn) = (shared.clone(), shared.clone());
                audio.push(AudioCapture::start(
                    from,
                    cancel.clone(),
                    move |pcm| {
                        let _ = sink.sender.try_send(Message::Audio(track, pcm));
                    },
                    move |text| warn.warn(text),
                )?);
                tracks.push(track);
            }
        }

        check_pointer(&mut job, &shared, inputs.tracker.as_ref(), source.as_mut());
        cancel.check()?;
        let started = clock::now();
        source.start(Arc::new(shared.clone()), cancel)?;
        Ok(Self {
            pacer: Pacer::new(job.config.fps),
            _suspend: power::SuspendWatch::new(shared.clone()),
            _power: power::Awake::new(),
            inputs: Inputs { audio, ..inputs },
            job,
            shared,
            messages,
            source,
            canvas,
            writer,
            effects,
            tracks,
            preroll: Default::default(),
            fresh: None,
            signature: 0,
            started,
            checked_disk: started,
        })
    }

    /// Records until stopped. After a failure the file is still completed with what was recorded.
    pub fn run(mut self) -> (Result<Outcome>, Option<anyhow::Error>) {
        let failure = match self.record() {
            Ok(Message::Cancel) => return (Ok(Outcome::Cancelled), None),
            Ok(_) => None,
            Err(error) => Some(error),
        };
        lock(&self.shared.timeline).stop(clock::now());
        (self.finish(), failure)
    }

    fn record(&mut self) -> Result<Message> {
        loop {
            let wait = Duration::from_nanos(self.wait(clock::now()) as u64 * 100);
            let mut message = match self.messages.recv_timeout(wait) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(Message::Stop),
            };
            while let Some(next) = message {
                match next {
                    Message::Wake => {}
                    Message::Audio(track, pcm) => self.sound(track, pcm)?,
                    end @ (Message::Stop | Message::Cancel) => return Ok(end),
                }
                message = self.messages.try_recv().ok();
            }
            // Cleared before the flags below are read, so a later change always wakes the loop again.
            self.shared.awake.store(false, Ordering::SeqCst);
            if let Some(text) = lock(&self.shared.failure).take() {
                bail!(text);
            }
            if self.shared.frame.swap(false, Ordering::SeqCst)
                && let Some(time) = self.source.latest(&mut self.canvas)?
            {
                self.fresh = Some(time.max(self.started));
            }
            self.step(clock::now())?;
        }
    }

    /// Ticks until something has to happen without a message.
    fn wait(&self, now: i64) -> i64 {
        let moving = lock(&self.effects).is_moving(now);
        if (moving || self.fresh.is_some()) && lock(&self.shared.timeline).is_running() {
            // A late frame is written a little after its slot, so a newer one can still take it.
            let grace = if moving { 0 } else { self.grace() };
            (self.pacer.wait(now) + grace).clamp(SECOND / 1000, HEARTBEAT)
        } else {
            HEARTBEAT
        }
    }

    fn grace(&self) -> i64 {
        SECOND / i64::from(self.job.config.fps) / 4
    }

    fn step(&mut self, now: i64) -> Result<()> {
        check_pointer(
            &mut self.job,
            &self.shared,
            self.inputs.tracker.as_ref(),
            self.source.as_mut(),
        );
        if now - self.checked_disk > 2 * SECOND {
            self.checked_disk = now;
            if let Some(folder) = self.job.video.parent() {
                power::check_disk(folder, MIN_FREE_BYTES)?;
            }
        }
        let timeline = lock(&self.shared.timeline).clone();
        if !timeline.is_running() {
            return Ok(());
        }
        if timeline.origin().is_none() {
            let Some(time) = self.fresh else {
                if now - self.started > STARTUP_LIMIT {
                    bail!("the screen sent no picture");
                }
                return Ok(());
            };
            lock(&self.shared.timeline).begin(time);
            for (track, queue) in [Track::Microphone, Track::System].into_iter().zip(0..) {
                for pcm in self.preroll[queue].take() {
                    self.sound(track, pcm)?;
                }
            }
        }

        let from = lock(&self.shared.timeline).window().0;
        let signature = lock(&self.effects).signature(now);
        let time = match self.fresh {
            Some(time) => {
                // A picture from before or during a pause is shown from its end.
                let time = time.max(from.min(now));
                if self.pacer.is_due(time) {
                    Some(time)
                } else {
                    self.pacer.is_due(now - self.grace()).then_some(now)
                }
            }
            None => (signature != self.signature && self.pacer.is_due(now)).then_some(now),
        };
        if let Some(time) = time {
            self.pacer.mark(time);
            // Skipping a frame here bounds memory. The newest picture is written as soon as the encoder catches up.
            if !self.writer.is_behind() {
                let patches = lock(&self.effects).patches(now);
                let media = lock(&self.shared.timeline).unchecked(time);
                self.canvas.write(&patches, &mut self.writer, media)?;
                self.fresh = None;
                self.signature = signature;
            }
        }
        let media = lock(&self.shared.timeline).duration(now);
        self.writer.hold(media)?;
        self.writer.fill_audio(media, SECOND / 2)
    }

    fn sound(&mut self, track: Track, pcm: Pcm) -> Result<()> {
        let timeline = lock(&self.shared.timeline).clone();
        if timeline.origin().is_none() {
            if timeline.is_running() {
                self.preroll[track as usize].push(pcm);
            }
            return Ok(());
        }
        let (from, to) = timeline.window();
        match pcm.clip(from, to) {
            Some(mut pcm) => {
                pcm.start = timeline.unchecked(pcm.start);
                self.writer.push_audio(track, pcm)
            }
            None => Ok(()),
        }
    }

    fn finish(mut self) -> Result<Outcome> {
        let live = self.live_camera();
        let Inputs {
            audio,
            elevated,
            hooks,
            tracker,
            camera,
        } = std::mem::replace(
            &mut self.inputs,
            Inputs {
                audio: Vec::new(),
                elevated: None,
                hooks: None,
                tracker: None,
                camera: None,
            },
        );
        drop((elevated, hooks, audio));
        let camera = camera.map(Camera::finish);
        // What the captures sent before they ended.
        while let Ok(message) = self.messages.try_recv() {
            if let Message::Audio(track, pcm) = message {
                self.sound(track, pcm)?;
            }
        }
        let duration = lock(&self.shared.timeline).duration(clock::now());
        let info = self.info(duration, live.filter(|_| matches!(camera, Some(Ok(true)))));
        let written = self.writer.finish(duration);
        if let Some(tracker) = tracker {
            let saved = tracker.stop().and_then(|sidecar| sidecar.finish(&info));
            if let Err(error) = saved {
                self.shared
                    .warn(format!("The pointer data was not saved: {error:#}"));
            }
        }
        written?;
        Ok(Outcome::Saved {
            audio_tracks: self.tracks.len(),
        })
    }

    fn info(&self, duration: i64, live: Option<crate::LiveCamera>) -> SidecarInfo {
        let config = &self.job.config;
        let region = self.job.region;
        let camera = config.webcam.as_ref().filter(|_| live.is_some());
        let (camera_frame, camera_placement) = live.map_or_else(Default::default, |live| {
            let (initial, placement) = live.take_placement();
            (Some(initial), placement)
        });
        let audio = if self.tracks.len() > 1 && config.audio_tracks == AudioTracks::Mixed {
            vec!["mixed".into()]
        } else {
            self.tracks
                .iter()
                .map(|track| match track {
                    Track::Microphone => "microphone".into(),
                    Track::System => "system".into(),
                })
                .collect()
        };
        SidecarInfo {
            version: 1,
            width: region.width,
            height: region.height,
            fps: config.fps,
            scale: self.job.scale,
            duration_ms: (duration / (SECOND / 1000)) as u64,
            cursor_in_video: config.show_cursor,
            clicks_in_video: config.highlight_clicks,
            shortcuts_in_video: config.show_shortcuts,
            audio,
            camera: camera
                .and_then(|camera| webcam::separate_file(camera, &self.job.video))
                .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned())),
            camera_frame,
            camera_shape: camera.map(|camera| camera.shape),
            camera_placement,
        }
    }
}

fn check_pointer(
    job: &mut Job,
    shared: &Shared,
    tracker: Option<&Tracker>,
    source: &mut dyn FrameSource,
) {
    if !job.config.write_sidecar
        || job.config.show_cursor
        || tracker.is_some_and(|t| !t.is_finished())
    {
        return;
    }
    // Only do this once, even on a failed graphics call. A later encoding
    // error must not destroy the playable fragments already written.
    job.config.show_cursor = true;
    shared.bake_overlays.store(true, Ordering::Release);
    match source.restore_cursor() {
        Ok(()) => shared.warn(
            "The editable pointer is unavailable. The cursor will be recorded directly.".into(),
        ),
        Err(error) => shared.warn(format!("Windows could not restore the cursor: {error:#}")),
    }
}

fn start_inputs(job: &Job, shared: &Shared, effects: &Arc<Mutex<Effects>>) -> Inputs {
    let config = &job.config;
    let region = job.region;
    let scope = RecordingScope::new(config, region);

    let sidecar = config
        .write_sidecar
        .then(|| SidecarWriter::new(&job.video, shared.timeline.clone(), (region.x, region.y)));
    let (hooks, elevated, receive) = if scope.clicks || scope.shortcuts {
        let (send, receive) = std::sync::mpsc::channel();
        let local = send.clone();
        let hooks = Hooks::start(scope.clicks, scope.keyboard, move |input| {
            let _ = local.send(input);
        })
        .inspect_err(|error| {
            shared.warn(format!("Clicks and shortcuts are incomplete: {error:#}"));
        })
        .ok();
        let elevated = scope.subscribe(send);
        (hooks, elevated, Some(receive))
    } else {
        (None, None, None)
    };
    let poll_buttons = hooks.is_none();
    let tracker = sidecar.and_then(|sidecar| {
        sidecar
            .and_then(|sidecar| {
                Tracker::start(
                    sidecar,
                    poll_buttons,
                    (!config.show_cursor).then_some(region),
                )
            })
            .inspect_err(|error| {
                shared.warn(format!("The pointer data was not saved: {error:#}"));
            })
            .ok()
    });
    if let Some(receive) = receive {
        let to_tracker = tracker.as_ref().and_then(Tracker::sender);
        let (config, effects, shared) = (config.clone(), effects.clone(), shared.clone());
        let mut recent = (hooks.is_some() && elevated.is_some()).then(RecentInputs::default);
        // Ends when both input sources have been dropped.
        let _ = std::thread::Builder::new()
            .name("winshot effects".into())
            .spawn(move || {
                for input in receive {
                    if recent.as_mut().is_some_and(|seen| seen.duplicate(&input)) {
                        continue;
                    }
                    // Never let a shortcut or click from a pause appear in
                    // the first baked frame after resuming.
                    if lock(&shared.timeline).media(input.time).is_none()
                        && !matches!(input.event, InputEvent::Modifiers(_))
                    {
                        continue;
                    }
                    let fallback = shared.bake_overlays.load(Ordering::Acquire);
                    let mut highlight = config.highlight_clicks;
                    if let Some((preview, clicks)) = shared.preview.get() {
                        let _ = preview.try_send(input.clone());
                        highlight |= fallback && *clicks;
                    }
                    let drawn = match &input.event {
                        InputEvent::Click {
                            x,
                            y,
                            button: 1 | 2,
                        } if highlight => {
                            lock(&effects).click(input.time, x - region.x, y - region.y);
                            true
                        }
                        _ if config.show_shortcuts || (fallback && config.record_shortcuts) => {
                            lock(&effects).keystroke(
                                input.time,
                                &input.event,
                                config.show_all_keystrokes,
                            )
                        }
                        _ => false,
                    };
                    if drawn {
                        shared.wake();
                    }
                    if let Some(tracker) = &to_tracker
                        && input.for_tracker(&config, poll_buttons)
                    {
                        let _ = tracker.send(input);
                    }
                }
            });
    }

    Inputs {
        audio: Vec::new(),
        elevated,
        hooks,
        tracker,
        camera: None,
    }
}

fn start_camera(
    job: &Job,
    shared: &Shared,
    effects: &Arc<Mutex<Effects>>,
    preview: Option<crate::WebcamPreview>,
    cancel: &crate::StartCancellation,
) -> Option<Camera> {
    job.config.webcam.clone().and_then(|camera| {
        let output = match camera.output {
            WebcamOutput::Baked => webcam::Output::Effects(effects.clone()),
            WebcamOutput::SeparateFile => {
                webcam::Output::File(webcam::separate_file(&camera, &job.video)?)
            }
        };
        Camera::start(
            camera,
            output,
            job.region,
            shared.clone(),
            preview,
            cancel.clone(),
        )
        .inspect_err(|error| shared.warn(format!("The camera was not recorded: {error:#}")))
        .ok()
    })
}

/// Turns a panic in the recording thread into an error.
pub fn join<T>(thread: std::thread::JoinHandle<T>) -> Result<T> {
    thread
        .join()
        .map_err(|_| anyhow!("the recording stopped unexpectedly"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    #[derive(Default)]
    struct SyntheticSource(usize);
    impl FrameSource for SyntheticSource {
        fn gpu(&self) -> Option<&crate::gpu::Gpu> {
            None
        }
        fn start(&mut self, _: Arc<dyn Notify>, _: &crate::StartCancellation) -> Result<()> {
            unreachable!()
        }
        fn restore_cursor(&mut self) -> Result<()> {
            self.0 += 1;
            Ok(())
        }
        fn latest(&mut self, _: &mut Canvas) -> Result<Option<i64>> {
            unreachable!()
        }
    }

    #[test]
    fn loss_of_pointer_tracking_restores_the_baked_cursor_only_once() {
        let mut job = Job {
            config: Config {
                show_cursor: false,
                write_sidecar: true,
                ..Default::default()
            },
            video: PathBuf::new(),
            region: Region {
                x: 0,
                y: 0,
                width: 48,
                height: 32,
            },
            scale: 1.,
        };
        let shared = Shared::new(sync_channel(1).0);
        let mut source = SyntheticSource::default();
        check_pointer(&mut job, &shared, None, &mut source);
        check_pointer(&mut job, &shared, None, &mut source);
        assert_eq!(source.0, 1);
        assert!(job.config.show_cursor && shared.bake_overlays.load(Ordering::Acquire));
        assert_eq!(lock(&shared.warnings).len(), 1);
        job.config.show_cursor = false;
        job.config.write_sidecar = false;
        check_pointer(&mut job, &shared, None, &mut source);
        assert_eq!(source.0, 1);
    }
}
