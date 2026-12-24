//! Opt-in camera preview. No recorder, audio capture or file writer is created.
//! Media Foundation delivers one asynchronous sample at a time. A stop signal
//! can wake the worker even when the device has stopped sending frames.

use super::{FrameFormat, Reader, VIDEO};
use crate::{
    Webcam, WebcamShape, clock::lock, effects::bubble, mf::MediaFoundation, pixels::Bitmap,
};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Win32::Media::MediaFoundation::{
        IMFMediaEvent, IMFSample, IMFSourceReaderCallback, IMFSourceReaderCallback_Impl,
    },
    core::{HRESULT, Ref, implement},
};

/// A square of premultiplied RGBA pixels for setup or live recording.
pub struct WebcamPreviewFrame {
    pub side: usize,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Appearance {
    pub(super) side: usize,
    shape: WebcamShape,
    mirror: bool,
}

impl From<&Webcam> for Appearance {
    fn from(camera: &Webcam) -> Self {
        Self {
            side: camera.size.clamp(2, 640) as usize,
            shape: camera.shape,
            mirror: camera.mirror,
        }
    }
}

impl Appearance {
    pub(super) fn render(self, source: &Bitmap) -> WebcamPreviewFrame {
        let mut image = source.cover(self.side, self.side, self.mirror);
        bubble(&mut image, self.shape);
        for pixel in image.data.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        WebcamPreviewFrame {
            side: self.side,
            rgba: image.data,
        }
    }
}

struct State {
    appearance: Appearance,
    latest: Option<WebcamPreviewFrame>,
}

pub(super) enum Event {
    Sample(Result<Option<Bitmap>>),
    Stop,
    Flushed,
}

/// Starts only when explicitly requested by the recording setup UI. Use
/// [Self::stop] then poll [Self::poll_finished] before opening the recorder.
pub struct WebcamPreview {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    events: Sender<Event>,
    worker: Option<JoinHandle<Result<()>>>,
}

impl WebcamPreview {
    /// Open only the selected camera. A missing saved ID does not silently
    /// fall back to a different device.
    pub fn start(camera: &Webcam) -> Result<Self> {
        let state = Arc::new(Mutex::new(State {
            appearance: camera.into(),
            latest: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (events, wait) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("Winshot camera preview".into())
            .spawn({
                let (state, stop, events) = (state.clone(), stop.clone(), events.clone());
                let device = camera.device.clone();
                move || run(device.as_deref(), state, stop, events, wait)
            })?;
        Ok(Self {
            state,
            stop,
            events,
            worker: Some(worker),
        })
    }

    /// Update sizing and mirroring without reopening the camera. At most one
    /// processed frame is retained for the UI.
    pub fn take_frame(&self, camera: &Webcam) -> Option<WebcamPreviewFrame> {
        let mut state = lock(&self.state);
        let appearance = camera.into();
        if appearance != state.appearance {
            state.appearance = appearance;
            state.latest = None;
        }
        state.latest.take()
    }

    /// Signal shutdown and discard any pending frame without blocking the UI.
    pub fn stop(&self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            let _ = self.events.send(Event::Stop);
            lock(&self.state).latest = None;
        }
    }

    /// Joins exactly once after shutdown or a device error. Returns None
    /// while the worker is still running, and after its result was consumed.
    pub fn poll_finished(&mut self) -> Option<Result<()>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        let worker = self.worker.take()?;
        Some(
            worker
                .join()
                .unwrap_or_else(|_| Err(anyhow!("Camera preview stopped unexpectedly"))),
        )
    }
}

impl Drop for WebcamPreview {
    fn drop(&mut self) {
        self.stop();
        // Back, Escape and window close can arrive during slow camera
        // activation. Only the transition to recording waits for completion.
        if let Some(worker) = self.worker.take() {
            let _ = thread::Builder::new()
                .name("Winshot camera cleanup".into())
                .spawn(move || {
                    let _ = worker.join();
                });
        }
    }
}

#[implement(IMFSourceReaderCallback)]
struct Callback {
    events: Sender<Event>,
    format: Arc<OnceLock<FrameFormat>>,
    stop: Arc<AtomicBool>,
}

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _: u32,
        flags: u32,
        _: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        if !self.stop.load(Ordering::Acquire) {
            // Do not send COM interfaces to another apartment. Copy only
            // the pixels while the borrowed sample is valid.
            let picture = (|| -> Result<Option<Bitmap>> {
                status.ok().context("The camera was disconnected")?;
                self.format
                    .get()
                    .context("Camera format is unavailable")?
                    .picture(flags, sample.as_ref())
            })();
            let _ = self.events.send(Event::Sample(picture));
        }
        Ok(())
    }
    fn OnFlush(&self, _: u32) -> windows::core::Result<()> {
        let _ = self.events.send(Event::Flushed);
        Ok(())
    }
    fn OnEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

fn run(
    device: Option<&str>,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    events: Sender<Event>,
    wait: Receiver<Event>,
) -> Result<()> {
    let mut last = None;
    stream(device, stop.clone(), events, wait, |source| {
        if last.is_some_and(|time: Instant| time.elapsed() < Duration::from_millis(28)) {
            return Ok(());
        }
        last = Some(Instant::now());
        let appearance = lock(&state).appearance;
        let image = appearance.render(&source);
        let mut state = lock(&state);
        if !stop.load(Ordering::Acquire) && state.appearance == appearance {
            state.latest = Some(image);
        }
        Ok(())
    })
}

/// One outstanding sample per camera, shared by the setup and recording paths.
/// A stop signal wakes the wait even if an unplugged driver stops responding.
pub(super) fn stream(
    device: Option<&str>,
    stop: Arc<AtomicBool>,
    events: Sender<Event>,
    wait: Receiver<Event>,
    mut consume: impl FnMut(Bitmap) -> Result<()>,
) -> Result<()> {
    let _media = MediaFoundation::new()?;
    let format = Arc::new(OnceLock::new());
    let callback: IMFSourceReaderCallback = Callback {
        events,
        format: format.clone(),
        stop: stop.clone(),
    }
    .into();
    let Some(camera) = Reader::open(device, &callback, &stop)? else {
        return Ok(());
    };
    let _ = format.set(camera.format);
    // Some disconnected sources keep sending stream ticks with no sample.
    // Only an actual image should extend the timeout.
    const FRAME_TIMEOUT: Duration = Duration::from_secs(8);
    let mut deadline = Instant::now() + FRAME_TIMEOUT;
    while !stop.load(Ordering::Acquire) {
        if Instant::now() >= deadline {
            bail!("The camera did not send a frame");
        }
        // All output pointers must be null for an asynchronous source reader.
        unsafe { camera.reader.ReadSample(VIDEO, 0, None, None, None, None) }
            .context("The camera stream could not start")?;
        let picture = match wait.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Event::Sample(sample)) => sample?,
            Ok(Event::Stop | Event::Flushed) => break,
            Err(_) => bail!("The camera did not send a frame"),
        };
        let Some(source) = picture else {
            continue;
        };
        deadline = Instant::now() + FRAME_TIMEOUT;
        if stop.load(Ordering::Acquire) {
            break;
        }
        consume(source)?;
    }
    if unsafe { camera.reader.Flush(VIDEO) }.is_ok() {
        let deadline = Instant::now() + Duration::from_millis(350);
        while let Ok(event) = wait.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            if matches!(event, Event::Flushed) {
                break;
            }
        }
    }
    // Reader::drop calls Shutdown on this thread before poll_finished can
    // report success on the UI thread.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Bitmap {
        let mut data = Vec::new();
        for _ in 0..60 {
            for x in 0..100 {
                data.extend_from_slice(&[25, 85, x, 0]);
            }
        }
        Bitmap {
            width: 100,
            height: 60,
            data,
        }
    }

    #[test]
    fn setup_uses_recording_crop_mirror_shape_and_channel_order() {
        for shape in [WebcamShape::Circle, WebcamShape::RoundedRect] {
            for mirror in [true, false] {
                let drawing = Appearance {
                    side: 60,
                    shape,
                    mirror,
                }
                .render(&picture());
                assert_eq!(drawing.side, 60);
                let center = (30 * 60 + 25) * 4;
                assert_eq!(
                    &drawing.rgba[center..center + 4],
                    &[if mirror { 54 } else { 45 }, 85, 25, 255]
                );
                assert_eq!(&drawing.rgba[..4], &[0; 4]);
                let edge = (8 * 60 + 8) * 4 + 3;
                if shape == WebcamShape::Circle {
                    assert!(drawing.rgba[edge] < 255);
                } else {
                    assert_eq!(drawing.rgba[edge], 255);
                }
            }
        }
    }

    #[test]
    fn setup_keeps_only_one_image_and_cancellation_wakes_a_silent_source() {
        let camera = Webcam {
            size: 60,
            ..Default::default()
        };
        let appearance = Appearance::from(&camera);
        let state = Arc::new(Mutex::new(State {
            appearance,
            latest: Some(appearance.render(&picture())),
        }));
        let (events, wait) = mpsc::channel();
        let (quit, done) = mpsc::channel();
        let worker = thread::spawn(move || {
            assert!(matches!(wait.recv(), Ok(Event::Stop)));
            quit.send(()).unwrap();
            Ok(())
        });
        let mut preview = WebcamPreview {
            state,
            stop: Arc::new(AtomicBool::new(false)),
            events,
            worker: Some(worker),
        };
        assert!(preview.poll_finished().is_none());
        assert!(preview.take_frame(&camera).is_some());
        assert!(preview.take_frame(&camera).is_none());
        lock(&preview.state).latest = Some(appearance.render(&picture()));
        preview.stop();
        preview.stop();
        assert!(preview.take_frame(&camera).is_none());
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while preview.poll_finished().transpose().unwrap().is_none() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(preview.worker.is_none());
    }
}
