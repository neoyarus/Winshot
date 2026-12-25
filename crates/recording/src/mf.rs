//! Small wrappers around COM and Media Foundation.

use anyhow::{Context, Result};
use std::{marker::PhantomData, path::Path};
use windows::Win32::{
    Media::MediaFoundation::*,
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
};
use windows::core::{GUID, HSTRING, Interface, PWSTR};

/// Keeps COM ready on this thread.
pub(crate) struct Com {
    owned: bool,
    // COM must be released on the thread that initialized it.
    _thread: PhantomData<*const ()>,
}

impl Com {
    pub fn new() -> Self {
        // This fails harmlessly when the thread already uses a single-threaded apartment.
        let owned = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        Self {
            owned,
            _thread: PhantomData,
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CoUninitialize() };
        }
    }
}

/// Keeps COM and Media Foundation ready. Drop it after everything created with it.
pub struct MediaFoundation {
    _com: Com,
}

impl MediaFoundation {
    pub fn new() -> Result<Self> {
        let com = Com::new();
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
            .context("Windows media features are not available")?;
        Ok(Self { _com: com })
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

pub fn attributes(size: u32) -> Result<IMFAttributes> {
    let mut value = None;
    unsafe { MFCreateAttributes(&mut value, size) }?;
    value.context("Windows did not create media attributes")
}

pub fn path(path: &Path) -> HSTRING {
    HSTRING::from(path.as_os_str())
}

pub fn pack(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

pub fn unpack(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

pub fn string(source: &IMFAttributes, key: &GUID) -> Option<String> {
    let mut text = PWSTR::null();
    let mut length = 0;
    unsafe {
        source
            .GetAllocatedString(key, &mut text, &mut length)
            .ok()?;
        take_string(text)
    }
}

/// Copies and frees a string that Windows allocated with `CoTaskMemAlloc`.
///
/// # Safety
/// `text` must be null or such a string, and must not be used afterwards.
pub unsafe fn take_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let value = unsafe { text.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(text.0 as _)) };
    value
}

pub fn video_type(width: u32, height: u32, fps: u32, subtype: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(kind)
    }
}

/// 16-bit PCM at 48 kHz.
pub fn pcm_type(channels: u32) -> Result<IMFMediaType> {
    audio_type(
        &MFAudioFormat_PCM,
        channels,
        96_000 * channels,
        2 * channels,
    )
}

pub fn aac_type(channels: u32) -> Result<IMFMediaType> {
    let rate = if channels == 1 { 16_000 } else { 24_000 };
    let kind = audio_type(&MFAudioFormat_AAC, channels, rate, 1)?;
    unsafe {
        kind.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        kind.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
    }
    Ok(kind)
}

fn audio_type(subtype: &GUID, channels: u32, rate: u32, align: u32) -> Result<IMFMediaType> {
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        kind.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
        kind.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
        kind.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        kind.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate)?;
        kind.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, align)?;
        Ok(kind)
    }
}

pub fn memory_buffer(data: &[u8]) -> Result<IMFMediaBuffer> {
    filled_buffer(data.len(), |buffer| buffer.copy_from_slice(data))
}

/// Makes a buffer of `length` bytes that `fill` writes.
pub fn filled_buffer(length: usize, fill: impl FnOnce(&mut [u8])) -> Result<IMFMediaBuffer> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(length as u32)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        if !data.is_null() {
            fill(std::slice::from_raw_parts_mut(data, length));
        }
        buffer.Unlock()?;
        buffer.SetCurrentLength(length as u32)?;
        Ok(buffer)
    }
}

pub fn sample(buffer: &IMFMediaBuffer, time: i64, duration: i64) -> Result<IMFSample> {
    unsafe {
        let sample = MFCreateSample()?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(duration)?;
        sample.AddBuffer(buffer)?;
        Ok(sample)
    }
}

/// Gives `read` the bytes of a one-dimensional buffer.
pub fn with_bytes<T>(sample: &IMFSample, read: impl FnOnce(&[u8]) -> T) -> Result<T> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = std::ptr::null_mut();
        let mut length = 0;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let result = read(if data.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(data, length as usize)
        });
        buffer.Unlock()?;
        Ok(result)
    }
}

/// Gives `read` a picture's bytes and stride. `rows` counts every plane. A bottom-up picture has a negative stride
/// and its slice starts at the last row.
pub fn with_picture<T>(
    sample: &IMFSample,
    rows: usize,
    row_bytes: usize,
    default_stride: isize,
    read: impl FnOnce(&[u8], isize) -> T,
) -> Result<T> {
    unsafe {
        let buffer = if sample.GetBufferCount()? == 1 {
            sample.GetBufferByIndex(0)?
        } else {
            sample.ConvertToContiguousBuffer()?
        };
        if let Ok(plane) = buffer.cast::<IMF2DBuffer>() {
            let mut first = std::ptr::null_mut();
            let mut pitch = 0;
            plane.Lock2D(&mut first, &mut pitch)?;
            let stride = pitch as isize;
            let start = if stride < 0 {
                first.offset(stride * (rows as isize - 1))
            } else {
                first
            };
            let length = stride.unsigned_abs() * (rows - 1) + row_bytes;
            let result = read(std::slice::from_raw_parts(start, length), stride);
            plane.Unlock2D()?;
            return Ok(result);
        }
        let mut data = std::ptr::null_mut();
        let mut length = 0;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let needed = default_stride.unsigned_abs() * (rows - 1) + row_bytes;
        let result = (!data.is_null() && length as usize >= needed).then(|| {
            read(
                std::slice::from_raw_parts(data, length as usize),
                default_stride,
            )
        });
        buffer.Unlock()?;
        result.context("a video frame was incomplete")
    }
}
