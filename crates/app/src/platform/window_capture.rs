//! One private frame for a selected window's Beautify preview. The frozen
//! desktop crop stays authoritative until this worker succeeds. On any error
//! the caller keeps that crop, without attempting another screen grab.

use super::desktop::{Region, SnapWindow};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use std::{
    mem::size_of,
    time::{Duration, Instant},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                DXGI_ERROR_WAS_STILL_DRAWING, IDXGIDevice,
            },
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        },
    },
    core::{Interface, factory},
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint},
    },
    UI::WindowsAndMessaging::*,
};

/// Called on the capture worker after an explicit window snap. Only the
/// requested physical desktop rectangle is transferred to CPU memory.
pub fn snapped(window: SnapWindow, area: Region) -> Result<RgbaImage> {
    validate(window, area)?;
    let original = Window::inspect(window, area)?;
    let _apartment = Apartment::enter()?;
    ensure!(
        GraphicsCaptureSession::IsSupported()?,
        "Window capture is unavailable"
    );
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // Bind directly to the chosen HWND. Do not enumerate or capture a monitor.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(HWND(window.id as _))? };
    let size = item.Size()?;
    let crop = original.crop(area, (size.Width, size.Height))?;
    let device = create_device()?;
    let direct: IDirect3DDevice =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()? };
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &direct,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )?;
    let mut capture = Capture {
        session: pool.CreateCaptureSession(&item)?,
        pool,
        token: None,
    };
    capture.session.SetIsCursorCaptureEnabled(false)?;
    let (notify, ready) = crossbeam_channel::bounded(1);
    capture.token = Some(
        capture
            .pool
            .FrameArrived(&TypedEventHandler::new(move |_, _| {
                let _ = notify.try_send(());
                Ok(())
            }))?,
    );
    // Setting up the graphics device may take longer than the window did
    // to close, move, or become unavailable. Check again before starting.
    ensure!(
        Window::inspect(window, area)? == original,
        "Selected window changed"
    );
    let deadline = Instant::now() + Duration::from_millis(900);
    capture.session.StartCapture()?;
    ready
        .recv_deadline(deadline)
        .context("No frame arrived from the selected window")?;
    let frame = capture.pool.TryGetNextFrame()?;
    let result = read_frame(&device, &frame, (size.Width, size.Height), crop, deadline);
    let _ = frame.Close();
    drop(frame);
    drop(capture);
    ensure!(
        Window::inspect(window, area)? == original,
        "Selected window changed"
    );
    result
}

struct Apartment;
impl Apartment {
    fn enter() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: Option<i64>,
}
impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            let _ = self.pool.RemoveFrameArrived(token);
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn valid_size(rect: Region) -> bool {
    rect.w > 0
        && rect.h > 0
        && rect.w <= 16_384
        && rect.h <= 16_384
        && u64::from(rect.w) * u64::from(rect.h) <= 64_000_000
        && rect.x.checked_add_unsigned(rect.w).is_some()
        && rect.y.checked_add_unsigned(rect.h).is_some()
}

fn validate(window: SnapWindow, area: Region) -> Result<()> {
    ensure!(
        window.id != 0 && window.process_id != 0 && window.process_id != std::process::id(),
        "The selection has no external window"
    );
    ensure!(
        valid_size(window.bounds) && valid_size(area) && window.bounds.clip(area) == Some(area),
        "Selection is outside the snapped window"
    );
    Ok(())
}

// Visit only displays touched by the area. A virtual desktop bounding box
// can also contain gaps between monitors, including at negative origins.
fn on_displays(area: Region, monitor: impl Fn(i32, i32) -> Option<Region>) -> bool {
    let mut pending = vec![area];
    for _ in 0..128 {
        let Some(rect) = pending.pop() else {
            return true;
        };
        let Some(tile) = monitor(rect.x, rect.y).and_then(|m| rect.clip(m)) else {
            return false;
        };
        if (tile.x, tile.y) != (rect.x, rect.y) {
            return false;
        }
        if tile.w < rect.w {
            pending.push(Region::new(tile.right(), tile.y, rect.w - tile.w, tile.h));
        }
        if tile.h < rect.h {
            pending.push(Region::new(rect.x, tile.bottom(), rect.w, rect.h - tile.h));
        }
    }
    pending.is_empty()
}

