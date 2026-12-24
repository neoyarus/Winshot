//! A recorder-owned camera stream with a lightweight, cloneable UI handle.

use super::preview::{Appearance, Event, WebcamPreviewFrame};
use crate::{
    CameraPlacement, Region, Webcam, WebcamOutput,
    clock::{self, SECOND, Timeline, lock},
    pixels::Bitmap,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MAX_PLACEMENTS: usize = 50_000;
const MAX_PREVIEW_SIDE: u32 = 640;

/// The camera already open for a recording. Cloning this handle neither opens
/// another device nor keeps the recording alive. All coordinates are physical pixels.
#[derive(Clone)]
pub struct LiveCamera(Arc<State>);

struct State {
    region: Region,
    timeline: Arc<Mutex<Timeline>>,
    position: Mutex<Position>,
    preview: Mutex<Option<WebcamPreviewFrame>>,
    stop: Arc<AtomicBool>,
    events: Sender<Event>,
}

struct Position {
    initial: Region,
    current: Region,
    // Empty for baked recordings.
    track: Vec<CameraPlacement>,
}

impl LiveCamera {
    pub(super) fn new(
        config: &Webcam,
        region: Region,
        timeline: Arc<Mutex<Timeline>>,
        events: Sender<Event>,
    ) -> Self {
        let frame = config.frame(region.width, region.height);
        let track = match config.output {
            WebcamOutput::Baked => Vec::new(),
            WebcamOutput::SeparateFile => vec![placement(region, frame, 0.)],
        };
        Self(Arc::new(State {
            region,
            timeline,
            position: Mutex::new(Position {
                initial: frame,
                current: frame,
                track,
            }),
            preview: Mutex::new(None),
            stop: Arc::default(),
            events,
        }))
    }

    /// Effective recording rectangle on the virtual desktop.
    pub fn region(&self) -> Region {
        self.0.region
    }

    /// Current bubble relative to the recording rectangle's top left.
    pub fn frame(&self) -> Region {
        lock(&self.0.position).current
    }

    /// Move or resize the bubble. Its shorter side determines the requested
    /// square size. The complete square stays inside the recording.
    pub fn set_frame(&self, frame: Region) {
        self.set_at(frame, clock::now());
    }

    fn set_at(&self, frame: Region, host: i64) {
        let region = self.region();
        let side = frame
            .width
            .min(frame.height)
            .clamp(2, 4096)
            .min(region.width)
            .min(region.height);
        let inside = |value: i32, extent: u32| {
            value.clamp(0, i32::try_from(extent - side).unwrap_or(i32::MAX))
        };
        let next = Region {
            x: inside(frame.x, region.width),
            y: inside(frame.y, region.height),
            width: side,
            height: side,
        };
        let mut position = lock(&self.0.position);
        if self.is_finished() || position.current == next {
            return;
        }
        position.current = next;
        if position.track.is_empty() {
            return;
        }
        // During a pause duration stays at its boundary. Several drags there
        // become one sample at the point where playback resumes.
        let time = lock(&self.0.timeline).duration(host) as f64 / SECOND as f64;
        if time == 0. && position.track.len() == 1 {
            position.initial = next;
        }
        let track = &mut position.track;
        let last = *track.last().unwrap();
        if time <= last.t || (track.len() > 1 && time - last.t < 1. / 60.) {
            *track.last_mut().unwrap() = placement(region, next, last.t);
            return;
        }
        if track.len() == MAX_PLACEMENTS {
            // Thin earlier moves in place instead of dropping the end of a
            // long recording. Keep both the origin and most recent position.
            let mut index = 0;
            track.retain(|_| {
                let keep = index % 2 == 0 || index == MAX_PLACEMENTS - 1;
                index += 1;
                keep
            });
        }
        track.push(placement(region, next, time));
    }

    /// Take the latest masked and mirrored preview. There is only one slot
    /// shared by all clones. Slow consumers never hold up the encoder.
    pub fn take_preview(&self) -> Option<WebcamPreviewFrame> {
        let mut latest = lock(&self.0.preview);
        if self.is_finished() {
            None
        } else {
            latest.take()
        }
    }

    /// True once recording stops or the camera fails, even if the screen
    /// recording can continue without the camera.
    pub fn is_finished(&self) -> bool {
        self.0.stop.load(Ordering::Acquire)
    }

    pub(super) fn stopped(&self) -> Arc<AtomicBool> {
        self.0.stop.clone()
    }

    pub(crate) fn stop(&self) {
        if !self.0.stop.swap(true, Ordering::AcqRel) {
            let _ = self.0.events.send(Event::Stop);
            lock(&self.0.preview).take();
        }
    }

    pub(crate) fn take_placement(&self) -> (Region, Vec<CameraPlacement>) {
        let mut position = lock(&self.0.position);
        (position.initial, std::mem::take(&mut position.track))
    }

    fn publish(&self, frame: WebcamPreviewFrame) {
        let mut latest = lock(&self.0.preview);
        if !self.is_finished() {
            *latest = Some(frame);
        }
    }
}

fn placement(region: Region, frame: Region, t: f64) -> CameraPlacement {
    CameraPlacement {
        t,
        x: (f64::from(frame.x) + f64::from(frame.width) / 2.) / f64::from(region.width),
        y: (f64::from(frame.y) + f64::from(frame.height) / 2.) / f64::from(region.height),
        s: f64::from(frame.width) / f64::from(region.width.min(region.height)),
    }
}

/// A zero-capacity channel lets the preview worker take a frame only when
/// idle. No queue of camera-resolution images builds up behind a slow UI.
pub(super) struct PreviewTap {
    sender: Option<SyncSender<Arc<Bitmap>>>,
    worker: Option<JoinHandle<()>>,
}

impl PreviewTap {
    pub(super) fn start(live: LiveCamera, config: &Webcam) -> std::io::Result<Self> {
        let (sender, wait) = mpsc::sync_channel::<Arc<Bitmap>>(0);
        let mut appearance = Appearance::from(config);
        let worker = thread::Builder::new()
            .name("Winshot live camera preview".into())
            .spawn(move || {
                let mut last = None;
                while let Ok(source) = wait.recv() {
                    if live.is_finished() {
                        break;
                    }
                    if last.is_some_and(|t: Instant| t.elapsed() < Duration::from_millis(28)) {
                        continue;
                    }
                    last = Some(Instant::now());
                    appearance.side = live.frame().width.clamp(2, MAX_PREVIEW_SIDE) as usize;
                    live.publish(appearance.render(&source));
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }

    pub(super) fn offer(&self, picture: &Arc<Bitmap>) {
        if let Some(sender) = &self.sender {
            let _ = sender.try_send(picture.clone());
        }
    }
}

impl Drop for PreviewTap {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
