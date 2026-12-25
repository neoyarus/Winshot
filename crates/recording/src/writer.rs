//! Writes H.264 and AAC to an MP4 with Media Foundation. All times are media time in ticks.
//!
//! The graphics card encodes the video if its driver is safe, otherwise x264, and otherwise Windows' own encoder.

use crate::{
    cadence,
    clock::SECOND,
    config::Quality,
    gpu::{Converter, Gpu, Readback},
    mf::{self, MediaFoundation},
    pcm::{self, Pcm},
    pixels::{self, Area},
    policy,
    x264::{self, Encoder, Nv12},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use windows::Win32::{
    Graphics::{Direct3D11::ID3D11Texture2D, Dxgi::Common::*},
    Media::MediaFoundation::*,
};
use windows::core::Interface;

/// Raw video that may wait for the encoder before frames are dropped.
const MAX_QUEUED_BYTES: usize = 256 * 1024 * 1024;
/// Smaller timing errors in sound are ignored, so jitter is not heard. Larger ones are corrected.
const AUDIO_TOLERANCE: i64 = SECOND / 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Microphone,
    System,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: Quality,
    /// The highest bitrate, which only encoders without constant quality always use.
    pub bitrate: u32,
    pub hardware: bool,
    pub microphone: bool,
    pub system: bool,
}

struct AudioStream {
    track: Track,
    index: u32,
    channels: usize,
    frames: i64,
}

impl AudioStream {
    fn end(&self) -> i64 {
        pcm::ticks(self.frames)
    }
}

enum Picture {
    Memory(Nv12),
    Texture(ID3D11Texture2D),
}

pub struct Mp4Writer {
    path: PathBuf,
    fps: u32,
    sink: IMFSinkWriter,
    video: u32,
    audio: Vec<AudioStream>,
    pending: Option<(i64, Picture)>,
    width: usize,
    height: usize,
    gpu: Option<Gpu>,
    converter: Option<Converter>,
    hardware: bool,
    readback: Readback,
    /// The converted texture that software encoding reuses.
    converted: Option<ID3D11Texture2D>,
    /// The memory of a frame that was encoded.
    spare: Vec<u8>,
    x264: Option<Encoder>,
    /// Video samples written so far, including repeats of a still picture.
    frames: u64,
    // Last, so Media Foundation outlives the sink.
    _media: MediaFoundation,
}

impl Mp4Writer {
    pub fn new(path: &Path, options: &Options, gpu: Option<&Gpu>) -> Result<Self> {
        Self::with(path, options, gpu, Encoder::start)
    }

    pub fn with(
        path: &Path,
        options: &Options,
        gpu: Option<&Gpu>,
        x264: impl FnOnce(&Options) -> Result<Encoder>,
    ) -> Result<Self> {
        ensure!(
            options.width >= 2
                && options.height >= 2
                && options.width.is_multiple_of(2)
                && options.height.is_multiple_of(2)
                && (1..=120).contains(&options.fps),
            "the recording area or frame rate is invalid"
        );
        let media = MediaFoundation::new()?;
        let gpu = gpu.cloned();
        let converter = gpu.as_ref().and_then(|gpu| {
            Converter::new(
                gpu,
                options.width as usize,
                options.height as usize,
                options.fps,
            )
            .ok()
        });
        let hardware = gpu
            .as_ref()
            .filter(|gpu| options.hardware && converter.is_some() && policy::allows_hardware(gpu));
        let mut encoder = None;
        let streams = hardware.and_then(|gpu| {
            create(path, options, Some(gpu), None)
                .inspect_err(|error| {
                    let code = error
                        .downcast_ref::<windows::core::Error>()
                        .map(|e| e.code());
                    log::warn!(target: "winshot_diagnostics", "Hardware video encoder failed ({code:?}); using a software encoder");
                })
                .ok()
        });
        let hardware = streams.is_some();
        let streams = match streams {
            Some(streams) => streams,
            None => {
                encoder = x264(options)
                    .inspect_err(|error| {
                        log::warn!(target: "winshot_diagnostics", "x264 is not available ({error:#}); using Windows' encoder");
                    })
                    .ok();
                let parameters = encoder
                    .as_ref()
                    .map(|encoder: &Encoder| encoder.parameters.as_slice());
                create(path, options, None, parameters)?
            }
        };
        let name = match &encoder {
            Some(_) => "x264",
            None if hardware => "hardware",
            None => "Windows software",
        };
        log::info!(target: "winshot_diagnostics", "MP4 {name} video encoder: {}x{} at {} fps", options.width, options.height, options.fps);
        let (sink, video, audio) = streams;
        Ok(Self {
            path: path.into(),
            fps: options.fps,
            sink,
            video,
            audio,
            pending: None,
            width: options.width as usize,
            height: options.height as usize,
            gpu,
            converter,
            hardware,
            readback: Readback::default(),
            converted: None,
            spare: Vec::new(),
            x264: encoder,
            frames: 0,
            _media: media,
        })
    }

