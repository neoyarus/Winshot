//! Webcam capture with Media Foundation.

pub(crate) mod live;
pub(crate) mod preview;

use crate::{
    audio::Device,
    clock::{self, lock},
    config::{Quality, Region, Webcam, WebcamOutput},
    effects::{Effects, bubble},
    engine::Shared,
    mf::{self, MediaFoundation},
    pixels::Bitmap,
    writer::{Mp4Writer, Options},
};
use anyhow::{Context, Result, anyhow, bail};
use live::{LiveCamera, PreviewTap};
use preview::Event;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
use windows::Win32::{Media::MediaFoundation::*, System::Com::CoTaskMemFree};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const MAX_WIDTH: usize = 1280;

/// The connected cameras.
pub fn cameras() -> Result<Vec<Device>> {
    let _media = MediaFoundation::new()?;
    Ok(activations()?
        .iter()
        .filter_map(|camera| {
            let id = mf::string(
                camera,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            )?;
            let name = mf::string(camera, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_else(|| id.clone());
            Some(Device { id, name })
        })
        .collect())
}

fn activations() -> Result<Vec<IMFActivate>> {
    let attributes = mf::attributes(1)?;
    unsafe {
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&attributes, &mut list, &mut count)?;
        if list.is_null() {
            return Ok(Vec::new());
        }
        let devices = (0..count as usize)
            .filter_map(|i| list.add(i).read())
            .collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(devices)
    }
}

pub enum Output {
    Effects(Arc<Mutex<Effects>>),
    File(PathBuf),
}

/// Films on its own thread. Opening a camera can take seconds, so this never waits for it.
pub struct Camera {
    pub live: LiveCamera,
    thread: Option<JoinHandle<Result<bool>>>,
}

impl Camera {
    pub fn start(
        config: Webcam,
        output: Output,
        region: Region,
        shared: Shared,
        preview: Option<preview::WebcamPreview>,
        cancel: crate::StartCancellation,
    ) -> Result<Self> {
        let (events, wait) = mpsc::channel();
        let live = LiveCamera::new(&config, region, shared.timeline.clone(), events.clone());
        let mut session = Session {
            live: live.clone(),
            output,
            shared,
            partial: false,
        };
        let thread = thread::Builder::new()
            .name("winshot camera".into())
            .spawn(move || {
                if cancel.is_cancelled() {
                    return Ok(false);
                }
                let result = session.film(&config, events, wait, preview);
                if let Err(error) = &result {
                    session
                        .shared
                        .warn(format!("The camera was not recorded: {error:#}"));
                }
                result
            })?;
        Ok(Self {
            live,
            thread: Some(thread),
        })
    }