fn display(x: i32, y: i32) -> Option<Region> {
    unsafe {
        let id = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        (!id.is_null() && GetMonitorInfoW(id, &mut info) != 0)
            .then(|| Region::from_rect(info.rcMonitor))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    thread: u32,
    class: u16,
    visible: Region,
    outer: Region,
}

impl Window {
    fn inspect(window: SnapWindow, area: Region) -> Result<Self> {
        ensure!(on_displays(area, display), "Selection is off screen");
        let hwnd = window.id as _;
        let mut pid = 0;
        let mut info = WINDOWINFO {
            cbSize: size_of::<WINDOWINFO>() as u32,
            ..Default::default()
        };
        let mut cloaked = 0u32;
        let mut affinity = WDA_NONE;
        let mut bounds = RECT::default();
        unsafe {
            let thread = GetWindowThreadProcessId(hwnd, &mut pid);
            ensure!(
                thread != 0
                    && pid == window.process_id
                    && IsWindowVisible(hwnd) != 0
                    && IsIconic(hwnd) == 0
                    && GetAncestor(hwnd, GA_ROOT) == hwnd
                    && hwnd != GetDesktopWindow()
                    && hwnd != GetShellWindow(),
                "The selected window is no longer visible"
            );
            ensure!(
                GetWindowInfo(hwnd, &mut info) != 0
                    && info.dwStyle & WS_CHILD == 0
                    && info.dwExStyle & WS_EX_TRANSPARENT == 0,
                "Invalid window selection"
            );
            let mut class = [0u16; 256];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            ensure!(
                len > 0
                    && !matches!(
                        String::from_utf16_lossy(&class[..len as usize]).as_str(),
                        "Progman"
                            | "WorkerW"
                            | "Shell_TrayWnd"
                            | "Shell_SecondaryTrayWnd"
                            | "tooltips_class32"
                            | "SysShadow"
                    ),
                "No application window was selected"
            );
            ensure!(
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED as u32,
                    (&mut cloaked as *mut u32).cast(),
                    size_of::<u32>() as u32
                ) >= 0
                    && cloaked == 0,
                "The selected window is cloaked"
            );
            // Some ordinary third-party windows do not expose their affinity.
            // Graphics Capture itself always enforces system exclusions.
            ensure!(
                GetWindowDisplayAffinity(hwnd, &mut affinity) == 0 || affinity == WDA_NONE,
                "Window capture is restricted"
            );
            let outer = Region::from_rect(info.rcWindow);
            let visible = if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut bounds as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) >= 0
            {
                Region::from_rect(bounds)
            } else {
                outer
            };
            ensure!(visible == window.bounds, "Window moved or resized");
            Ok(Self {
                thread,
                class: info.atomWindowType,
                visible,
                outer,
            })
        }
    }

    // Depending on the window chrome, WGC can expose the DWM frame or the
    // outer rectangle including invisible resize handles. Never scale or guess.
    fn crop(self, area: Region, size: (i32, i32)) -> Result<Region> {
        let matches = |rect: Region| valid_size(rect) && size == (rect.w as i32, rect.h as i32);
        let frame = if matches(self.visible) {
            ensure!(
                !matches(self.outer) || self.outer == self.visible,
                "Ambiguous window origin"
            );
            self.visible
        } else {
            ensure!(matches(self.outer), "Window size changed");
            self.outer
        };
        ensure!(
            valid_size(area)
                && self.visible.clip(area) == Some(area)
                && frame.clip(area) == Some(area),
            "The captured frame does not contain the selection"
        );
        Ok(area.local(frame))
    }
}

fn create_device() -> Result<ID3D11Device> {
    let create = |driver| {
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        device.context("Direct3D is unavailable")
    };
    let device = create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
    unsafe {
        let _ = device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
    }
    Ok(device)
}

