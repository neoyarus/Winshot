//! Frames from Windows Graphics Capture, cropped to the region.

use crate::{
    StartCancellation,
    clock::SECOND,
    config::Region,
    gpu::{self, Gpu, Readback, box_of},
    pixels::{Area, Patch},
    writer::Mp4Writer,
};
use anyhow::{Context, Result, bail, ensure};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus,
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::Common::*, Dxgi::IDXGIDevice, Gdi::*},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::{Interface, factory},
};

/// Tells the engine that something happened. Called from Windows' threads.
pub trait Notify: Send + Sync + 'static {
    fn frame(&self);
    fn lost(&self);
}

/// Where frames come from. Tests use a synthetic one.
pub trait FrameSource {
    fn gpu(&self) -> Option<&Gpu>;
    fn start(
        &mut self,
        notify: std::sync::Arc<dyn Notify>,
        cancel: &StartCancellation,
    ) -> Result<()>;
    /// If separate pointer recording fails the captured picture must include it.
    fn restore_cursor(&mut self) -> Result<()>;
    /// Copies the newest frame into the canvas and returns when it was shown, if there is one.
    fn latest(&mut self, canvas: &mut Canvas) -> Result<Option<i64>>;
}

/// The newest clean picture, and a copy to draw effects on.
pub enum Canvas {
    Texture {
        gpu: Gpu,
        clean: ID3D11Texture2D,
        drawn: ID3D11Texture2D,
        readback: Readback,
        size: (usize, usize),
    },
    Memory {
        clean: Vec<u8>,
        drawn: Vec<u8>,
        size: (usize, usize),
    },
}

impl Canvas {
    pub fn new(gpu: Option<&Gpu>, width: usize, height: usize) -> Result<Self> {
        let size = (width, height);
        let Some(gpu) = gpu else {
            let clean = vec![0; width * height * 4];
            return Ok(Self::Memory {
                drawn: clean.clone(),
                clean,
                size,
            });
        };
        let bind = D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0);
        let texture = || gpu.texture(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, bind, false);
        Ok(Self::Texture {
            gpu: gpu.clone(),
            clean: texture()?,
            drawn: texture()?,
            readback: Readback::default(),
            size,
        })
    }

    fn load_texture(&mut self, source: &ID3D11Texture2D, x: usize, y: usize) -> Result<()> {
        let Self::Texture {
            gpu, clean, size, ..
        } = self
        else {
            bail!("a texture needs a graphics canvas");
        };
        let area = box_of(Area {
            x,
            y,
            width: size.0,
            height: size.1,
        });
        unsafe {
            gpu.context
                .CopySubresourceRegion(&*clean, 0, 0, 0, 0, source, 0, Some(&area))
        };
        Ok(())
    }

    /// Loads tightly packed BGRA.
    #[cfg(test)]
    pub fn load_memory(&mut self, pixels: &[u8]) {
        match self {
            Self::Memory { clean, .. } => clean.copy_from_slice(pixels),
            Self::Texture {
                gpu, clean, size, ..
            } => unsafe {
                gpu.context.UpdateSubresource(
                    &*clean,
                    0,
                    None,
                    pixels.as_ptr().cast(),
                    size.0 as u32 * 4,
                    0,
                )
            },
        }
    }

    /// Sends the picture with its effects to the file.
    pub fn write(&mut self, patches: &[Patch], writer: &mut Mp4Writer, time: i64) -> Result<()> {
        match self {
            Self::Texture { clean, .. } if patches.is_empty() => writer.push_texture(clean, time),
            Self::Texture {
                gpu,
                clean,
                drawn,
                readback,
                size,
            } => {
                unsafe { gpu.context.CopyResource(&*drawn, &*clean) };
                gpu::draw(gpu, readback, drawn, *size, patches)?;
                writer.push_texture(drawn, time)
            }
            Self::Memory { clean, drawn, size } => {
                drawn.copy_from_slice(clean);
                let stride = size.0 * 4;
                for patch in patches {
                    if let Some(area) = patch.area(size.0, size.1) {
                        patch.blend(&mut drawn[area.y * stride + area.x * 4..], stride, area);
                    }
                }
                writer.push_bgra(drawn, stride, time)
            }
        }
    }
}