    #[cfg(test)]
    pub fn kill_encoder(&mut self, for_good: bool) -> u32 {
        self.x264.as_mut().unwrap().kill(for_good)
    }

    pub fn last_video(&self) -> Option<i64> {
        self.pending.as_ref().map(|(time, _)| *time)
    }

    /// True when the encoder cannot keep up. The caller should skip a frame, which keeps memory bounded.
    pub fn is_behind(&mut self) -> bool {
        let frame = self.width * self.height * 3 / 2;
        let limit = (MAX_QUEUED_BYTES / frame).clamp(4, 60);
        // The next push reports an error.
        let _ = self.collect(Duration::ZERO);
        if let Some(encoder) = &self.x264 {
            return encoder.waiting() >= limit;
        }
        let mut stats = MF_SINK_WRITER_STATISTICS {
            cb: size_of::<MF_SINK_WRITER_STATISTICS>() as u32,
            ..Default::default()
        };
        if unsafe { self.sink.GetStatistics(self.video, &mut stats) }.is_err() {
            return false;
        }
        let waiting = stats
            .qwNumSamplesReceived
            .saturating_sub(stats.qwNumSamplesEncoded) as usize;
        waiting >= limit
    }

    /// Writes the pictures that x264 has finished to the file. With `patience`, waits for all of them.
    fn collect(&mut self, patience: Duration) -> Result<()> {
        let Some(encoder) = &mut self.x264 else {
            return Ok(());
        };
        while let Some(picture) = encoder.next(patience)? {
            let buffer = mf::memory_buffer(&picture.data)?;
            let sample = mf::sample(&buffer, picture.frame.start, picture.frame.duration)?;
            unsafe {
                sample.SetUINT32(&MFSampleExtension_CleanPoint, picture.is_key as u32)?;
                self.sink.WriteSample(self.video, &sample)
            }
            .context("the recording could not be written")?;
            if let Ok(memory) = Arc::try_unwrap(picture.frame.nv12) {
                self.spare = memory;
            }
        }
        Ok(())
    }

    pub fn push_bgra(&mut self, bgra: &[u8], stride: usize, time: i64) -> Result<()> {
        ensure!(
            stride >= self.width * 4 && bgra.len() >= stride * (self.height - 1) + self.width * 4,
            "a video frame was incomplete"
        );
        let mut nv12 = std::mem::take(&mut self.spare);
        pixels::bgra_to_nv12(bgra, stride, self.width, self.height, &mut nv12);
        self.push(Picture::Memory(Arc::new(nv12)), time)
    }