fn read_frame(
    device: &ID3D11Device,
    frame: &Direct3D11CaptureFrame,
    expected: (i32, i32),
    crop: Region,
    deadline: Instant,
) -> Result<RgbaImage> {
    let size = frame.ContentSize()?;
    ensure!(
        (size.Width, size.Height) == expected,
        "Window resized during capture"
    );
    let source: ID3D11Texture2D = unsafe {
        frame
            .Surface()?
            .cast::<IDirect3DDxgiInterfaceAccess>()?
            .GetInterface()?
    };
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        source.GetDesc(&mut desc);
    }
    ensure!(
        desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
            && desc.SampleDesc.Count == 1
            && crop.right() as u32 <= desc.Width
            && crop.bottom() as u32 <= desc.Height,
        "Invalid window texture"
    );
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: crop.w,
        Height: crop.h,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let patch = D3D11_BOX {
        left: crop.x as u32,
        top: crop.y as u32,
        right: crop.right() as u32,
        bottom: crop.bottom() as u32,
        front: 0,
        back: 1,
    };
    let context = unsafe { device.GetImmediateContext()? };
    let mut staging = None;
    unsafe {
        device.CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
    }
    let staging = staging.context("No staging texture for window capture")?;
    unsafe {
        context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &source, 0, Some(&patch));
        context.Flush();
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    loop {
        ensure!(Instant::now() < deadline, "Window frame readback timed out");
        match unsafe {
            context.Map(
                &staging,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped),
            )
        } {
            Ok(()) => break,
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(e) => return Err(e.into()),
        }
    }
    // Map succeeded on a BGRA8 staging surface allocated at crop.w × crop.h.
    let result = unsafe { copy_pixels(mapped, crop.w, crop.h) };
    unsafe {
        context.Unmap(&staging, 0);
    }
    result
}

/// # Safety
/// `mapped` must describe a live BGRA8 mapping at least `w` by `h` pixels.
unsafe fn copy_pixels(mapped: D3D11_MAPPED_SUBRESOURCE, w: u32, h: u32) -> Result<RgbaImage> {
    let pitch = mapped.RowPitch as usize;
    let width = w as usize * 4;
    ensure!(
        !mapped.pData.is_null()
            && pitch >= width
            && pitch
                .checked_mul(h as usize)
                .is_some_and(|n| n <= isize::MAX as usize),
        "Invalid window row stride"
    );
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(width * h as usize)?;
    let mut painted = false;
    for y in 0..h as usize {
        // The staging texture is still mapped, with w BGRA texels in each
        // row. Ignore any driver padding beyond the last pixel.
        let row =
            unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * pitch), width) };
        for &[b, g, r, a] in row.as_chunks::<4>().0 {
            let p = straight([b, g, r, a]);
            painted |= p[0] != 0 || p[1] != 0 || p[2] != 0;
            pixels.extend_from_slice(&p);
        }
    }
    // Protected or unsupported surfaces sometimes produce a solid blank.
    ensure!(painted, "Window did not provide any pixels");
    RgbaImage::from_raw(w, h, pixels).context("Incomplete window frame")
}

