//! Synthetic media for tests. Nothing here touches the screen, microphone or camera.

use crate::{clock::SECOND, pcm::Pcm};
use std::path::PathBuf;

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("winshot-recording-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Four colour bars, rotated by `step`, as tightly packed BGRA.
pub fn bars(width: usize, height: usize, step: usize) -> Vec<u8> {
    const COLOURS: [[u8; 4]; 4] = [
        [40, 40, 200, 255],
        [40, 180, 40, 255],
        [200, 80, 40, 255],
        [220, 220, 220, 255],
    ];
    (0..height)
        .flat_map(|_| 0..width)
        .flat_map(|x| COLOURS[(x * 4 / width + step) % 4])
        .collect()
}

pub fn tone(start: i64, length: i64, channels: usize) -> Pcm {
    let count = length * 48_000 / SECOND;
    let samples = (0..count)
        .flat_map(|i| {
            let phase = (start as f64 / SECOND as f64 + i as f64 / 48_000.0) * 440.0;
            let value = (phase * std::f64::consts::TAU).sin() * 8000.0;
            std::iter::repeat_n(value as i16, channels)
        })
        .collect();
    Pcm {
        start,
        channels,
        samples,
    }
}
