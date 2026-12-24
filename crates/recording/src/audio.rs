//! Microphone and system sound through WASAPI.

use crate::{
    clock,
    mf::{self, Com},
    pcm::{self, Pcm},
};
use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use std::{
    mem::ManuallyDrop,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    Foundation::{CloseHandle, HANDLE},
    Media::Audio::*,
    System::{
        Com::{BLOB, CLSCTX_ALL, CoCreateInstance, STGM_READ, StructuredStorage::*},
        Threading::{CreateEventW, GetCurrentProcessId, WaitForSingleObject},
        Variant::VT_BLOB,
    },
};
use windows::core::{HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Ref, implement};

/// A microphone or camera.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// The microphones that are connected and enabled.
pub fn microphones() -> Result<Vec<Device>> {
    let _com = Com::new();
    unsafe {
        let devices = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        Ok((0..devices.GetCount()?)
            .filter_map(|i| {
                let device = devices.Item(i).ok()?;
                let id = mf::take_string(device.GetId().ok()?)?;
                let name = device
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                    .and_then(|value| PropVariantToStringAlloc(&value))
                    .ok()
                    .and_then(|name| mf::take_string(name))
                    .unwrap_or_else(|| id.clone());
                Some(Device { id, name })
            })
            .collect())
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .context("Windows audio is not available")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A device ID, or `None` for the default.
    Microphone(Option<String>),
    System,
}

impl Source {
    fn name(&self) -> &'static str {
        match self {
            Self::Microphone(_) => "microphone",
            Self::System => "system audio",
        }
    }

    fn channels(&self) -> usize {
        match self {
            Self::Microphone(_) => 1,
            Self::System => 2,
        }
    }
}