/// The monitor a region is on, and the part of the region that can be recorded.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub monitor: HMONITOR,
    /// The usable region in screen coordinates, with even sides.
    pub region: Region,
    /// The same region's corner relative to the monitor.
    pub offset: (usize, usize),
    pub scale: f32,
}

impl Target {
    /// The caller's thread must use physical pixels.
    pub fn find(region: Region) -> Result<Self> {
        let right = region.x.saturating_add_unsigned(region.width);
        let bottom = region.y.saturating_add_unsigned(region.height);
        let area = RECT {
            left: region.x,
            top: region.y,
            right,
            bottom,
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromRect(&area, MONITOR_DEFAULTTONULL);
            ensure!(
                !monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool(),
                "the recording area is not on a screen"
            );
            let screen = info.rcMonitor;
            let region = clip(region, screen)?;
            let (mut dpi, mut dpi_y) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            Ok(Self {
                monitor,
                region,
                offset: (
                    (region.x - screen.left) as usize,
                    (region.y - screen.top) as usize,
                ),
                scale: dpi as f32 / 96.0,
            })
        }
    }
}

/// Keeps what is inside the screen and makes the size even, which H.264 needs.
fn clip(region: Region, screen: RECT) -> Result<Region> {
    let left = region.x.max(screen.left);
    let top = region.y.max(screen.top);
    let right = region
        .x
        .saturating_add_unsigned(region.width)
        .min(screen.right);
    let bottom = region
        .y
        .saturating_add_unsigned(region.height)
        .min(screen.bottom);
    let (width, height) = ((right - left).max(0) & !1, (bottom - top).max(0) & !1);
    ensure!(width >= 2 && height >= 2, "the recording area is too small");
    Ok(Region {
        x: left,
        y: top,
        width: width as u32,
        height: height as u32,
    })
}

pub struct ScreenSource {
    gpu: Gpu,
    target: Target,
    fps: u32,
    show_cursor: bool,
    borderless: bool,
    capture: Option<Capture>,
}

struct Capture {
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrived: i64,
    closed: i64,
}

impl ScreenSource {
    pub fn request_borderless(cancel: &StartCancellation) -> Result<bool> {
        cancel.check()?;
        let request = match GraphicsCaptureAccess::RequestAccessAsync(
            GraphicsCaptureAccessKind::Borderless,
        ) {
            Ok(request) => request,
            Err(error) => {
                let code = error.code();
                log::debug!(target: "winshot_diagnostics", "Borderless screen capture unavailable: {code:?}");
                return Ok(false);
            }
        };
        let (send, completed) = std::sync::mpsc::channel();
        if request
            .when(move |result| {
                let _ = send.send(result);
            })
            .is_err()
        {
            return Ok(false);
        }
        loop {
            if cancel.is_cancelled() {
                let _ = request.Cancel();
                cancel.check()?;
            }
            match completed.recv_timeout(std::time::Duration::from_millis(15)) {
                Ok(result) => {
                    return Ok(
                        result.is_ok_and(|status| status == AppCapabilityAccessStatus::Allowed)
                    );
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
            }
        }
    }

    pub fn new(target: Target, fps: u32, show_cursor: bool, borderless: bool) -> Result<Self> {
        ensure!(
            GraphicsCaptureSession::IsSupported().unwrap_or(false),
            "screen recording needs Windows 10 version 1903 or later and a signed-in desktop"
        );
        Ok(Self {
            gpu: Gpu::new()?,
            target,
            fps,
            show_cursor,
            borderless,
            capture: None,
        })
    }

    /// Sets everything up without capturing anything yet.
    fn prepare(&self, notify: std::sync::Arc<dyn Notify>) -> Result<Capture> {
        unsafe {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop
                .CreateForMonitor(self.target.monitor)
                .context("this screen cannot be recorded")?;
            let device: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&self.gpu.device.cast::<IDXGIDevice>()?)?
                    .cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                item.Size()?,
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(self.show_cursor)?;
            if self.borderless {
                let _ = session.SetIsBorderRequired(false);
            }
            // Only Windows 11 24H2 has this. The engine limits the rate everywhere else.
            let _ = session.SetMinUpdateInterval(TimeSpan {
                Duration: SECOND / i64::from(self.fps),
            });
            let lost = notify.clone();
            let arrived = pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                notify.frame();
                Ok(())
            }))?;
            let closed = item.Closed(&TypedEventHandler::new(move |_, _| {
                lost.lost();
                Ok(())
            }))?;
            Ok(Capture {
                item,
                pool,
                session,
                arrived,
                closed,
            })
        }
    }
}