    pub fn push_texture(&mut self, frame: &ID3D11Texture2D, time: i64) -> Result<()> {
        let gpu = self
            .gpu
            .clone()
            .context("the recording has no graphics device")?;
        let area = Area {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        let reuse = self.converted.take();
        let converted = self
            .converter
            .as_ref()
            .map(|converter| converter.convert(frame, reuse));
        match converted {
            Some(Ok(texture)) if self.hardware => self.push(Picture::Texture(texture), time),
            Some(Ok(texture)) => {
                let width = self.width;
                let mut nv12 = std::mem::take(&mut self.spare);
                nv12.resize(width * self.height * 3 / 2, 0);
                self.readback
                    .read(&gpu, &texture, DXGI_FORMAT_NV12, area, |bytes, pitch| {
                        for (to, from) in nv12.chunks_exact_mut(width).zip(bytes.chunks(pitch)) {
                            to.copy_from_slice(&from[..width]);
                        }
                    })?;
                self.converted = Some(texture);
                self.push(Picture::Memory(Arc::new(nv12)), time)
            }
            failed => {
                if failed.is_some() {
                    self.converter = None;
                }
                let bgra = self.readback.read(
                    &gpu,
                    frame,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    area,
                    |bytes, pitch| (bytes.to_vec(), pitch),
                )?;
                self.push_bgra(&bgra.0, bgra.1, time)
            }
        }
    }

    fn push(&mut self, picture: Picture, time: i64) -> Result<()> {
        let time = match self.last_video() {
            Some(last) => {
                let time = time.max(last + 1);
                self.write_pending(time)?;
                time
            }
            None => 0,
        };
        self.pending = Some((time, picture));
        Ok(())
    }

    /// Repeats the current picture when it has been shown for a second, so a still screen still reaches the file.
    pub fn hold(&mut self, time: i64) -> Result<()> {
        if self.last_video().is_some_and(|last| time - last >= SECOND) {
            self.write_pending(time)?;
        }
        self.collect(Duration::ZERO)
    }

    /// Writes the waiting picture up to `end` and keeps it as the picture shown from there.
    fn write_pending(&mut self, end: i64) -> Result<()> {
        let Some((start, picture)) = &mut self.pending else {
            return Ok(());
        };
        while *start < end {
            let duration = (end - *start).min(60 * SECOND);
            self.frames += 1;
            let buffer = match picture {
                Picture::Memory(nv12) => {
                    if let Some(encoder) = &mut self.x264 {
                        encoder.push(nv12.clone(), *start, duration);
                        *start += duration;
                        continue;
                    }
                    mf::memory_buffer(nv12)?
                }
                Picture::Texture(texture) => unsafe {
                    let buffer =
                        MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &*texture, 0, false)?;
                    buffer.SetCurrentLength((self.width * self.height * 3 / 2) as u32)?;
                    buffer
                },
            };
            let sample = mf::sample(&buffer, *start, duration)?;
            unsafe { self.sink.WriteSample(self.video, &sample) }
                .context("the video encoder stopped")?;
            *start += duration;
        }
        self.collect(Duration::ZERO)
    }

    /// `pcm.start` is media time. Gaps become silence and overlaps are cut.
    pub fn push_audio(&mut self, track: Track, pcm: Pcm) -> Result<()> {
        let Some(i) = self.audio.iter().position(|a| a.track == track) else {
            return Ok(());
        };
        ensure!(
            pcm.channels == self.audio[i].channels,
            "the audio format changed"
        );
        let late = pcm.start - self.audio[i].end();
        if late > AUDIO_TOLERANCE {
            self.write_silence(i, pcm.start)?;
        }
        let skip = if late < -AUDIO_TOLERANCE {
            pcm::frames(-late).min(pcm.frames()) as usize
        } else {
            0
        };
        self.write_audio(i, &pcm.samples[skip * pcm.channels..])
    }

    /// Adds silence to tracks that end before `time - lag`. A quiet computer sends no system sound at all.
    pub fn fill_audio(&mut self, time: i64, lag: i64) -> Result<()> {
        for i in 0..self.audio.len() {
            if self.audio[i].end() < time - lag {
                self.write_silence(i, time - lag / 2)?;
            }
        }
        Ok(())
    }

    fn write_silence(&mut self, i: usize, until: i64) -> Result<()> {
        let silence = [0i16; 9600];
        loop {
            let missing = pcm::frames(until) - self.audio[i].frames;
            if missing <= 0 {
                return Ok(());
            }
            let count = (missing as usize * self.audio[i].channels).min(silence.len());
            self.write_audio(i, &silence[..count])?;
        }
    }