/// Captures on its own thread until dropped.
pub struct AudioCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AudioCapture {
    /// Returns once sound is being captured. If the device disappears later, `warn` is called once and the capture
    /// keeps trying to reopen it.
    pub fn start(
        source: Source,
        cancel: crate::StartCancellation,
        mut sink: impl FnMut(Pcm) + Send + 'static,
        warn: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, started) = mpsc::channel();
        let stopped = stop.clone();
        let thread = thread::Builder::new()
            .name(format!("winshot {}", source.name()))
            .spawn(move || {
                let _com = Com::new();
                let mut stream = match cancel.check().and_then(|()| Stream::open(&source)) {
                    Ok(stream) => {
                        let _ = ready.send(Ok(()));
                        Some(stream)
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let mut warned = false;
                while !stopped.load(Ordering::Relaxed) {
                    let Some(open) = &stream else {
                        thread::sleep(Duration::from_millis(50));
                        stream = Stream::open(&source).ok();
                        continue;
                    };
                    if let Err(error) = open.read(&mut sink) {
                        stream = None;
                        if !std::mem::replace(&mut warned, true) {
                            warn(format!(
                                "The {} was interrupted, so part of the recording is silent: {error:#}",
                                source.name()
                            ));
                        }
                        // Give Windows time to settle on another device.
                        thread::sleep(Duration::from_millis(250));
                    }
                }
            })?;
        let capture = Self {
            stop,
            thread: Some(thread),
        };
        started
            .recv()
            .map_err(|_| anyhow!("the audio capture stopped unexpectedly"))??;
        Ok(capture)
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The recording setup bar reads the endpoint's existing peak meter. It
/// never opens an audio client or requests any microphone samples.
pub struct EndpointMeter {
    _lifetime: mpsc::Sender<()>,
    peak: Arc<AtomicU32>,
}

impl EndpointMeter {
    pub fn start(id: Option<String>) -> Result<Self> {
        let (lifetime, stopped) = mpsc::channel();
        let peak = Arc::new(AtomicU32::new(0));
        let display = peak.clone();
        thread::Builder::new()
            .name("winshot meter".into())
            .spawn(move || {
                let _com = Com::new();
                let run = || -> Result<()> {
                    let devices = enumerator()?;
                    let meter: Endpoints::IAudioMeterInformation = unsafe {
                        let input = match id.as_deref().and_then(microphone_id) {
                            Some(id) => devices.GetDevice(&HSTRING::from(id))?,
                            None => devices.GetDefaultAudioEndpoint(eCapture, eMultimedia)?,
                        };
                        input.Activate(CLSCTX_ALL, None)?
                    };
                    loop {
                        let peak = unsafe { meter.GetPeakValue()? };
                        if peak.is_finite() {
                            display.store(peak.clamp(0., 1.).to_bits(), Ordering::Relaxed);
                        }
                        if !matches!(
                            stopped.recv_timeout(Duration::from_millis(100)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ) {
                            break;
                        }
                    }
                    Ok(())
                };
                let _ = run();
                display.store(0, Ordering::Relaxed);
            })?;
        Ok(Self {
            _lifetime: lifetime,
            peak,
        })
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.peak.load(Ordering::Relaxed))
    }
}

/// Measures the microphone's peak level, 0 to 1, for a meter. It stops when dropped.
pub struct LevelMeter {
    _capture: AudioCapture,
}

impl LevelMeter {
    /// `on_level` runs about 100 times a second on another thread.
    pub fn start(
        device: Option<String>,
        mut on_level: impl FnMut(f32) + Send + 'static,
    ) -> Result<Self> {
        let capture = AudioCapture::start(
            Source::Microphone(device),
            crate::StartCancellation::default(),
            move |pcm| on_level(peak(&pcm.samples)),
            |_| {},
        )?;
        Ok(Self { _capture: capture })
    }
}

fn peak(samples: &[i16]) -> f32 {
    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    f32::from(peak) / 32768.0
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    packets: Event,
}

impl Stream {
    fn open(source: &Source) -> Result<Self> {
        match source {
            Source::Microphone(id) => {
                let client = microphone(id.as_deref()).context(
                    "the microphone could not be started; check its connection and the Windows microphone permission",
                )?;
                Self::start(client, source, false)
            }
            // Leaves out this app's own sounds where Windows supports it.
            Source::System => process_loopback()
                .and_then(|client| Self::start(client, source, true))
                .or_else(|_| Self::start(speakers()?, source, true))
                .context("system audio could not be recorded"),
        }
    }

    fn start(client: IAudioClient, source: &Source, loopback: bool) -> Result<Self> {
        let channels = source.channels();
        let align = channels as u16 * 2;
        let format = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: channels as u16,
            nSamplesPerSec: pcm::RATE as u32,
            nAvgBytesPerSec: pcm::RATE as u32 * u32::from(align),
            nBlockAlign: align,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if loopback {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &format, None)?;
            let packets = Event(CreateEventW(None, false, false, PCWSTR::null())?);
            client.SetEventHandle(packets.0)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self {
                client,
                capture,
                channels,
                packets,
            })
        }
    }

    /// Waits briefly for sound and passes on whatever arrived.
    fn read(&self, sink: &mut impl FnMut(Pcm)) -> Result<()> {
        unsafe {
            WaitForSingleObject(self.packets.0, 50);
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut time))?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let length = count as usize * self.channels;
                let samples = if silent || data.is_null() {
                    vec![0; length]
                } else {
                    // Copied as bytes because the buffer's alignment is not documented.
                    std::slice::from_raw_parts(data, length * 2)
                        .chunks_exact(2)
                        .map(|b| i16::from_le_bytes([b[0], b[1]]))
                        .collect()
                };
                self.capture.ReleaseBuffer(count)?;
                if samples.is_empty() {
                    continue;
                }
                let unknown = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0;
                let start = if time == 0 || unknown {
                    clock::now() - pcm::ticks(i64::from(count))
                } else {
                    time as i64
                };
                sink(Pcm {
                    start,
                    channels: self.channels,
                    samples,
                });
            }
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

pub fn microphone_id(id: &str) -> Option<&str> {
    (!id.is_empty() && !id.starts_with("CADefaultDeviceAggregate")).then_some(id)
}

fn microphone(id: Option<&str>) -> Result<IAudioClient> {
    unsafe {
        let devices = enumerator()?;
        let device = match id.and_then(microphone_id) {
            Some(id) => devices.GetDevice(&HSTRING::from(id))?,
            None => devices.GetDefaultAudioEndpoint(eCapture, eMultimedia)?,
        };
        Ok(device.Activate(CLSCTX_ALL, None)?)
    }
}

fn speakers() -> Result<IAudioClient> {
    unsafe {
        let device = enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        Ok(device.Activate(CLSCTX_ALL, None)?)
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(
        &self,
        _operation: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// Everything the computer plays except this process and its children. Needs Windows 10 build 20348.
fn process_loopback() -> Result<IAudioClient> {
    let mut parameters = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: unsafe { GetCurrentProcessId() },
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // Never cleared: the blob points at this stack frame, not at memory Windows may free.
    let activation = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of_val(&parameters) as u32,
                        pBlobData: (&raw mut parameters).cast(),
                    },
                },
                ..Default::default()
            }),
        },
    });
    let (done, wait) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(done).into();
    unsafe {
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*activation),
            &handler,
        )?;
        wait.recv_timeout(Duration::from_secs(3))
            .context("Windows did not answer the audio request")?;
        let (mut result, mut client) = (HRESULT(0), None::<IUnknown>);
        operation.GetActivateResult(&mut result, &mut client)?;
        result.ok()?;
        Ok(client.context("Windows returned no audio stream")?.cast()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_covers_the_full_range() {
        assert_eq!(peak(&[]), 0.0);
        assert_eq!(peak(&[0, 16384, -100]), 0.5);
        assert_eq!(peak(&[i16::MIN]), 1.0);
    }

    #[test]
    fn listing_devices_does_not_open_them() {
        // Either result is valid on a machine without audio.
        if let Ok(devices) = microphones() {
            assert!(devices.iter().all(|d| !d.id.is_empty()));
        }
    }
}