    /// Stops filming after the timeline stopped. True when a separate file was saved.
    pub fn finish(mut self) -> Result<bool> {
        self.live.stop();
        let thread = self.thread.take().context("the camera already stopped")?;
        thread
            .join()
            .map_err(|_| anyhow!("the camera thread stopped unexpectedly"))?
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.live.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Owns cleanup even when device activation fails or an encoder unwinds.
struct Session {
    live: LiveCamera,
    output: Output,
    shared: Shared,
    partial: bool,
}

impl Session {
    fn film(
        &mut self,
        config: &Webcam,
        events: mpsc::Sender<Event>,
        wait: mpsc::Receiver<Event>,
        preview: Option<preview::WebcamPreview>,
    ) -> Result<bool> {
        let tap = PreviewTap::start(self.live.clone(), config)
            .inspect_err(|error| {
                self.shared
                    .warn(format!("The live camera preview could not start: {error}"))
            })
            .ok();
        let mut file: Option<(Mp4Writer, usize, usize)> = None;
        let stopped = self.live.stopped();
        let mut consume = |picture| {
            let picture = Arc::new(picture);
            if let Some(tap) = &tap {
                tap.offer(&picture);
            }
            match &self.output {
                Output::Effects(effects) => self.bake(effects, config, &picture),
                Output::File(path) => {
                    let Some(time) = lock(&self.shared.timeline).media(clock::now()) else {
                        return Ok(());
                    };
                    if file.is_none() {
                        anyhow::ensure!(!path.exists(), "the separate camera file already exists");
                        self.partial = true;
                        file = Some(create_file(path, &picture)?);
                    }
                    let (writer, width, height) = file.as_mut().unwrap();
                    if !writer.is_behind() {
                        let picture = picture.cover(*width, *height, config.mirror);
                        writer.push_bgra(&picture.data, *width * 4, time)?;
                    }
                }
            }
            Ok(())
        };
        let result = if let Some(preview) = preview {
            preview.record(&stopped, &mut consume)
        } else {
            preview::stream(
                config.device.as_deref(),
                stopped,
                events,
                wait,
                &mut consume,
            )
        };
        self.live.stop();
        result?;
        let Some((writer, ..)) = file else {
            return Ok(false);
        };
        let end = lock(&self.shared.timeline).duration(clock::now());
        writer.finish(end)?;
        self.partial = false;
        Ok(true)
    }

    fn bake(&self, effects: &Mutex<Effects>, config: &Webcam, picture: &Bitmap) {
        let frame = self.live.frame();
        let side = frame.width as usize;
        let mut picture = picture.cover(side, side, config.mirror);
        bubble(&mut picture, config.shape);
        lock(effects).camera(Some((frame, picture)));
        // A static screen may not send a new frame while the bubble moves.
        self.shared.wake();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.live.stop();
        match &self.output {
            Output::Effects(effects) => {
                lock(effects).camera(None);
                self.shared.wake();
            }
            Output::File(path) if self.partial => {
                let _ = std::fs::remove_file(path);
            }
            _ => {}
        }
    }
}

fn create_file(path: &Path, picture: &Bitmap) -> Result<(Mp4Writer, usize, usize)> {
    let width = picture.width.min(MAX_WIDTH) & !1;
    let height = (picture.height * width / picture.width).max(2) & !1;
    let (w, h) = (width as u32, height as u32);
    let options = Options {
        width: w,
        height: h,
        fps: 30,
        quality: Quality::Medium,
        bitrate: Quality::Medium.bitrate(w, h, 30),
        hardware: false,
        microphone: false,
        system: false,
    };
    Ok((Mp4Writer::new(path, &options, None)?, width, height))
}

struct Reader {
    reader: IMFSourceReader,
    source: IMFMediaSource,
    format: FrameFormat,
}

#[derive(Clone, Copy)]
struct FrameFormat {
    width: usize,
    height: usize,
    stride: isize,
}

impl Reader {
    fn open(
        id: Option<&str>,
        callback: &IMFSourceReaderCallback,
        stop: &AtomicBool,
    ) -> Result<Option<Self>> {
        if stop.load(Ordering::Acquire) {
            return Ok(None);
        }
        let cameras = activations()?;
        let chosen = match id.filter(|id| !id.is_empty()) {
            Some(id) => cameras.iter().find(|camera| {
                mf::string(
                    camera,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                )
                .is_some_and(|found| found.eq_ignore_ascii_case(id))
            }),
            None => cameras.first(),
        }
        .context("no camera was found")?;
        if stop.load(Ordering::Acquire) {
            return Ok(None);
        }
        unsafe {
            let source: IMFMediaSource = chosen
                .ActivateObject()
                .context("the camera is in use or blocked by Windows privacy settings")?;
            if stop.load(Ordering::Acquire) {
                let _ = source.Shutdown();
                return Ok(None);
            }
            Self::configure(&source, callback)
                .map(Some)
                .inspect_err(|_| {
                    let _ = source.Shutdown();
                })
        }
    }

    fn configure(source: &IMFMediaSource, callback: &IMFSourceReaderCallback) -> Result<Self> {
        let attributes = mf::attributes(2)?;
        unsafe {
            attributes.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, callback)?;
            // Converts whatever the camera sends, such as MJPEG, to RGB.
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(source, &attributes)?;
            let best = (0..)
                .map_while(|i| reader.GetNativeMediaType(VIDEO, i).ok())
                .max_by_key(|kind| {
                    let size = kind.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                    let rate = kind.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
                    score(mf::unpack(size), mf::unpack(rate))
                })
                .context("the camera offers no video")?;
            reader.SetCurrentMediaType(VIDEO, None, &best)?;
            let (width, height) = mf::unpack(best.GetUINT64(&MF_MT_FRAME_SIZE)?);
            anyhow::ensure!(
                width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 64_000_000,
                "the camera returned an invalid frame size"
            );
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            output.SetUINT64(&MF_MT_FRAME_SIZE, mf::pack(width, height))?;
            reader
                .SetCurrentMediaType(VIDEO, None, &output)
                .context("this camera's video format is not supported")?;
            let stride = reader
                .GetCurrentMediaType(VIDEO)?
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or(width as isize * 4, |stride| stride as i32 as isize);
            Ok(Self {
                reader,
                source: source.clone(),
                format: FrameFormat {
                    width: width as usize,
                    height: height as usize,
                    stride,
                },
            })
        }
    }
}

impl FrameFormat {
    fn picture(self, flags: u32, sample: Option<&IMFSample>) -> Result<Option<Bitmap>> {
        let ended = MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0;
        if flags & ended as u32 != 0 {
            bail!("the camera was disconnected");
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            bail!("the camera changed its output format");
        }
        let Some(sample) = sample else {
            return Ok(None);
        };
        let row = self.width * 4;
        let data = mf::with_picture(sample, self.height, row, self.stride, |bytes, stride| {
            let mut data = Vec::with_capacity(row * self.height);
            for y in 0..self.height {
                let y = if stride < 0 { self.height - 1 - y } else { y };
                data.extend_from_slice(&bytes[y * stride.unsigned_abs()..][..row]);
            }
            data
        })?;
        Ok(Some(Bitmap {
            width: self.width,
            height: self.height,
            data,
        }))
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = unsafe { self.source.Shutdown() };
    }
}

/// Prefers 24 fps or more, then the size closest to 1280 x 720.
fn score((width, height): (u32, u32), (numerator, denominator): (u32, u32)) -> (bool, i64) {
    let fluent = numerator >= 24 * denominator.max(1);
    let pixels = i64::from(width) * i64::from(height);
    (fluent, -(pixels - 1280 * 720).abs())
}

pub fn separate_file(config: &Webcam, video: &Path) -> Option<PathBuf> {
    (config.output == WebcamOutput::SeparateFile)
        .then(|| crate::media::sibling(&video.with_extension("mp4"), "camera"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_session(output: Output, config: &Webcam) -> Session {
        let region = Region {
            x: -450,
            y: 100,
            width: 320,
            height: 240,
        };
        let shared = Shared::new(mpsc::sync_channel(8).0);
        let live = LiveCamera::new(config, region, shared.timeline.clone(), mpsc::channel().0);
        Session {
            live,
            output,
            shared,
            partial: false,
        }
    }

    #[test]
    fn live_baked_picture_follows_moves_and_disappears_on_device_failure() {
        let config = Webcam {
            size: 64,
            ..Webcam::default()
        };
        let effects = Arc::new(Mutex::new(Effects::new(320, 240, 1.)));
        let session = synthetic_session(Output::Effects(effects.clone()), &config);
        let live = session.live.clone();
        let source = Bitmap {
            width: 64,
            height: 64,
            data: [21, 60, 100, 255].repeat(64 * 64),
        };
        session.bake(&effects, &config, &source);
        let initial = lock(&effects).signature(1);
        let patch = lock(&effects).patches(1).pop().unwrap();
        assert_eq!((patch.x, patch.y, patch.image.width), (244, 164, 64));
        assert_eq!(&patch.image.data[..4], [0; 4]);
        live.set_frame(Region {
            x: 32,
            y: 27,
            width: 96,
            height: 96,
        });
        session.bake(&effects, &config, &source);
        assert_ne!(lock(&effects).signature(1), initial);
        let patch = lock(&effects).patches(1).pop().unwrap();
        assert_eq!(
            (patch.x, patch.y, patch.image.width, patch.image.height),
            (32, 27, 96, 96)
        );
        drop(session);
        assert!(live.is_finished());
        assert!(lock(&effects).patches(1).is_empty());
    }

    #[test]
    fn live_session_cleanup_removes_only_its_own_partial_output() {
        let dir = crate::testing::TempDir::new("live-camera-failure");
        let path = dir.file("clip.camera.mp4");
        let config = Webcam {
            output: WebcamOutput::SeparateFile,
            ..Webcam::default()
        };
        std::fs::write(&path, b"synthetic data").unwrap();
        // Device activation failed before the writer ever owned this file.
        let startup = synthetic_session(Output::File(path.clone()), &config);
        let live = startup.live.clone();
        drop(startup);
        assert!(live.is_finished() && path.exists());
        let mut interrupted = synthetic_session(Output::File(path.clone()), &config);
        let live = interrupted.live.clone();
        interrupted.partial = true;
        drop(interrupted);
        assert!(live.is_finished() && !path.exists());
    }

    #[test]
    fn prefers_fluent_hd_video() {
        let formats = [
            ((3840, 2160), (30, 1)),
            ((1280, 720), (10, 1)),
            ((1280, 720), (30, 1)),
            ((640, 480), (60, 1)),
        ];
        let best = formats.iter().max_by_key(|f| score(f.0, f.1)).unwrap();
        assert_eq!(*best, formats[2]);
    }

    #[test]
    fn listing_cameras_does_not_open_them() {
        if let Ok(cameras) = cameras() {
            assert!(cameras.iter().all(|camera| !camera.id.is_empty()));
        }
    }

    #[test]
    fn camera_file_sits_next_to_the_video() {
        let config = Webcam {
            output: WebcamOutput::SeparateFile,
            ..Default::default()
        };
        let path = separate_file(&config, Path::new("a/Take 1.2.mp4")).unwrap();
        assert_eq!(path, Path::new("a/Take 1.2.camera.mp4"));
    }
}