    fn write_audio(&mut self, i: usize, samples: &[i16]) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let stream = &mut self.audio[i];
        let start = stream.end();
        stream.frames += (samples.len() / stream.channels) as i64;
        let sample = mf::sample(&mf::memory_buffer(&bytes)?, start, stream.end() - start)?;
        unsafe { self.sink.WriteSample(stream.index, &sample) }.context("the audio encoder stopped")
    }

    /// Ends every track at `end` and closes the file. Returns the number of video samples.
    pub fn finish(mut self, end: i64) -> Result<u64> {
        let Some(last) = self.last_video() else {
            bail!("no video frames were captured");
        };
        let end = end.max(last + 1);
        // What was recorded until the encoder failed is still completed.
        let video = self
            .write_pending(end)
            .and_then(|()| self.collect(x264::PATIENCE));
        for i in 0..self.audio.len() {
            self.write_silence(i, end)?;
        }
        unsafe { self.sink.Finalize() }.context("the recording file could not be completed")?;
        if let Err(error) = cadence::write(&self.path, (1, self.fps)) {
            log::warn!(target: "winshot_diagnostics", "The frame rate was not saved: {error:#}");
        }
        video.map(|()| self.frames)
    }
}

type Streams = (IMFSinkWriter, u32, Vec<AudioStream>);

/// With `parameters` the video is written as it comes, already encoded.
fn create(
    path: &Path,
    options: &Options,
    gpu: Option<&Gpu>,
    parameters: Option<&[u8]>,
) -> Result<Streams> {
    unsafe {
        let attributes = mf::attributes(8)?;
        // Fragments keep what was recorded readable if the process or computer stops.
        attributes.SetGUID(
            &MF_TRANSCODE_CONTAINERTYPE,
            &MFTranscodeContainerType_FMPEG4,
        )?;
        attributes.SetUINT64(&MF_MPEG4SINK_MIN_FRAGMENT_DURATION, 10 * SECOND as u64)?;
        attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
        attributes.SetUINT32(
            &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
            gpu.is_some() as u32,
        )?;
        // Throttling could block the capture while one track waits for another. `is_behind` limits memory instead.
        attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        if let Some(gpu) = gpu {
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.context("the graphics card cannot be shared with the encoder")?;
            manager.ResetDevice(&gpu.device, token)?;
            attributes.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_READWRITE_D3D_OPTIONAL, 1)?;
        }
        let sink = MFCreateSinkWriterFromURL(&mf::path(path), None, &attributes)
            .with_context(|| format!("could not create {}", path.display()))?;

        let (width, height, fps) = (options.width, options.height, options.fps);
        let output = mf::video_type(width, height, fps, &MFVideoFormat_H264)?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, options.bitrate)?;
        output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        if let Some(parameters) = parameters {
            output.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, parameters)?;
        }
        let video = sink.AddStream(&output)?;
        if parameters.is_some() {
            sink.SetInputMediaType(video, &output, None)?;
        } else {
            let input = mf::video_type(width, height, fps, &MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width)?;
            let encoder = mf::attributes(3)?;
            encoder.SetUINT32(&CODECAPI_AVEncMPVGOPSize, fps)?;
            encoder.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
            encoder.SetUINT32(&CODECAPI_AVEncH264CABACEnable, 1)?;
            sink.SetInputMediaType(video, &input, &encoder)
                .context("this video size cannot be encoded")?;
        }

        let mut audio = Vec::new();
        // The microphone comes first because most players only play the first track.
        for (enabled, track, channels) in [
            (options.microphone, Track::Microphone, 1),
            (options.system, Track::System, 2),
        ] {
            if enabled {
                let index = sink.AddStream(&mf::aac_type(channels)?)?;
                sink.SetInputMediaType(index, &mf::pcm_type(channels)?, None)?;
                audio.push(AudioStream {
                    track,
                    index,
                    channels: channels as usize,
                    frames: 0,
                });
            }
        }
        sink.BeginWriting()?;
        Ok((sink, video, audio))
    }
}
