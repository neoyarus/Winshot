//! Decodes a recording on the graphics card, where its frames are drawn, with Media Foundation.

use crate::gpu::Texture;
use crate::media::Media;
use anyhow::{Context as _, Result, ensure};
use std::collections::VecDeque;
use std::ops::Range;
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, Interface};
use winshot_recording::mf::{self, MediaFoundation};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Media Foundation counts time in units of 100 ns.
const SECOND: f64 = 1e7;

/// The brightness and the colors of a frame: two views of one texture.
pub(crate) type Planes = [Texture; 2];

/// Random access to a recording's frames, numbered as by `media::Frames`.
pub(crate) struct Video {
    stream: Stream,
    /// A second decoder that goes to the start of the next piece, and the frame there.
    standby: Option<(i64, JoinHandle<Result<Stream>>)>,
    closing: Option<JoinHandle<()>>,
    _windows: MediaFoundation,
}

impl Video {
    /// Loads Windows' decoder, which takes as long as starting Direct3D and can happen meanwhile.
    pub(crate) fn warm_up(media: &Media) -> Result<()> {
        let _windows = MediaFoundation::new()?;
        // SAFETY: Every pointer lives through its call.
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&mf::path(media.input_path()), None)?;
            reader.SetCurrentMediaType(VIDEO, None, &nv12()?)?;
        }
        Ok(())
    }

    /// Fails if Windows cannot decode this file on the card. `budget` is the graphics memory, in
    /// bytes, to spend on recent frames.
    pub(crate) fn open(device: &ID3D11Device, media: &Media, budget: usize) -> Result<Self> {
        let windows = MediaFoundation::new()?;
        let bytes = media.width as usize * media.height as usize * 3 / 2;
        let capacity = (budget / bytes).clamp(1, 32);
        let mut stream = Stream::open(Card(device.clone()), media.clone(), capacity)?;
        stream.start()?;
        Ok(Self {
            stream,
            standby: None,
            closing: None,
            _windows: windows,
        })
    }

    /// Starts decoding at a time that will be needed soon.
    pub(crate) fn prepare(&mut self, time: f64) {
        let index = self.stream.media.rate.frame(time);
        if self.standby.as_ref().is_some_and(|(at, _)| *at == index) {
            return;
        }
        let (card, media) = (self.stream.card.clone(), self.stream.media.clone());
        let capacity = self.stream.capacity;
        let unused = self.standby.take();
        let work = move || {
            drop(unused.map(|(_, standby)| standby.join()));
            let mut stream = Stream::open(card, media, capacity)?;
            // Leaves the card time to decode what is playing meanwhile.
            stream.pause = Duration::from_millis(4);
            stream.start()?;
            stream.at(index)?;
            stream.pause = Duration::ZERO;
            Ok(stream)
        };
        self.standby = Some((index, std::thread::spawn(work)));
    }

    /// The frame shown at `time`. Past the end, the last frame stays.
    pub(crate) fn at(&mut self, time: f64) -> Result<Planes> {
        let index = self.stream.media.rate.frame(time);
        let ready = |(at, _): &mut (i64, _)| (0..3).contains(&(index - *at));
        if let Some((_, standby)) = self.standby.take_if(ready)
            && let Ok(Ok(stream)) = standby.join()
        {
            let old = std::mem::replace(&mut self.stream, stream);
            // Closing a decoder can take longer than a frame is shown.
            self.closing = Some(std::thread::spawn(move || drop(old)));
        }
        self.stream.at(index)
    }
}

impl Drop for Video {
    /// Media Foundation must not shut down while a thread uses it.
    fn drop(&mut self) {
        drop(self.standby.take().map(|(_, standby)| standby.join()));
        drop(self.closing.take().map(JoinHandle::join));
    }
}

fn nv12() -> Result<IMFMediaType> {
    // SAFETY: The keys and values are constants.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        Ok(kind)
    }
}

/// The device that decodes and draws.
#[derive(Clone)]
struct Card(ID3D11Device);

