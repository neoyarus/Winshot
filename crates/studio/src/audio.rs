//! The recording's sound: mapped through the edits, for both the speakers and the export.

use crate::media::{Media, Temp};
use crate::timing::TimeMap;
use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const RATE: usize = 48_000;
const WAVEFORM_WINDOW: usize = 1024 * 1024;

/// Decoded sound, kept in a temporary file so an hour of it does not fill the memory.
pub struct Track {
    // Fields drop in order: the file cannot be deleted while it is mapped.
    samples: memmap2::Mmap,
    file: Temp,
}

impl Track {
    #[cfg(all(test, windows))]
    pub fn silent_fixture(seconds: usize) -> Self {
        let file = Temp::new("silent.pcm").unwrap();
        let handle = std::fs::File::create_new(&file.0).unwrap();
        handle.set_len((seconds * RATE * 4) as u64).unwrap();
        drop(handle);
        let handle = std::fs::File::open(&file.0).unwrap();
        // SAFETY: a private fixture, never written while mapped.
        let samples = unsafe { memmap2::Mmap::map(&handle).unwrap() };
        Self { samples, file }
    }

    pub fn load(media: &Media, cancel: &AtomicBool) -> Result<Self> {
        Self::decode(media, None, cancel)
    }

    pub fn decode(media: &Media, track: Option<usize>, cancel: &AtomicBool) -> Result<Self> {
        let file = Temp::new("sound.pcm")?;
        media.extract_audio(&file.0, track, cancel)?;
        let handle = std::fs::File::open(&file.0)?;
        anyhow::ensure!(
            handle.metadata()?.len() > 0,
            "The recording's sound is empty."
        );
        // SAFETY: nothing else writes to this randomly named file while it exists.
        let samples = unsafe { memmap2::Mmap::map(&handle)? };
        Ok(Self { samples, file })
    }

    pub fn len(&self) -> usize {
        self.samples.len() / 4
    }

    fn frame(&self, i: usize) -> [f32; 2] {
        let Some(b) = self.samples.get(i * 4..i * 4 + 4) else {
            return [0.0; 2];
        };
        [
            i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
            i16::from_le_bytes([b[2], b[3]]) as f32 / 32_768.0,
        ]
    }

    fn at(&self, time: f64) -> [f32; 2] {
        let position = time.max(0.0) * RATE as f64;
        let i = position as usize;
        let f = (position - i as f64) as f32;
        let (a, b) = (self.frame(i), self.frame(i + 1));
        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
    }

    /// Write one bounded 16 kHz mono chunk for the Windows recognizer.
    pub fn write_speech(
        &self,
        path: &Path,
        start: usize,
        length: usize,
        cancel: &AtomicBool,
    ) -> Result<()> {
        const STEP: usize = RATE / 16_000;
        let frames = self.len().saturating_sub(start).min(length).div_ceil(STEP);
        wav_at_rate(path, frames, 1, 16_000, |sink| {
            for i in 0..frames {
                if i % 16_000 == 0 {
                    crate::media::check(cancel)?;
                }
                let sum: f32 = (0..STEP)
                    .map(|k| self.frame(start + i * STEP + k))
                    .map(|s| s[0] + s[1])
                    .sum();
                sink.write_all(&((sum / (2 * STEP) as f32 * 32_767.0) as i16).to_le_bytes())?;
            }
            Ok(())
        })
    }

    /// The loudest sample in each of `count` equal parts of `duration` seconds, from 0 to 1.
    pub fn peaks(&self, count: usize, duration: f64, cancel: &AtomicBool) -> Result<Vec<f32>> {
        // Scanning the playback mapping would leave the whole recording resident.
        let file = std::fs::File::open(&self.file.0)?;
        let mut window = None;
        let part = (duration * RATE as f64 / count as f64).max(1.0);
        let mut peaks = Vec::with_capacity(count);
        for i in 0..count {
            let mut next = (i as f64 * part) as usize;
            let end = (((i + 1) as f64 * part) as usize).min(self.len());
            let mut peak = 0;
            while next < end {
                let first = next / WAVEFORM_WINDOW * WAVEFORM_WINDOW;
                if window.as_ref().is_none_or(|(start, _)| *start != first) {
                    crate::media::check(cancel)?;
                    // SAFETY: the private PCM file is the same one held by the playback mapping.
                    let mapped = unsafe {
                        memmap2::MmapOptions::new()
                            .offset(first as u64 * 4)
                            .len((self.len() - first).min(WAVEFORM_WINDOW) * 4)
                            .map(&file)?
                    };
                    window = Some((first, mapped));
                }
                let samples = &window.as_ref().unwrap().1;
                let stop = end.min(first + WAVEFORM_WINDOW);
                for frame in samples[(next - first) * 4..(stop - first) * 4]
                    .chunks_exact(4)
                    .step_by(3)
                {
                    let left = i16::from_le_bytes([frame[0], frame[1]]).unsigned_abs();
                    let right = i16::from_le_bytes([frame[2], frame[3]]).unsigned_abs();
                    peak = peak.max(left).max(right);
                }
                next += (stop - next).div_ceil(3) * 3;
            }
            peaks.push(f32::from(peak) / 32_768.0);
        }
        let loudest = peaks.iter().fold(0.05f32, |a, b| a.max(*b));
        peaks.iter_mut().for_each(|p| *p = (*p / loudest).sqrt());
        Ok(peaks)
    }
}

