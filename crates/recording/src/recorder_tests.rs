//! Whole recordings from synthetic frames. No screen, sound, camera or input is recorded.

use crate::{
    Config, Interrupted, Recorder, Region, clock,
    gpu::Gpu,
    screen::{Canvas, FrameSource, Notify},
    testing::{TempDir, bars},
    video_info,
};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const SIZE: (usize, usize) = (320, 180);

/// Shows a new pattern 60 times a second.
struct Pattern {
    gpu: Option<Gpu>,
    shown: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    /// Reports a lost screen after this many frames.
    lost_after: usize,
}

impl FrameSource for Pattern {
    fn restore_cursor(&mut self) -> Result<()> {
        Ok(())
    }
    fn gpu(&self) -> Option<&Gpu> {
        self.gpu.as_ref()
    }

    fn start(&mut self, notify: Arc<dyn Notify>, _: &crate::StartCancellation) -> Result<()> {
        let (shown, stop, lost_after) = (self.shown.clone(), self.stop.clone(), self.lost_after);
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if shown.fetch_add(1, Ordering::Relaxed) == lost_after {
                    notify.lost();
                }
                notify.frame();
                thread::sleep(Duration::from_millis(16));
            }
        });
        Ok(())
    }

    fn latest(&mut self, canvas: &mut Canvas) -> Result<Option<i64>> {
        let step = self.shown.load(Ordering::Relaxed) / 10;
        canvas.load_memory(&bars(SIZE.0, SIZE.1, step));
        Ok(Some(clock::now()))
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn config() -> Config {
    Config {
        // Off so that no input hook is installed.
        write_sidecar: false,
        hardware_encoder: false,
        ..Default::default()
    }
}

fn start(config: Config, path: PathBuf, gpu: bool, lost_after: usize) -> Result<Recorder> {
    Recorder::start_with(
        config,
        path,
        crate::StartCancellation::default(),
        None,
        Box::new(move |_| {
            let source = Pattern {
                gpu: gpu.then(Gpu::new).transpose()?,
                shown: Default::default(),
                stop: Default::default(),
                lost_after,
            };
            let region = Region {
                x: 0,
                y: 0,
                width: SIZE.0 as u32,
                height: SIZE.1 as u32,
            };
            Ok((region, 1.0, Box::new(source)))
        }),
    )
}

fn sleep(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

#[test]
fn cancellation_before_opening_capture_skips_the_source_and_output() {
    let dir = TempDir::new("cancel-before-start");
    let path = dir.file("new folder/take.mp4");
    let cancel = crate::StartCancellation::default();
    cancel.clone().cancel();
    let result = Recorder::start_with(
        config(),
        path.clone(),
        cancel,
        None,
        Box::new(|_| {
            panic!("Cancelled recordings must not open the source");
        }),
    );
    assert!(result.is_err());
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn cancellation_during_source_setup_skips_camera_audio_and_recording() {
    let dir = TempDir::new("cancel-during-start");
    let path = dir.file("take.mp4");
    let cancel = crate::StartCancellation::default();
    let stop = cancel.clone();
    let result = Recorder::start_with(
        Config {
            microphone: true,
            system_audio: true,
            webcam: Some(crate::Webcam::default()),
            ..config()
        },
        path.clone(),
        cancel,
        None,
        Box::new(move |_| {
            stop.cancel();
            let region = Region {
                x: 0,
                y: 0,
                width: 320,
                height: 180,
            };
            Ok((
                region,
                1.,
                Box::new(Pattern {
                    gpu: None,
                    shown: Default::default(),
                    stop: Default::default(),
                    lost_after: 0,
                }),
            ))
        }),
    );
    assert!(result.err().unwrap().to_string().contains("cancelled"));
    assert!(!path.exists());
}

#[test]
fn pausing_removes_time_from_the_file() {
    for gpu in [false, true] {
        let dir = TempDir::new(if gpu { "pause-gpu" } else { "pause" });
        let path = dir.file("new folder/take.mp4");
        let recorder = start(config(), path.clone(), gpu, usize::MAX).unwrap();
        sleep(700);
        recorder.pause();
        assert!(recorder.is_paused());
        let paused = recorder.elapsed();
        sleep(500);
        assert_eq!(recorder.elapsed(), paused);
        recorder.resume();
        sleep(500);
        assert!(!recorder.is_finished() && recorder.warnings().is_empty());
        let elapsed = recorder.elapsed();
        assert_eq!(recorder.stop().unwrap(), path);
        let length = video_info(&path).unwrap().duration;
        assert!(length.abs_diff(elapsed) < Duration::from_millis(120));
        assert!(length < Duration::from_millis(1500), "{length:?}");
        assert!(length > Duration::from_millis(1000), "{length:?}");
    }
}

#[test]
fn cancel_leaves_nothing_behind() {
    let dir = TempDir::new("cancel");
    let path = dir.file("take.mp4");
    let recorder = start(config(), path.clone(), false, usize::MAX).unwrap();
    sleep(200);
    recorder.cancel();
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        0
    );
}

#[test]
fn gif_recordings_leave_only_the_gif() {
    let dir = TempDir::new("gif");
    let path = dir.file("take.gif");
    let recorder = start(config(), path.clone(), false, usize::MAX).unwrap();
    sleep(600);
    let mut last = 0.0;
    recorder
        .stop_with_progress(|progress| last = progress)
        .unwrap();
    assert_eq!(last, 1.0);
    assert_eq!(&std::fs::read(&path).unwrap()[..6], b"GIF89a");
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn a_lost_screen_keeps_the_recording() {
    let dir = TempDir::new("lost");
    let path = dir.file("take.mp4");
    let recorder = start(config(), path.clone(), false, 30).unwrap();
    let limit = Instant::now() + Duration::from_secs(10);
    while !recorder.is_finished() && Instant::now() < limit {
        sleep(20);
    }
    assert!(recorder.is_finished());
    let error = recorder.stop().unwrap_err();
    let kept = error.downcast_ref::<Interrupted>().unwrap();
    assert_eq!(kept.path, path);
    assert!(kept.reason.contains("disconnected"), "{}", kept.reason);
    assert!(video_info(&path).unwrap().duration > Duration::from_millis(200));
}

#[test]
fn dropping_keeps_the_file_and_existing_files_are_safe() {
    let dir = TempDir::new("drop");
    let path = dir.file("take.mp4");
    let recorder = start(config(), path.clone(), false, usize::MAX).unwrap();
    sleep(300);
    drop(recorder);
    assert!(video_info(&path).is_ok());
    let before = std::fs::read(&path).unwrap();
    assert!(start(config(), path.clone(), false, usize::MAX).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let bad = Config { fps: 0, ..config() };
    assert!(start(bad, dir.file("bad.mp4"), false, usize::MAX).is_err());
}

#[test]
fn the_recorder_can_change_threads() {
    fn check<T: Send + Sync>() {}
    check::<Recorder>();
}