// SAFETY: Devices can be used from any thread.
unsafe impl Send for Card {}

/// A decoder, and the last frames it read.
struct Stream {
    reader: IMFSourceReader,
    card: Card,
    context: ID3D11DeviceContext,
    /// The frame that comes after the recent ones.
    next: Option<(i64, IMFSample)>,
    /// Frames and when they are shown. A still screen can have one frame a second.
    recent: VecDeque<(Range<i64>, Planes)>,
    capacity: usize,
    /// Where the picture starts in the decoder's textures.
    corner: [u32; 2],
    /// How much later Windows shows frames than FFmpeg, in seconds. It ignores edit lists.
    late: f64,
    /// The time to wait after each frame.
    pause: Duration,
    // The reader closes the file before the last lease on it is dropped.
    media: Media,
}

// SAFETY: Source readers can be used from any thread. So can this context, which is protected.
unsafe impl Send for Stream {}

impl Stream {
    fn open(card: Card, media: Media, capacity: usize) -> Result<Self> {
        let attributes = mf::attributes(2)?;
        // SAFETY: Every pointer lives through its call.
        let (reader, context) = unsafe {
            // The decoder uses the context from threads of its own.
            let context = card.0.GetImmediateContext()?;
            let _ = context
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.context("Windows returned no device manager")?;
            manager.ResetDevice(&card.0, token)?;
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let reader = MFCreateSourceReaderFromURL(&mf::path(media.input_path()), &attributes)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            reader.SetCurrentMediaType(VIDEO, None, &nv12()?)?;
            (reader, context)
        };
        Ok(Self {
            reader,
            card,
            context,
            next: None,
            recent: VecDeque::new(),
            capacity,
            corner: [0; 2],
            late: 0.0,
            pause: Duration::ZERO,
            media,
        })
    }

    /// Compares the time of the first frame with the one FFmpeg reports.
    fn start(&mut self) -> Result<()> {
        let first = self
            .media
            .first_frame
            .context("Windows would show other frames")?;
        self.find_picture()?;
        let (time, sample) = self.read()?.context("This video has no frames.")?;
        self.late = time - first;
        self.next = Some((0, sample));
        Ok(())
    }