/// The sound of the edited video.
pub struct Mixer {
    track: Arc<Track>,
    map: TimeMap,
}

impl Mixer {
    pub fn new(track: Arc<Track>, map: TimeMap) -> Self {
        Self { track, map }
    }

    pub fn at(&self, time: f64) -> [f32; 2] {
        /// Long enough to avoid a click where two moments are joined, too short to hear.
        const FADE: f64 = 0.003;
        let Some(piece) = self.map.pieces.get(self.map.index_at(time)) else {
            return [0.0; 2];
        };
        if piece.factor == 0.0 || time < 0.0 || time >= piece.out_end {
            return [0.0; 2];
        }
        let source = piece.src_start + (time - piece.out_start) * piece.factor;
        // Averaging what a fast section skips keeps it from turning into noise.
        let taps = piece.factor.ceil() as usize;
        let mut sum = [0.0; 2];
        for i in 0..taps {
            let s = self
                .track
                .at(source + i as f64 * piece.factor / (taps * RATE) as f64);
            (0..2).for_each(|c| sum[c] += s[c]);
        }
        let gain = ((time - piece.out_start).min(piece.out_end - time) / FADE).min(1.0) as f32
            / taps as f32;
        let index = self.map.index_at(time);
        let seamless = |a: usize, b: usize| {
            matches!((self.map.pieces.get(a), self.map.pieces.get(b)),
                (Some(a), Some(b)) if a.factor > 0.0 && b.factor > 0.0 && (a.src_end() - b.src_start).abs() < 1e-6)
        };
        let near_start = time - piece.out_start < piece.out_end - time;
        let joined = if near_start {
            index > 0 && seamless(index - 1, index)
        } else {
            seamless(index, index + 1)
        };
        let gain = if joined { 1.0 / taps as f32 } else { gain };
        sum.map(|v| v * gain)
    }