impl FrameSource for ScreenSource {
    fn gpu(&self) -> Option<&Gpu> {
        Some(&self.gpu)
    }

    fn restore_cursor(&mut self) -> Result<()> {
        self.show_cursor = true;
        if let Some(capture) = &self.capture {
            capture.session.SetIsCursorCaptureEnabled(true)?;
        }
        Ok(())
    }

    fn start(
        &mut self,
        notify: std::sync::Arc<dyn Notify>,
        cancel: &StartCancellation,
    ) -> Result<()> {
        let capture = self.prepare(notify)?;
        cancel.check()?;
        self.capture
            .insert(capture)
            .session
            .StartCapture()
            .context("Windows did not start the screen recording")
    }

    fn latest(&mut self, canvas: &mut Canvas) -> Result<Option<i64>> {
        let Some(capture) = &self.capture else {
            return Ok(None);
        };
        let mut newest = None;
        while let Ok(frame) = capture.pool.TryGetNextFrame() {
            if let Some(old) = newest.replace(frame) {
                old.Close()?;
            }
        }
        let Some(frame) = newest else {
            return Ok(None);
        };
        let (x, y) = self.target.offset;
        let region = self.target.region;
        let size = frame.ContentSize()?;
        ensure!(
            x + region.width as usize <= size.Width as usize
                && y + region.height as usize <= size.Height as usize,
            "the screen's resolution changed"
        );
        let texture: ID3D11Texture2D = unsafe {
            frame
                .Surface()?
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?
        };
        canvas.load_texture(&texture, x, y)?;
        let time = frame.SystemRelativeTime()?.Duration;
        frame.Close()?;
        Ok(Some(time))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.closed);
        let _ = self.pool.RemoveFrameArrived(self.arrived);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;

    impl Notify for Quiet {
        fn frame(&self) {
            panic!("nothing may be captured");
        }
        fn lost(&self) {}
    }

    #[test]
    fn a_capture_can_be_prepared_without_starting_it() {
        crate::input::use_physical_pixels();
        let _com = crate::mf::Com::new();
        // There is no screen in a service session.
        let Ok(target) = Target::find(Region {
            x: 0,
            y: 0,
            width: 101,
            height: 100,
        }) else {
            return;
        };
        assert_eq!((target.region.width, target.region.height), (100, 100));
        if let Ok(source) = ScreenSource::new(target, 30, true, false) {
            source.prepare(std::sync::Arc::new(Quiet)).unwrap();
        }
    }

    #[test]
    fn regions_are_clipped_to_the_screen_and_even() {
        let screen = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let region = |x, y, width, height| Region {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            clip(region(-100, 1000, 301, 301), screen).unwrap(),
            region(-100, 1000, 100, 80)
        );
        assert_eq!(
            clip(region(-1900, 10, 101, 33), screen).unwrap(),
            region(-1900, 10, 100, 32)
        );
        assert!(clip(region(10, 10, 100, 100), screen).is_err());
        assert!(clip(region(-50, 10, 1, 100), screen).is_err());
        assert!(clip(region(i32::MAX, 0, u32::MAX, 5), screen).is_err());
    }
}