fn straight([b, g, r, a]: [u8; 4]) -> [u8; 4] {
    match a {
        0 => [0; 4],
        255 => [r, g, b, 255],
        _ => {
            let channel =
                |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
            [channel(r), channel(g), channel(b), a]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDS: Region = Region::new(-1700, -320, 1200, 800);
    const SELECTED: SnapWindow = SnapWindow {
        bounds: BOUNDS,
        id: 700,
        process_id: 0x7fff_ffff,
        allow_elements: true,
    };
    const TARGET: Window = Window {
        visible: BOUNDS,
        outer: Region::new(-1708, -322, 1216, 810),
        thread: 7,
        class: 9,
    };

    #[test]
    fn invalid_selections_are_rejected_before_using_windows() {
        for candidate in [
            SnapWindow { id: 0, ..SELECTED },
            SnapWindow {
                process_id: 0,
                ..SELECTED
            },
            SnapWindow {
                process_id: std::process::id(),
                ..SELECTED
            },
            SnapWindow {
                bounds: Region::new(0, 0, 0, 0),
                ..SELECTED
            },
            SnapWindow {
                bounds: Region::new(0, 0, 16385, 1),
                ..SELECTED
            },
            SnapWindow {
                bounds: Region::new(0, 0, 12000, 12000),
                ..SELECTED
            },
            SnapWindow {
                bounds: Region::new(i32::MAX - 1, 0, 800, 100),
                ..SELECTED
            },
        ] {
            assert!(validate(candidate, candidate.bounds).is_err());
        }
        for region in [
            Region::new(-1701, -320, 1200, 800),
            Region::new(-1700, -320, 1201, 800),
            Region::new(-1700, -319, 1200, 800),
            Region::new(-1700, -320, 1, 0),
            Region::new(-500, -320, 20, 20),
        ] {
            assert!(validate(SELECTED, region).is_err());
        }
        assert!(validate(SELECTED, BOUNDS).is_ok());
    }

    #[test]
    fn subtracts_the_correct_origin_for_each_frame_kind() {
        let patch = Region::new(-1600, -300, 300, 100);
        assert_eq!(
            TARGET.crop(patch, (1200, 800)).unwrap(),
            Region::new(100, 20, 300, 100)
        );
        assert_eq!(
            TARGET.crop(patch, (1216, 810)).unwrap(),
            Region::new(108, 22, 300, 100)
        );
        assert_eq!(
            TARGET.crop(BOUNDS, (1216, 810)).unwrap(),
            Region::new(8, 2, 1200, 800)
        );
        for size in [(1199, 800), (1200, 810), (-1, 0), (0, 0)] {
            assert!(TARGET.crop(BOUNDS, size).is_err());
        }
        let ambiguous = Window {
            outer: Region {
                x: BOUNDS.x - 1,
                ..BOUNDS
            },
            ..TARGET
        };
        assert!(ambiguous.crop(patch, (1200, 800)).is_err());
        assert!(TARGET.crop(TARGET.outer, (1216, 810)).is_err());
    }

    #[test]
    fn monitor_gaps_and_offscreen_regions_cannot_be_read() {
        let monitors = [
            Region::new(-1920, -240, 1920, 1080),
            Region::new(0, 0, 1920, 1080),
            Region::new(1920, -240, 1280, 1024),
        ];
        let monitor = |x, y| monitors.into_iter().find(|m| m.contains(x, y));
        assert!(on_displays(Region::new(-1600, -200, 1200, 800), monitor));
        assert!(on_displays(Region::new(-200, 0, 2400, 500), monitor));
        assert!(!on_displays(Region::new(-200, -10, 2400, 500), monitor));
        assert!(!on_displays(Region::new(-4000, 0, 10, 10), monitor));
        assert!(!on_displays(Region::new(0, 1040, 200, 50), monitor));
    }

    #[test]
    fn padded_bgra_rows_preserve_window_alpha_and_reject_blank_frames() {
        let mut bytes = [
            1u8, 2, 3, 255, 20, 40, 60, 128, 200, 200, 200, 200, 79, 14, 56, 0, 255, 100, 0, 255,
            200, 200, 200, 200,
        ];
        let map = D3D11_MAPPED_SUBRESOURCE {
            pData: bytes.as_mut_ptr().cast(),
            RowPitch: 12,
            DepthPitch: 24,
        };
        // These rows are owned by the test. No capture device or real HWND
        // is created or queried.
        let image = unsafe { copy_pixels(map, 2, 2) }.unwrap();
        assert_eq!(
            image.as_raw(),
            &[3, 2, 1, 255, 120, 80, 40, 128, 0, 0, 0, 0, 0, 100, 255, 255]
        );
        bytes.fill(0);
        let map = D3D11_MAPPED_SUBRESOURCE {
            pData: bytes.as_mut_ptr().cast(),
            RowPitch: 12,
            DepthPitch: 24,
        };
        assert!(unsafe { copy_pixels(map, 2, 2) }.is_err());
    }
}