    /// The decoder's textures can be larger than the picture: 1080 rows are stored as 1088.
    fn find_picture(&mut self) -> Result<()> {
        let mut area = MFVideoArea::default();
        // SAFETY: MFVideoArea is plain data, and the slice covers it.
        let (w, h) = unsafe {
            let kind = self.reader.GetCurrentMediaType(VIDEO)?;
            let bytes = std::slice::from_raw_parts_mut((&raw mut area).cast(), size_of_val(&area));
            match kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None) {
                Ok(()) => (area.Area.cx as u32, area.Area.cy as u32),
                Err(_) => mf::unpack(kind.GetUINT64(&MF_MT_FRAME_SIZE)?),
            }
        };
        self.corner = [area.OffsetX.value as u32, area.OffsetY.value as u32];
        ensure!(
            (w as f64, h as f64) == self.media.size() && self.corner.iter().all(|v| v % 2 == 0),
            "Windows reads another picture size"
        );
        Ok(())
    }

    /// The next frame and its time in seconds.
    fn read(&mut self) -> Result<Option<(f64, IMFSample)>> {
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            // SAFETY: The output pointers live through the call.
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )?;
            }
            let has = |flag: MF_SOURCE_READER_FLAG| flags & flag.0 as u32 != 0;
            ensure!(!has(MF_SOURCE_READERF_ERROR), "The recording is damaged.");
            if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                self.find_picture()?;
            }
            if let Some(sample) = sample {
                return Ok(Some((time as f64 / SECOND, sample)));
            }
            if has(MF_SOURCE_READERF_ENDOFSTREAM) {
                return Ok(None);
            }
        }
    }

    /// Reads the frame after the recent ones.
    fn advance(&mut self) -> Result<()> {
        let (late, fps) = (self.late, self.media.rate.fps());
        // Times are cut off after 100 ns, which must not round a frame down.
        let index = |time: f64| ((time - late) * fps + 1e-3).round() as i64;
        self.next = self.read()?.map(|(time, sample)| (index(time), sample));
        Ok(())
    }

    fn at(&mut self, index: i64) -> Result<Planes> {
        if let Some(planes) = self.recent(index) {
            return Ok(planes);
        }
        let fps = self.media.rate.fps();
        // After a longer jump ahead, starting at a key frame is quicker than reading on.
        let near = |(next, _): &(i64, _)| (0..=(fps / 2.0) as i64).contains(&(index - next));
        if self.next.as_ref().is_some_and(near) {
            self.read_to(index)?;
        }
        // Usually one pass. Nothing follows a seek past the last frame, so step back until
        // something does.
        for back in [0.0, 0.5, 2.0, 10.0, f64::INFINITY] {
            if let Some(planes) = self.recent(index) {
                return Ok(planes);
            }
            let from = ((index as f64 + 0.25) / fps - back).max(0.0);
            let position = PROPVARIANT::from(((from + self.late) * SECOND) as i64);
            // SAFETY: Both pointers live through the call.
            if unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &position) }.is_ok() {
                self.advance()?;
                if let Some((first, _)) = &mut self.next
                    && from == 0.0
                {
                    // The first frame is also shown before its time.
                    *first = (*first).min(0);
                }
                self.read_to(index)?;
            }
        }
        self.recent(index)
            .context("This video could not be decoded.")
    }

    fn recent(&self, index: i64) -> Option<Planes> {
        let mut recent = self.recent.iter();
        let (_, planes) = recent.find(|(shown, _)| shown.contains(&index))?;
        Some(planes.clone())
    }

    /// Reads on until the frame shown at `index` is among the recent ones, unless it comes earlier.
    fn read_to(&mut self, index: i64) -> Result<()> {
        while let Some((start, sample)) = self.next.take_if(|(next, _)| *next <= index) {
            self.advance()?;
            let end = self.next.as_ref().map_or(i64::MAX, |(next, _)| *next);
            // The ones before it are for stepping back.
            if end > index + 1 - self.capacity as i64 {
                self.keep(start..end, &sample)?;
            }
            std::thread::sleep(self.pause);
        }
        Ok(())
    }

    /// Copies a frame out of the decoder, which needs its few textures back.
    fn keep(&mut self, shown: Range<i64>, sample: &IMFSample) -> Result<()> {
        let [w, h] = [self.media.width as usize, self.media.height as usize];
        let planes = if self.recent.len() < self.capacity {
            Texture::planes(&self.card.0, [w, h])?
        } else {
            self.recent.pop_front().unwrap().1
        };
        let [left, top] = self.corner;
        let area = D3D11_BOX {
            left,
            top,
            front: 0,
            right: left + w as u32,
            bottom: top + h as u32,
            back: 1,
        };
        // SAFETY: The buffer keeps its texture alive, and the area is inside both textures.
        unsafe {
            // Fails if the frame was decoded in memory.
            let buffer = sample.GetBufferByIndex(0)?.cast::<IMFDXGIBuffer>()?;
            let mut decoded: Option<ID3D11Texture2D> = None;
            buffer.GetResource(&ID3D11Texture2D::IID, (&raw mut decoded).cast())?;
            let decoded = decoded.context("Windows returned no texture")?;
            let slice = buffer.GetSubresourceIndex()?;
            self.context.CopySubresourceRegion(
                &planes[0].raw,
                0,
                0,
                0,
                0,
                &decoded,
                slice,
                Some(&area),
            );
        }
        self.recent.push_back((shown, planes));
        Ok(())
    }
}

#[cfg(test)]
impl Video {
    /// Makes the next frame that is not among the recent ones fail.
    pub(crate) fn break_decoder(&mut self) {
        // SAFETY: The reader is alive.
        unsafe { self.stream.reader.SetStreamSelection(VIDEO, false).unwrap() };
    }
}
