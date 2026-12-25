//! Reading finished recordings: GIF conversion and audio mixing.

use crate::{
    cadence,
    clock::SECOND,
    gif::GifWriter,
    mf::{self, MediaFoundation},
    pcm,
    pixels::{Bitmap, Nv12, nv12_to_bgra},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
    time::Duration,
};
use windows::Win32::Media::MediaFoundation::*;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// What a video file contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration: Duration,
    pub audio_tracks: u32,
}

/// Reads a video file's size, length and number of audio tracks.
pub fn video_info(path: &Path) -> Result<VideoInfo> {
    let _media = MediaFoundation::new()?;
    let reader = open(path)?;
    let (width, height) = unsafe {
        let native = reader.GetNativeMediaType(VIDEO, 0)?;
        mf::unpack(native.GetUINT64(&MF_MT_FRAME_SIZE)?)
    };
    Ok(VideoInfo {
        width,
        height,
        duration: Duration::from_nanos(duration(path, &reader)? as u64 * 100),
        audio_tracks: audio_streams(&reader).len() as u32,
    })
}

fn open(path: &Path) -> Result<IMFSourceReader> {
    let attributes = mf::attributes(1)?;
    unsafe {
        // The software decoder avoids the graphics driver.
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0)?;
        MFCreateSourceReaderFromURL(&mf::path(path), &attributes)
            .with_context(|| format!("could not open {}", path.display()))
    }
}