    /// Writes the whole edited sound to a WAV file.
    pub fn write(&self, path: &Path, cancel: &AtomicBool) -> Result<()> {
        let frames = (self.map.duration() * RATE as f64).round() as usize;
        write_wav(path, frames, 2, |sink| {
            for i in 0..frames {
                if i % RATE == 0 {
                    crate::media::check(cancel)?;
                }
                for v in self.at(i as f64 / RATE as f64) {
                    sink.write_all(&((v.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())?;
                }
            }
            Ok(())
        })
    }
}

pub fn write_wav(
    path: &Path,
    frames: usize,
    channels: u16,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    wav_at_rate(path, frames, channels, RATE as u32, write)
}

pub fn wav_at_rate(
    path: &Path,
    frames: usize,
    channels: u16,
    rate: u32,
    write: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    let mut sink = BufWriter::with_capacity(1 << 20, std::fs::File::create(path)?);
    let align = channels as u32 * 2;
    // A WAV header holds 32 bit sizes. FFmpeg reads to the end of the file past that.
    let bytes = u32::try_from(frames as u64 * align as u64).unwrap_or(u32::MAX - 36);
    sink.write_all(b"RIFF")?;
    sink.write_all(&(bytes + 36).to_le_bytes())?;
    sink.write_all(b"WAVEfmt \x10\0\0\0\x01\0")?;
    sink.write_all(&channels.to_le_bytes())?;
    sink.write_all(&rate.to_le_bytes())?;
    sink.write_all(&(rate * align).to_le_bytes())?;
    sink.write_all(&(align as u16).to_le_bytes())?;
    sink.write_all(b"\x10\0data")?;
    sink.write_all(&bytes.to_le_bytes())?;
    write(&mut sink)?;
    sink.flush().context("Could not write the sound")
}

struct Output {
    mixer: Option<Arc<Mixer>>,
    position: f64,
    /// The output time of a sample and the moment it leaves the speakers.
    heard: Option<(f64, Instant)>,
    failed: bool,
}

/// Plays a mixer. The speakers set the pace, so the picture follows what is heard.
pub struct Speaker {
    output: Arc<Mutex<Output>>,
    _stream: cpal::Stream,
}

impl Speaker {
    pub fn play(mixer: Arc<Mixer>, from: f64) -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .context("There is no sound output.")?;
        let supported = device.default_output_config()?;
        anyhow::ensure!(
            supported.sample_format() == cpal::SampleFormat::F32,
            "Unsupported sound output"
        );
        let config = supported.config();
        let channels = config.channels as usize;
        let step = 1.0 / config.sample_rate.0 as f64;
        let output = Arc::new(Mutex::new(Output {
            mixer: Some(mixer),
            position: from,
            heard: None,
            failed: false,
        }));
        let (shared, failed) = (output.clone(), output.clone());
        let stream = device.build_output_stream(
            &config,
            move |data: &mut [f32], info| {
                data.fill(0.0);
                let Ok(mut output) = shared.lock() else {
                    return;
                };
                let time = info.timestamp();
                let delay = time
                    .playback
                    .duration_since(&time.callback)
                    .unwrap_or(Duration::ZERO);
                output.heard = Some((output.position, Instant::now() + delay));
                let mixer = output.mixer.clone();
                for frame in data.chunks_exact_mut(channels) {
                    if let Some(mixer) = &mixer {
                        let [left, right] = mixer.at(output.position);
                        if channels == 1 {
                            frame[0] = (left + right) / 2.0;
                        } else {
                            (frame[0], frame[1]) = (left, right);
                        }
                    }
                    output.position += step;
                }
            },
            move |_| {
                if let Ok(mut output) = failed.lock() {
                    output.failed = true;
                }
            },
            None,
        )?;
        stream.play()?;
        Ok(Self {
            output,
            _stream: stream,
        })
    }

    /// Silences or changes the sound without stopping the clock.
    pub fn set_mixer(&self, mixer: Option<Arc<Mixer>>) {
        self.output.lock().unwrap().mixer = mixer;
    }

    /// The output time being heard now. `None` once the device is gone.
    pub fn time(&self) -> Option<f64> {
        let output = self.output.lock().unwrap();
        if output.failed {
            return None;
        }
        Some(match output.heard {
            Some((position, at)) => {
                let now = Instant::now();
                position + now.saturating_duration_since(at).as_secs_f64()
                    - at.saturating_duration_since(now).as_secs_f64()
            }
            None => output.position,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::testing::{NEVER, video};
    use crate::model::{Cut, Look, Project, Speed};
    use std::io::{Seek, SeekFrom};

    #[test]
    fn waveform_keeps_its_sampling_phase_across_a_mapping_boundary() {
        let file = Temp::new("peaks.pcm").unwrap();
        let mut handle = std::fs::File::create_new(&file.0).unwrap();
        let length = WAVEFORM_WINDOW + 8;
        handle.set_len(length as u64 * 4).unwrap();
        for (frame, value) in [
            (0, 8192i16),
            (WAVEFORM_WINDOW - 1, 8192i16),
            (WAVEFORM_WINDOW, i16::MIN),
            (WAVEFORM_WINDOW + 2, -16384),
        ] {
            handle.seek(SeekFrom::Start(frame as u64 * 4 + 2)).unwrap();
            handle.write_all(&value.to_le_bytes()).unwrap();
        }
        drop(handle);
        let handle = std::fs::File::open(&file.0).unwrap();
        // SAFETY: fixture writing has ended and the file is private.
        let samples = unsafe { memmap2::Mmap::map(&handle).unwrap() };
        let track = Track { samples, file };
        let duration = (length as f64 + 6.25) / RATE as f64;
        assert_eq!(
            track.peaks(2, duration, &NEVER).unwrap(),
            [0.5f32.sqrt(), 1.0]
        );
        let cancel = AtomicBool::new(true);
        assert!(crate::export::was_cancelled(
            &track.peaks(2, duration, &cancel).unwrap_err()
        ));
    }

    #[test]
    fn sound_follows_the_edits() {
        let file = video(4);
        let media = Media::open(&file.0).unwrap();
        let track = Arc::new(Track::load(&media, &NEVER).unwrap());
        assert!((track.len() as f64 / RATE as f64 - 4.0).abs() < 0.1);
        let peaks = track.peaks(4, 4.0, &NEVER).unwrap();
        assert!(
            peaks[1] > 0.9 && peaks[0] < 0.2 && peaks[3] < 0.2,
            "{peaks:?}"
        );

        // The tone plays from 1 s to 2 s. Cut the silence before it and play the rest twice as fast.
        let mut project = Project::new(4.0, Look::default());
        project.cuts.push(Cut {
            end_time: 1.0,
            ..Default::default()
        });
        project.speeds.push(Speed {
            start_time: 1.0,
            end_time: 4.0,
            speed_factor: 2.0,
            ..Default::default()
        });
        let mixer = Mixer::new(track, TimeMap::new(&project));
        let loud = |from: f64| {
            (0..200)
                .map(|i| mixer.at(from + i as f64 / 10_000.0)[0].abs())
                .fold(0.0, f32::max)
        };
        assert!(loud(0.05) > 0.2 && loud(0.4) > 0.2);
        assert!(loud(0.6) < 0.02 && loud(1.6) == 0.0);
        assert_eq!(mixer.at(0.0)[0], 0.0, "a cut fades in rather than clicks");
    }

    /// Opens the default sound output, but only plays the recording's silent first second.
    #[test]
    #[ignore = "needs a sound output"]
    fn the_speaker_keeps_time() {
        let file = video(2);
        let track = Track::load(&Media::open(&file.0).unwrap(), &NEVER).unwrap();
        let map = TimeMap::new(&Project::new(2.0, Look::default()));
        let speaker = Speaker::play(Arc::new(Mixer::new(Arc::new(track), map)), 0.1).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let time = speaker.time().unwrap();
        assert!((0.3..0.75).contains(&time), "{time}");
    }
}