fn duration(path: &Path, reader: &IMFSourceReader) -> Result<i64> {
    let value = unsafe {
        reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
    };
    if let Ok(value) = value {
        return Ok(u64::try_from(&value)? as i64);
    }
    // A recording that was cut off declares no length, so find its last readable frame without decoding.
    let reader = open(path)?;
    unsafe {
        reader.SetStreamSelection(ALL, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
    }
    let mut end = 0;
    while let Ok(Some((time, sample))) = next_sample(&reader, VIDEO) {
        end = time + unsafe { sample.GetSampleDuration() }.unwrap_or(0);
    }
    Ok(end)
}

fn audio_streams(reader: &IMFSourceReader) -> Vec<u32> {
    (0..)
        .map_while(|i| Some((i, unsafe { reader.GetNativeMediaType(i, 0) }.ok()?)))
        .filter(|(_, kind)| {
            unsafe { kind.GetGUID(&MF_MT_MAJOR_TYPE) }.is_ok_and(|major| major == MFMediaType_Audio)
        })
        .map(|(i, _)| i)
        .collect()
}

/// The next sample of a stream, or `None` at its end.
fn next_sample(reader: &IMFSourceReader, stream: u32) -> Result<Option<(i64, IMFSample)>> {
    loop {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        unsafe {
            reader.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )
        }?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            bail!("the recording is damaged");
        }
        if let Some(sample) = sample {
            return Ok(Some((time, sample)));
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}

/// Decodes a file's video to BGRA pictures.
pub(crate) struct FrameReader {
    reader: IMFSourceReader,
    pub duration: i64,
    pub width: usize,
    pub height: usize,
    _media: MediaFoundation,
}

impl FrameReader {
    pub fn open(path: &Path) -> Result<Self> {
        let media = MediaFoundation::new()?;
        let reader = open(path)?;
        let duration = duration(path, &reader)?;
        let (width, height) = unsafe {
            reader.SetStreamSelection(ALL, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let size = reader
                .GetNativeMediaType(VIDEO, 0)?
                .GetUINT64(&MF_MT_FRAME_SIZE)?;
            let kind = MFCreateMediaType()?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader
                .SetCurrentMediaType(VIDEO, None, &kind)
                .context("this video cannot be decoded")?;
            mf::unpack(size)
        };
        Ok(Self {
            reader,
            duration,
            width: width as usize,
            height: height as usize,
            _media: media,
        })
    }

    pub fn next(&mut self) -> Result<Option<(i64, IMFSample)>> {
        next_sample(&self.reader, VIDEO)
    }

    pub fn picture(&self, sample: &IMFSample) -> Result<Bitmap> {
        // The decoder pads the picture to whole macroblocks, and can change its mind after the first frame.
        let kind = unsafe { self.reader.GetCurrentMediaType(VIDEO) }?;
        let (coded_width, coded_height) = mf::unpack(unsafe { kind.GetUINT64(&MF_MT_FRAME_SIZE) }?);
        let (coded_width, coded_height) = (coded_width as usize, coded_height as usize);
        ensure!(
            coded_width >= self.width && coded_height >= self.height,
            "the video changes size"
        );
        let stride = unsafe { kind.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
            .map_or(coded_width as isize, |s| s as i32 as isize);
        let matrix = unsafe { kind.GetUINT32(&MF_MT_YUV_MATRIX) }.unwrap_or(0) as i32;
        let bt709 = matrix != MFVideoTransferMatrix_BT601.0;
        let data = mf::with_picture(
            sample,
            coded_height * 3 / 2,
            coded_width,
            stride,
            |bytes, stride| {
                let source = Nv12 {
                    data: bytes,
                    stride: stride.unsigned_abs(),
                    coded_height,
                };
                nv12_to_bgra(&source, self.width, self.height, bt709)
            },
        )?;
        Ok(Bitmap {
            width: self.width,
            height: self.height,
            data,
        })
    }
}

/// Converts a video to an animated GIF. `progress` gets 0 to 1 and returns false to cancel.
pub fn convert_to_gif(
    source: &Path,
    output: &Path,
    fps: u32,
    scale: f32,
    mut progress: impl FnMut(f64) -> bool,
) -> Result<()> {
    check_destination(source, output)?;
    let mut reader = FrameReader::open(source)?;
    let fps = i64::from(fps.clamp(5, 30));
    let scale = if scale.is_finite() {
        scale.clamp(0.1, 1.0)
    } else {
        1.0
    };
    let size = |value: usize| ((value as f32 * scale).round() as usize).max(2);
    let (width, height) = (size(reader.width), size(reader.height));
    let mut current = reader.next()?.context("the recording has no frames")?.1;
    let mut next = reader.next()?;
    let end = reader.duration.max(1);

    publish(output, |staging| {
        let file = BufWriter::new(File::create(staging)?);
        let mut gif = GifWriter::new(file, width, height)?;
        let mut fresh = true;
        for index in 0.. {
            let time = index * SECOND / fps;
            if time >= end {
                break;
            }
            while let Some((_, sample)) = next.take_if(|(start, _)| *start <= time) {
                current = sample;
                fresh = true;
                next = reader.next()?;
            }
            if fresh {
                fresh = false;
                let picture = reader.picture(&current)?.resize(width, height);
                gif.frame(&picture.data, centiseconds(time))?;
                ensure!(progress(time as f64 / end as f64), "cancelled");
            }
        }
        let file = gif.finish(centiseconds(end))?;
        file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        ensure!(progress(1.0), "cancelled");
        Ok(())
    })
}

fn centiseconds(ticks: i64) -> u64 {
    ((ticks + 50_000) / 100_000) as u64
}

/// Combines a recording's audio tracks into one. The video is copied without re-encoding.
/// `volumes` follow the track order: microphone, then system audio. Missing entries are 1.
pub fn mix_audio(source: &Path, output: &Path, volumes: &[f32]) -> Result<()> {
    mix_audio_with_progress(source, output, volumes, |_| true)
}

/// Like [`mix_audio`]. Returning false stops the mix before publication,
/// leaving both the original recording and any existing destination alone.
pub fn mix_audio_with_progress(
    source: &Path,
    output: &Path,
    volumes: &[f32],
    mut progress: impl FnMut(f64) -> bool,
) -> Result<()> {
    check_destination(source, output)?;
    ensure!(progress(0.), "cancelled");
    let _media = MediaFoundation::new()?;
    let video = open(source)?;
    let end = duration(source, &video)?.max(1);
    let mut tracks = audio_streams(&video)
        .into_iter()
        .enumerate()
        .map(|(i, stream)| {
            let volume = volumes.get(i).copied().unwrap_or(1.0);
            let volume = if volume.is_finite() {
                volume.clamp(0.0, 2.0)
            } else {
                1.0
            };
            AudioTrack::open(source, stream, volume)
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(!tracks.is_empty(), "the recording has no audio");

    publish(output, |staging| unsafe {
        video.SetStreamSelection(ALL, false)?;
        video.SetStreamSelection(VIDEO, true)?;
        let compressed = video.GetNativeMediaType(VIDEO, 0)?;
        video.SetCurrentMediaType(VIDEO, None, &compressed)?;
        let attributes = mf::attributes(1)?;
        attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let sink = MFCreateSinkWriterFromURL(&mf::path(staging), None, &attributes)?;
        let picture = sink.AddStream(&compressed)?;
        sink.SetInputMediaType(picture, &compressed, None)?;
        let sound = sink.AddStream(&mf::aac_type(2)?)?;
        sink.SetInputMediaType(sound, &mf::pcm_type(2)?, None)?;
        sink.BeginWriting()?;

        const BLOCK: usize = 4800;
        let mut written = 0;
        let mut has_sound = true;
        let mut frame = next_sample(&video, VIDEO)?;
        while has_sound || frame.is_some() {
            let time = pcm::ticks(written);
            let position = frame.as_ref().map_or(time, |(pts, _)| *pts);
            ensure!(
                progress((position as f64 / end as f64).clamp(0., 0.999)),
                "cancelled"
            );
            if let Some((_, sample)) = frame.take_if(|(start, _)| !has_sound || *start <= time) {
                sink.WriteSample(picture, &sample)?;
                frame = next_sample(&video, VIDEO)?;
                continue;
            }
            let mut mix = vec![0f32; BLOCK * 2];
            let mut length = 0;
            for track in &mut tracks {
                length = length.max(track.add(written, &mut mix)?);
            }
            has_sound = length > 0;
            if has_sound {
                let bytes: Vec<u8> = mix[..length * 2]
                    .iter()
                    .flat_map(|v| (v.clamp(-32768.0, 32767.0) as i16).to_le_bytes())
                    .collect();
                let next = written + length as i64;
                let sample =
                    mf::sample(&mf::memory_buffer(&bytes)?, time, pcm::ticks(next) - time)?;
                sink.WriteSample(sound, &sample)?;
                written = next;
            }
        }
        sink.Finalize()?;
        if let Some(frame) = cadence::read(source) {
            cadence::write(staging, frame)?;
        }
        ensure!(progress(1.), "cancelled");
        Ok(())
    })
}

/// One audio track decoded to 48 kHz PCM.
struct AudioTrack {
    reader: IMFSourceReader,
    stream: u32,
    channels: usize,
    volume: f32,
    /// First frame number of `samples`, and the samples not used yet.
    start: i64,
    samples: Vec<i16>,
    ended: bool,
}

impl AudioTrack {
    fn open(path: &Path, stream: u32, volume: f32) -> Result<Self> {
        let reader = open(path)?;
        let channels = unsafe {
            reader.SetStreamSelection(ALL, false)?;
            reader.SetStreamSelection(stream, true)?;
            let native = reader.GetNativeMediaType(stream, 0)?;
            let channels = native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            ensure!(
                native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? == 48_000
                    && (1..=2).contains(&channels),
                "this audio format cannot be mixed"
            );
            reader.SetCurrentMediaType(stream, None, &mf::pcm_type(channels)?)?;
            channels
        };
        Ok(Self {
            reader,
            stream,
            channels: channels as usize,
            volume,
            start: 0,
            samples: Vec::new(),
            ended: false,
        })
    }

    /// Adds this track's sound from `position` to a stereo mix. Returns how many frames it still covers.
    fn add(&mut self, position: i64, mix: &mut [f32]) -> Result<usize> {
        let wanted = position + mix.len() as i64 / 2;
        while !self.ended && self.start + (self.samples.len() / self.channels) as i64 <= wanted {
            let Some((time, sample)) = next_sample(&self.reader, self.stream)? else {
                self.ended = true;
                break;
            };
            if self.samples.is_empty() {
                self.start = pcm::frames(time);
            }
            mf::with_bytes(&sample, |bytes| {
                self.samples.extend(
                    bytes
                        .chunks_exact(2)
                        .map(|b| i16::from_le_bytes([b[0], b[1]])),
                );
            })?;
        }
        let mut covered = 0;
        for (i, out) in mix.chunks_exact_mut(2).enumerate() {
            let Ok(at) = usize::try_from(position + i as i64 - self.start) else {
                covered = i + 1;
                continue;
            };
            let Some(frame) = self
                .samples
                .get(at * self.channels..(at + 1) * self.channels)
            else {
                break;
            };
            out[0] += f32::from(frame[0]) * self.volume;
            out[1] += f32::from(frame[self.channels - 1]) * self.volume;
            covered = i + 1;
        }
        let used = usize::try_from(wanted - self.start).unwrap_or(0) * self.channels;
        let used = used.min(self.samples.len());
        self.samples.drain(..used);
        self.start += (used / self.channels) as i64;
        Ok(covered)
    }
}

fn check_destination(source: &Path, output: &Path) -> Result<()> {
    ensure!(
        !output.try_exists()? || std::fs::canonicalize(source)? != std::fs::canonicalize(output)?,
        "Choose a destination other than the original recording"
    );
    Ok(())
}

/// Writes to a temporary file next to `output` and moves it into place only when that succeeds.
fn publish(output: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    // A sibling named "<stem>.partial.mp4" may be a user's existing file.
    let staging = output.with_file_name(format!(
        "{:?}.partial.{}",
        windows::core::GUID::new()?,
        output.extension().unwrap_or_default().to_string_lossy()
    ));
    let result = write(&staging).and_then(|()| {
        std::fs::rename(&staging, output)
            .with_context(|| format!("could not save {}", output.display()))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    result
}

/// `video.mp4` with `partial` becomes `video.partial.mp4`.
pub(crate) fn sibling(path: &Path, tag: &str) -> PathBuf {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    path.with_extension(format!("{tag}.{extension}"))
}
