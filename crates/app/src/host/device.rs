//! Draws egui with Direct3D 11. A device stays ready between captures. Direct3D 12 also works, but AMD's driver then treats Winshot as a game: with
//! Anti-Lag or Enhanced Sync turned on, it ignores vertical sync and keeps a processor core busy.
use crate::platform::desktop::{self, Region};
use anyhow::{Context as _, Result};
use egui::{
    ImageData, TextureFilter, TextureId, TextureOptions, TextureWrapMode, ViewportId,
    ViewportIdSet,
    epaint::{ClippedPrimitive, ImageDelta, Primitive, Vertex},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE, HWND, LPARAM, LRESULT, POINT, WAIT_TIMEOUT, WPARAM},
        Graphics::{
            Direct3D::{Fxc::D3DCompile, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::{
                ClientToScreen, DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
                GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW,
                MonitorFromPoint, MonitorFromWindow,
            },
        },
        System::Threading::WaitForSingleObject,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SW_SHOWNA, ShowWindow,
            WINDOW_EX_STYLE, WNDCLASSW, WS_CHILD, WS_DISABLED,
        },
    },
    core::{Interface, Owned, PCSTR, PCWSTR, s, w},
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;

/// Also the layout of a GDI bitmap, so a screen copy needs no conversion.
const SCREEN: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

#[derive(Clone)]
pub struct Gpu {
    pub(crate) device: ID3D11Device,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    /// These two copy a screen.
    pub(crate) corner: ID3D11VertexShader,
    pub(crate) upright: ID3D11PixelShader,
}
// The device can be used from any thread. The UI thread draws with its immediate context. Other
// threads only make single calls to it, which its lock keeps apart.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

pub struct Texture(pub(crate) ID3D11ShaderResourceView);
unsafe impl Send for Texture {}

pub(crate) fn made<T>(result: windows::core::Result<()>, value: Option<T>) -> Result<T> {
    result?;
    value.context("Direct3D returned nothing")
}
fn compile(source: &str, entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            None,
        )
    };
    made(result, code)
}
fn bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
impl Gpu {
    pub(crate) fn create(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        Self::new(None, driver)
    }
    fn on(card: &IDXGIAdapter) -> Result<Self> {
        Self::new(Some(card), D3D_DRIVER_TYPE_UNKNOWN)
    }
    fn new(card: Option<&IDXGIAdapter>, driver: D3D_DRIVER_TYPE) -> Result<Self> {
        unsafe {
            let mut device = None;
            let result = D3D11CreateDevice(
                card,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            );
            let device = made(result, device)?;
            let threads = device.GetImmediateContext()?.cast::<ID3D11Multithread>()?;
            let _ = threads.SetMultithreadProtected(true);
            let windows = include_str!("shader.hlsl");
            let screens = include_str!("../platform/desktop/screen.hlsl");
            let (vs, ps) = (
                compile(windows, s!("vertex"), s!("vs_4_0"))?,
                compile(windows, s!("pixel"), s!("ps_4_0"))?,
            );
            let (corner_vs, upright_ps) = (
                compile(screens, s!("corner"), s!("vs_4_0"))?,
                compile(screens, s!("upright"), s!("ps_4_0"))?,
            );
            let (mut vertex, mut pixel, mut layout) = (None, None, None);
            let (mut corner, mut upright) = (None, None);
            let input = |name, format, offset| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                Format: format,
                AlignedByteOffset: offset,
                ..Default::default()
            };
            let fields = [
                input(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
                input(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
                input(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16),
            ];
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let raster = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ScissorEnable: true.into(),
                ..Default::default()
            };
            let (mut blending, mut rasterizer) = (None, None);
            Ok(Self {
                vertex: made(
                    device.CreateVertexShader(bytes(&vs), None, Some(&mut vertex)),
                    vertex,
                )?,
                pixel: made(
                    device.CreatePixelShader(bytes(&ps), None, Some(&mut pixel)),
                    pixel,
                )?,
                layout: made(
                    device.CreateInputLayout(&fields, bytes(&vs), Some(&mut layout)),
                    layout,
                )?,
                blend: made(
                    device.CreateBlendState(&blend, Some(&mut blending)),
                    blending,
                )?,
                raster: made(
                    device.CreateRasterizerState(&raster, Some(&mut rasterizer)),
                    rasterizer,
                )?,
                corner: made(
                    device.CreateVertexShader(bytes(&corner_vs), None, Some(&mut corner)),
                    corner,
                )?,
                upright: made(
                    device.CreatePixelShader(bytes(&upright_ps), None, Some(&mut upright)),
                    upright,
                )?,
                device,
            })
        }
    }
    fn texture(
        &self,
        [width, height]: [u32; 2],
        format: DXGI_FORMAT,
        usage: D3D11_USAGE,
        pixels: &[u8],
    ) -> Result<Texture> {
        anyhow::ensure!(
            pixels.len() == width as usize * height as usize * 4,
            "Invalid texture size"
        );
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let (mut texture, mut view) = (None, None);
        unsafe {
            let result = self
                .device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture));
            let texture = made(result, texture)?;
            let result = self
                .device
                .CreateShaderResourceView(&texture, None, Some(&mut view));
            made(result, view).map(Texture)
        }
    }
    fn card(&self) -> Result<IDXGIAdapter> {
        unsafe { Ok(self.device.cast::<IDXGIDevice>()?.GetAdapter()?) }
    }
    /// A driver update or reset removes the device.
    fn removed(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }
    /// Whether this is the same device.
    pub fn is(&self, other: &Self) -> bool {
        self.device == other.device
    }
    /// Send opaque BGRA pixels to a new texture. Works on any thread.
    pub fn upload(&self, width: u32, height: u32, pixels: &[u8]) -> Result<Texture> {
        self.texture([width, height], SCREEN, D3D11_USAGE_IMMUTABLE, pixels)
    }
}

#[derive(Default)]
struct State {
    gpu: Option<Gpu>,
    failed: bool,
    /// Screens can be plugged into several graphics cards, and only their own can show a window
    /// on them directly. These are the devices of the others.
    others: Vec<Gpu>,
    /// The devices that draw the open windows. The first one draws all that are not split.
    windows: Vec<Gpu>,
    pictures: HashMap<u64, Shown>,
    next: u64,
}
/// A texture that is not one of egui's own.
struct Shown {
    texture: Texture,
    options: TextureOptions,
    /// No other device can draw it.
    device: ID3D11Device,
}
impl State {
    fn insert(&mut self, shared: &Shared, shown: Shown) -> Picture {
        self.next += 1;
        self.pictures.insert(self.next, shown);
        Picture {
            id: TextureId::User(self.next),
            shared: shared.clone(),
        }
    }
}
/// The device that windows draw with, and textures made for it on other threads.
#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<State>>);
impl Shared {
    /// Waits if another thread is creating the device.
    pub fn gpu(&self) -> Option<Gpu> {
        let mut state = self.0.lock().unwrap();
        if state.gpu.as_ref().is_some_and(Gpu::removed) {
            state.gpu = None;
        }
        if state.gpu.is_none() && !state.failed {
            state.gpu = Gpu::create(D3D_DRIVER_TYPE_HARDWARE).ok();
            state.failed = state.gpu.is_none();
        }
        state.gpu.clone()
    }
    /// The devices of the cards that these screens are plugged into. `None` without Direct3D.
    pub fn of_screens(&self, screens: &[HMONITOR]) -> Option<Vec<Gpu>> {
        let main = self.gpu()?;
        let same = |card: &IDXGIAdapter, gpu: &Gpu| {
            let id = |card: &IDXGIAdapter| unsafe { card.GetDesc() }.map(|desc| desc.AdapterLuid);
            gpu.card()
                .and_then(|own| Ok(id(&own)? == id(card)?))
                .unwrap_or(false)
        };
        let cards = cards(&main.device).unwrap_or_default();
        let find = |screen: &HMONITOR| {
            let (card, _) = cards
                .iter()
                .find(|(_, outputs)| (outputs.iter()).any(|output| shows(output, *screen)))?;
            if same(card, &main) {
                return None;
            }
            let mut state = self.0.lock().unwrap();
            state.others.retain(|gpu| !gpu.removed());
            if let Some(gpu) = state.others.iter().find(|gpu| same(card, gpu)) {
                return Some(gpu.clone());
            }
            // The first card can still draw this screen, only slower.
            let gpu = Gpu::on(card)
                .inspect_err(|error| {
                    log::info!(target: "winshot_diagnostics", "A graphics card is not used: {error:#}");
                })
                .ok()?;
            state.others.push(gpu.clone());
            Some(gpu)
        };
        let find = |screen| find(screen).unwrap_or_else(|| main.clone());
        Some(screens.iter().map(find).collect())
    }
    /// Replace idle devices. The driver keeps a lot of memory with one that has drawn a large
    /// window.
    pub fn renew(&self) {
        let shared = self.clone();
        std::thread::spawn(move || {
            if let Ok(gpu) = Gpu::create(D3D_DRIVER_TYPE_HARDWARE) {
                let old = shared.0.lock().unwrap().gpu.replace(gpu);
                drop(old);
            }
            let others = shared.0.lock().unwrap().others.clone();
            let new = (others.iter()).filter_map(|gpu| Gpu::on(&gpu.card().ok()?).ok());
            let new = new.collect();
            shared.0.lock().unwrap().others = new;
        });
    }
    /// Let egui draw a texture. `None` if the windows now use another device.
    pub fn show(&self, gpu: &Gpu, texture: Texture) -> Option<Picture> {
        let mut state = self.0.lock().unwrap();
        if !state.windows.iter().any(|own| own.device == gpu.device) {
            return None;
        }
        let shown = Shown {
            texture,
            options: TextureOptions::NEAREST,
            device: gpu.device.clone(),
        };
        Some(state.insert(self, shown))
    }
    /// Let egui draw a texture that another device shares. `None` if the windows can't.
    pub fn open(&self, handle: isize) -> Option<Picture> {
        let mut state = self.0.lock().unwrap();
        let device = state.windows.first()?.device.clone();
        let (mut texture, mut view) = (None::<ID3D11Texture2D>, None);
        let view = unsafe {
            let handle = HANDLE(handle as *mut _);
            device.OpenSharedResource(handle, &mut texture).ok()?;
            let result = device.CreateShaderResourceView(&texture?, None, Some(&mut view));
            made(result, view).ok()?
        };
        let shown = Shown {
            texture: Texture(view),
            options: TextureOptions::LINEAR,
            device,
        };
        Some(state.insert(self, shown))
    }
    /// Create the devices in the background, before the first capture needs them.
    pub fn prepare(&self) {
        if !software() {
            let shared = self.clone();
            std::thread::spawn(move || {
                let screens: Vec<_> = desktop::screens().into_iter().map(screen).collect();
                shared.of_screens(&screens)
            });
        }
    }
}

pub struct Picture {
    pub id: TextureId,
    shared: Shared,
}
impl Drop for Picture {
    fn drop(&mut self) {
        if let TextureId::User(id) = self.id {
            self.shared.0.lock().unwrap().pictures.remove(&id);
        }
    }
}

fn software() -> bool {
    // DXGI does not offer display swap chains in session zero, even
    // when a hardware or WARP adapter can be enumerated.
    let mut id = 0;
    let session_zero = unsafe { ProcessIdToSessionId(std::process::id(), &mut id) != 0 && id == 0 };
    session_zero || std::env::var_os("WINSHOT_SOFTWARE").is_some()
}

/// The part of a window on one screen. A swap chain that covers several screens is only as fast
/// as the slowest of them, so each screen has its own.
struct Pane {
    area: Region,
    /// Which painter draws it.
    painter: usize,
    /// The window itself, or a child of it if it is split.
    hwnd: HWND,
    chain: IDXGISwapChain2,
    view: ID3D11RenderTargetView,
    /// Signaled when the screen has taken the last frame.
    taken: Owned<HANDLE>,
    ready: bool,
    /// When it was last drawn.
    shown: Option<Instant>,
    pace: Pace,
    /// The screen with most of this pane, and when it was asked for its rate.
    screen: Option<(HMONITOR, Instant)>,
    output: Option<IDXGIOutput>,
    /// Grows if refreshes take too long, as they do on a screen that waits for the next frame.
    stretched: u32,
    /// Windows combines the windows into one picture first, so frames are shown a refresh later.
    combined: bool,
    /// Whether the graphics card can replace a frame while the screen is being redrawn.
    replaces: bool,
    correction: Correction,
}
/// A screen is redrawn from top to bottom, and Windows places the pointer when that begins. A
/// predicted frame can be replaced right then with one that has the pointer's exact position. Only
/// what is at the very top has been drawn already.
#[derive(Clone, Copy, PartialEq)]
enum Correction {
    None,
    /// The screen will be redrawn with a predicted frame.
    Next,
    /// That has begun, with the pointer at this point.
    Now((i32, i32)),
    Done,
}
impl Pane {
    /// Whether the next frame will not have to wait behind another.
    fn ready(&mut self, limit: Duration) -> bool {
        let wait = || unsafe { WaitForSingleObject(*self.taken, limit.as_millis() as u32) };
        self.ready = self.ready || wait() != WAIT_TIMEOUT;
        self.ready
    }
    /// Keep up with a window that moves to another screen, or a screen that changes its rate.
    fn measure(&mut self, device: &ID3D11Device, now: Instant) {
        let screen = screen_of(self.hwnd, None);
        let known = self.screen.map(|(screen, _)| screen);
        if known != Some(screen) {
            let outputs = cards(device).unwrap_or_default().into_iter();
            let mut outputs = outputs.flat_map(|(_, outputs)| outputs);
            self.output = outputs.find(|output| shows(output, screen));
            self.stretched = 0;
        } else if (self.screen).is_some_and(|(_, at)| now < at + Duration::from_secs(1)) {
            return;
        }
        self.screen = Some((screen, now));
        self.pace.period = Duration::from_secs_f64(1. / refresh_rate(screen));
    }
    /// How this screen was drawn, for the log.
    fn report(&self, painters: &[Painter]) -> String {
        let card = painters[self.painter].gpu.card();
        let card = card.and_then(|card| Ok(unsafe { card.GetDesc()? }));
        let name = card.map_or_else(
            |_| "an unknown card".into(),
            |desc| String::from_utf16_lossy(&desc.Description),
        );
        let how = if self.combined {
            "combined by Windows"
        } else if self.corrects() {
            "shown directly, corrected"
        } else {
            "shown directly"
        };
        let (Region { w, h, .. }, rate) = (self.area, 1. / self.pace.period.as_secs_f64());
        let name = name.trim_end_matches('\0');
        format!("{w} x {h}, {rate:.0} Hz, {name}, {how}")
    }
    /// Whether a predicted frame can and should be corrected. On a fast screen, too much of it has
    /// been drawn by then, and a prediction is hardly ever wrong.
    fn corrects(&self) -> bool {
        self.replaces
            && !self.combined
            && !self.varies()
            && self.output.is_some()
            && self.pace.period > Duration::from_millis(8)
    }
    /// Wait for the refresh that shows the predicted frame. Returns false if it was too late for that.
    fn correct(&mut self) -> bool {
        self.correction = Correction::None;
        if !self.wait_for_refresh() {
            return false;
        }
        let (at, pointer) = (Instant::now(), desktop::cursor());
        if !self.ready(Duration::from_millis(2)) {
            return false;
        }
        self.pace.start(at, Some((at, Clock::Refresh)), false);
        self.correction = Correction::Now(pointer);
        true
    }
    /// Wait until the last frame should be on the screen.
    fn refresh(&mut self) -> Instant {
        // On a fast screen, the exact moment makes no difference.
        if self.pace.lead() < self.pace.period && !self.varies() && self.wait_for_refresh() {
            return Instant::now();
        }
        let due = self.pace.due();
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        due
    }
    /// Whether the screen has a variable rate. It refreshes when it gets a frame, so there is no
    /// use in waiting for that.
    fn varies(&self) -> bool {
        self.stretched >= 6
    }
    /// Returns false if that isn't possible.
    fn wait_for_refresh(&mut self) -> bool {
        let start = Instant::now();
        let output = self.output.as_ref();
        if output.is_none_or(|output| unsafe { output.WaitForVBlank() }.is_err()) {
            return false;
        }
        self.stretched = if start.elapsed() > self.pace.period.mul_f32(1.1) {
            self.stretched + 2
        } else {
            self.stretched.saturating_sub(1)
        };
        true
    }
}
struct Target {
    hwnd: HWND,
    size: [u32; 2],
    panes: Vec<Pane>,
    /// The painters that have this window's textures.
    painters: Vec<usize>,
    split: Split,
}
/// Every screen has its own rate, so a capture that covers several is split. But Windows takes
/// longer to open a window that already is. It therefore opens as a whole.
enum Split {
    /// The window is on one screen, or can move.
    Never,
    /// The areas on each screen and their painters. The time is that of the first frame.
    Later(Vec<(Region, usize)>, Option<Instant>),
    Done {
        /// Covered by the windows of the other panes once these are open.
        whole: Option<Box<Pane>>,
        opened: Option<Instant>,
    },
}
/// How long a window stays whole after its first frame. Nobody has started to drag by then.
const WHOLE: Duration = Duration::from_millis(60);

struct Buffer {
    raw: ID3D11Buffer,
    size: u32,
}
/// Everything that belongs to the immediate context.
struct Painter {
    gpu: Gpu,
    context: ID3D11DeviceContext,
    screen: ID3D11Buffer,
    vertices: Option<Buffer>,
    indices: Option<Buffer>,
    samplers: HashMap<TextureOptions, ID3D11SamplerState>,
    textures: HashMap<TextureId, (Texture, TextureOptions)>,
}
pub(super) struct Device {
    shared: Shared,
    /// One for each graphics card in use. The first draws all windows that are not split.
    painters: Vec<Painter>,
    targets: HashMap<ViewportId, Target>,
    software_only: bool,
}
impl Device {
    pub fn new(shared: Shared) -> Self {
        Self {
            shared,
            painters: vec![],
            targets: HashMap::new(),
            software_only: software(),
        }
    }
    /// Draw this window with Direct3D. `parts` are its areas on different screens. Returns false
    /// if it has to use GDI, as on some virtual displays.
    pub fn attach(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        size: [u32; 2],
        parts: &[Region],
        id: ViewportId,
    ) -> bool {
        if self.software_only {
            return false;
        }
        let result = self.try_attach(HWND(hwnd), size, parts, id);
        let mut state = self.shared.0.lock().unwrap();
        if result.is_err() {
            self.software_only = true;
            // Textures made for this device can't be shown either.
            (state.gpu, state.windows) = (None, vec![]);
        } else {
            state.windows = (self.painters.iter())
                .map(|painter| painter.gpu.clone())
                .collect();
        }
        result.is_ok()
    }
    fn try_attach(
        &mut self,
        hwnd: HWND,
        size: [u32; 2],
        parts: &[Region],
        id: ViewportId,
    ) -> Result<()> {
        if self.painters.is_empty() {
            let gpu = self.shared.gpu().context("Direct3D is unavailable")?;
            self.painters.push(Painter::new(gpu)?);
        }
        let size = size.map(|side| side.max(1));
        let whole = Region::new(0, 0, size[0], size[1]);
        let panes = vec![Pane::new(&self.painters, 0, hwnd, whole)?];
        let (mut painters, mut split) = (vec![0], Split::Never);
        if parts.len() > 1 {
            let areas = self.cards(hwnd, parts)?;
            painters.extend(areas.iter().map(|(_, painter)| *painter));
            painters.sort_unstable();
            painters.dedup();
            split = Split::Later(areas, None);
        }
        let target = Target {
            hwnd,
            size,
            panes,
            painters,
            split,
        };
        self.targets.insert(id, target);
        Ok(())
    }
    /// Each part of a window is drawn by the graphics card that its screen is plugged into.
    fn cards(&mut self, hwnd: HWND, parts: &[Region]) -> Result<Vec<(Region, usize)>> {
        let screens: Vec<_> = (parts.iter())
            .map(|&area| screen_of(hwnd, Some(area)))
            .collect();
        let cards = self.shared.of_screens(&screens);
        let mut areas = vec![];
        for (&area, card) in parts.iter().zip(cards.context("Direct3D is unavailable")?) {
            let own = |painter: &Painter| painter.gpu.device == card.device;
            let painter = match self.painters.iter().position(own) {
                Some(painter) => painter,
                None => {
                    self.painters.push(Painter::new(card)?);
                    self.painters.len() - 1
                }
            };
            areas.push((area, painter));
        }
        Ok(areas)
    }
    /// Follow a window's new size. Returns false if it is one to split and must be attached again.
    pub fn resize(&mut self, id: ViewportId, width: u32, height: u32) -> bool {
        let Some(target) = self.targets.get_mut(&id) else {
            return true;
        };
        if target.size == [width, height] || width == 0 || height == 0 {
            return true;
        }
        if !matches!(target.split, Split::Never) {
            if let Split::Done { .. } = target.split {
                discard(target.panes.iter().map(|pane| pane.hwnd));
            }
            self.targets.remove(&id);
            return false;
        }
        // Resizing fails while anything refers to the old buffers.
        for painter in &self.painters {
            unsafe { painter.context.ClearState() };
        }
        let mut target = self.targets.remove(&id).unwrap();
        let pane = target.panes.remove(0);
        if let Ok(pane) = pane.resized(&self.painters[0].gpu.device, width, height) {
            target.size = [width, height];
            target.panes.push(pane);
            self.targets.insert(id, target);
        }
        true
    }
    /// Wait until the screen at this point of the window can take a frame, or even until the last
    /// moment to draw it, to be `close` to the pointer. Returns false if that took time, in which
    /// the pointer has moved on: read the input first, then draw.
    pub fn ready(&mut self, id: ViewportId, (x, y): (i32, i32), close: bool) -> bool {
        let Some(target) = self.targets.get_mut(&id) else {
            return true;
        };
        let at = target.panes.iter().position(|p| p.area.contains(x, y));
        // This screen is also the first to be drawn.
        target.panes.swap(0, at.unwrap_or(0));
        if target.panes[0].ready {
            return true;
        }
        let now = Instant::now();
        for pane in &mut target.panes {
            pane.measure(&self.painters[pane.painter].gpu.device, now);
        }
        let pane = &mut target.panes[0];
        if pane.correction == Correction::Next && pane.correct() {
            return false;
        }
        let corrected = pane.correction == Correction::Done;
        pane.correction = Correction::None;
        let waited = !pane.ready(Duration::ZERO);
        if waited {
            pane.ready(PATIENCE);
            pane.ready = true;
        }
        let taken = Instant::now();
        // Some drivers take a frame long before they show it.
        let clock = if corrected {
            None
        } else if pane.pace.early(taken) {
            Some((pane.refresh(), Clock::Refresh))
        } else {
            waited.then_some((taken, Clock::Taken))
        };
        let now = Instant::now();
        let wait = pane.pace.start(now, clock, close) - now;
        std::thread::sleep(wait);
        clock.is_none() && wait.is_zero()
    }
    /// Where the pointer was when the refresh began, if the next frame corrects a predicted one.
    pub fn exact(&self, id: ViewportId) -> Option<(i32, i32)> {
        match self.targets.get(&id)?.panes[0].correction {
            Correction::Now(at) => Some(at),
            _ => None,
        }
    }
    /// When the frame that is drawn now will be on the screen, if that is known.
    pub fn shown(&self, id: ViewportId) -> Option<Instant> {
        let pane = &self.targets.get(&id)?.panes[0];
        Some(pane.pace.due? + u32::from(pane.combined) * pane.pace.period)
    }
    /// A `predicted` frame is corrected if possible. Returns when to paint again if a slower screen
    /// still shows an older frame.
    pub fn paint(
        &mut self,
        id: ViewportId,
        pixels_per_point: f32,
        primitives: &[ClippedPrimitive],
        textures: &egui::TexturesDelta,
        predicted: bool,
    ) -> Result<Option<Duration>> {
        let Some(target) = self.targets.get_mut(&id) else {
            return Ok(None);
        };
        for &i in &target.painters {
            for (id, change) in &textures.set {
                self.painters[i].update(*id, change)?;
            }
        }
        target.split_when_due(&self.painters);
        let state = self.shared.0.lock().unwrap();
        let mut loaded = vec![None; self.painters.len()];
        let mut behind = target.split_in();
        for (i, pane) in target.panes.iter_mut().enumerate() {
            // The other screens follow, each at its own rate.
            let since = pane.shown.map(|shown| shown.elapsed());
            let early = i > 0 && since.is_some_and(|t| t < pane.pace.period.mul_f32(0.75));
            if early || !pane.ready(Duration::ZERO) {
                // A screen that is turned off may not take frames at all, so ask less and less.
                let wait = since.unwrap_or_default().max(Duration::from_millis(4));
                behind = Some(behind.map_or(wait, |other: Duration| other.min(wait)));
                continue;
            }
            let painter = &mut self.painters[pane.painter];
            let meshes = &mut loaded[pane.painter];
            if meshes.is_none() {
                *meshes = Some(painter.load(target.size, pixels_per_point, primitives)?);
            }
            painter.draw(
                &pane.view,
                target.size,
                pane.area,
                pixels_per_point,
                meshes.as_ref().unwrap(),
                &state.pictures,
            )?;
            if let Correction::Now(_) = pane.correction {
                unsafe { pane.chain.Present(0, DXGI_PRESENT_ALLOW_TEARING).ok()? };
                pane.correction = Correction::Done;
            } else {
                unsafe { pane.chain.Present(1, DXGI_PRESENT(0)).ok()? };
                if i == 0 && predicted && pane.corrects() {
                    pane.correction = Correction::Next;
                }
            }
            let now = Instant::now();
            (pane.ready, pane.shown) = (false, Some(now));
            pane.pace.drawn(now);
            let mut shown = DXGI_FRAME_STATISTICS_MEDIA::default();
            let media = pane.chain.cast::<IDXGISwapChainMedia>();
            if media.is_ok_and(|m| unsafe { m.GetFrameStatisticsMedia(&mut shown) }.is_ok()) {
                pane.combined = shown.CompositionMode == DXGI_FRAME_PRESENTATION_MODE_COMPOSED;
            }
        }
        target.shown();
        drop(state);
        self.free(&textures.free);
        Ok(behind)
    }
    pub fn free<'a>(&mut self, textures: impl IntoIterator<Item = &'a TextureId>) {
        for id in textures {
            for painter in &mut self.painters {
                painter.textures.remove(id);
            }
        }
    }
    /// Close the swap chains of all other windows.
    pub fn keep(&mut self, windows: &ViewportIdSet) {
        let before = self.targets.len();
        let closed = self.targets.iter().filter(|(id, _)| !windows.contains(id));
        let split = closed.filter(|(_, target)| matches!(target.split, Split::Done { .. }));
        let screens = split.flat_map(|(_, target)| &target.panes);
        let screens: Vec<_> = screens.map(|pane| pane.report(&self.painters)).collect();
        if !screens.is_empty() {
            std::thread::spawn(move || {
                log::info!(target: "winshot_diagnostics", "Capture screens: {}", screens.join("; "));
            });
        }
        self.targets.retain(|id, _| windows.contains(id));
        if self.targets.len() < before {
            for painter in &self.painters {
                // A swap chain is destroyed only once the context lets go of it.
                unsafe {
                    painter.context.ClearState();
                    painter.context.Flush();
                }
            }
        }
        if self.targets.is_empty() {
            self.painters.clear();
            self.shared.0.lock().unwrap().windows.clear();
        } else if (self.targets.values().flat_map(|t| &t.painters)).all(|painter| *painter == 0) {
            self.painters.truncate(1);
        }
    }
}
/// What just told that the screen can take a frame.
#[derive(Clone, Copy, PartialEq)]
enum Clock {
    /// It has taken the last one. Windows can do that at another time than the screen refreshes.
    Taken,
    /// It has refreshed.
    Refresh,
}
impl Target {
    /// When this window needs another frame to be split.
    fn split_in(&self) -> Option<Duration> {
        let first = match &self.split {
            Split::Later(_, first) => first,
            // Windows forgets a frame that a window got before it was open.
            Split::Done { whole, .. } => return whole.as_ref().map(|_| Duration::from_millis(1)),
            Split::Never => return None,
        };
        let since = first.map_or(Duration::ZERO, |first| first.elapsed());
        Some(WHOLE.saturating_sub(since).max(Duration::from_millis(1)))
    }
    fn split_when_due(&mut self, painters: &[Painter]) {
        let Split::Later(areas, Some(first)) = &self.split else {
            return;
        };
        if first.elapsed() < WHOLE {
            return;
        }
        let mut children = vec![];
        let mut pane = |&(area, painter)| {
            children.push(child(self.hwnd, area)?);
            Pane::new(painters, painter, children[children.len() - 1], area)
        };
        let panes: Result<Vec<_>> = areas.iter().map(&mut pane).collect();
        match panes {
            Ok(panes) => {
                let whole = std::mem::replace(&mut self.panes, panes).pop();
                self.split = Split::Done {
                    whole: whole.map(Box::new),
                    opened: None,
                };
            }
            Err(error) => {
                log::info!(target: "winshot_diagnostics", "A capture stays whole: {error:#}");
                discard(children);
                self.split = Split::Never;
            }
        }
    }
    /// The panes have a new frame.
    fn shown(&mut self) {
        match &mut self.split {
            Split::Later(_, first) => {
                first.get_or_insert_with(Instant::now);
            }
            Split::Done { whole, opened } => {
                if let Some(at) = opened {
                    if at.elapsed() > Duration::from_millis(100) {
                        *whole = None;
                    }
                } else if self.panes.iter().all(|pane| pane.shown.is_some()) {
                    for pane in &self.panes {
                        let _ = unsafe { ShowWindow(pane.hwnd, SW_SHOWNA) };
                    }
                    *opened = Some(Instant::now());
                }
            }
            Split::Never => {}
        }
    }
}
/// Chooses when to draw a frame. The later that is, the closer the picture is to the pointer. But
/// a frame that is not done in time is only shown a whole refresh later.
struct Pace {
    /// The time between two refreshes.
    period: Duration,
    /// How long before it is due a frame should be done.
    spare: Duration,
    /// How long a frame takes, going by the slowest of the last few.
    cost: Duration,
    started: Option<Instant>,
    drawn: Instant,
    last: Option<(Instant, Clock)>,
    /// When the last frame is taken.
    due: Option<Instant>,
}
/// The graphics card finishes a frame in this time, and Windows needs some of it too.
const SPARE: Duration = Duration::from_millis(3);

impl Default for Pace {
    fn default() -> Self {
        Self {
            period: Duration::from_secs_f64(1. / 60.),
            spare: SPARE,
            cost: Duration::ZERO,
            started: None,
            drawn: Instant::now(),
            last: None,
            due: None,
        }
    }
}
impl Pace {
    /// When the last frame is on the screen, as far as that is known.
    fn due(&self) -> Instant {
        self.due.unwrap_or(self.drawn + self.period)
    }
    /// Whether it is too soon for that.
    fn early(&self, now: Instant) -> bool {
        now + Duration::from_millis(1) < self.due()
    }
    /// How long before it is due a frame has to be started. On a fast screen, that takes a whole
    /// refresh, and any pause would lose a frame.
    fn lead(&self) -> Duration {
        (self.spare + self.cost).min(self.period)
    }
    /// When to start drawing: `now`, when the screen can take a frame, or as late as possible to
    /// be `close` to the pointer. The clock tells when it could, if that was seen.
    fn start(&mut self, now: Instant, clock: Option<(Instant, Clock)>, close: bool) -> Instant {
        if let Some((at, clock)) = clock {
            let same = self.last.is_some_and(|(_, last)| last == clock);
            let late = |due| at > due + self.period / 2;
            self.spare = if same && self.due.is_some_and(late) {
                (self.spare + SPARE / 2).min(self.period)
            } else {
                SPARE.max(self.spare.saturating_sub(Duration::from_micros(1)))
            };
            self.last = Some((at, clock));
        }
        // After a longer break, the screen's rhythm is unknown.
        let recent = |(at, _): &(Instant, Clock)| now < *at + 4 * self.period;
        self.due = (self.last.filter(recent)).map(|(at, _)| at + self.period);
        let (mut start, lead) = (now, self.lead());
        if let Some(due) = &mut self.due {
            while *due < now {
                *due += self.period;
            }
            // If that has passed already, the frame can still be in time.
            if close {
                start = now.max(*due - lead);
            }
        }
        self.started = Some(start);
        start
    }
    fn drawn(&mut self, now: Instant) {
        self.drawn = now;
        // Another screen may have set the pace.
        if let Some(started) = self.started.take() {
            let cost = (now - started).min(self.period);
            self.cost = cost.max(self.cost * 7 / 8);
        }
        while let Some(due) = self.due.as_mut().filter(|due| **due <= now) {
            *due += self.period;
        }
    }
}
/// All graphics cards and the screens that are plugged into them. `device` can be on any of them.
fn cards(device: &ID3D11Device) -> Result<Vec<(IDXGIAdapter, Vec<IDXGIOutput>)>> {
    unsafe {
        let mut factory: IDXGIFactory1 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        if !factory.IsCurrent().as_bool() {
            // Only a new factory notices that a screen was added or changed.
            factory = CreateDXGIFactory1()?;
        }
        let outputs = |card: &IDXGIAdapter| (0..).map_while(|i| card.EnumOutputs(i).ok()).collect();
        let cards = (0..).map_while(|i| factory.EnumAdapters(i).ok());
        Ok(cards.map(|card| (card.clone(), outputs(&card))).collect())
    }
}
fn shows(output: &IDXGIOutput, screen: HMONITOR) -> bool {
    unsafe { output.GetDesc() }.is_ok_and(|desc| desc.Monitor == screen)
}
/// The screen with most of a window, or in the middle of one of its parts.
fn screen_of(window: HWND, part: Option<Region>) -> HMONITOR {
    let Some(part) = part else {
        return unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    };
    let (x, y) = part.center();
    let mut at = POINT { x, y };
    unsafe {
        let _ = ClientToScreen(window, &mut at);
        MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST)
    }
}
/// The screen in the middle of an area.
pub fn screen(area: Region) -> HMONITOR {
    let (x, y) = area.center();
    unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) }
}
fn refresh_rate(screen: HMONITOR) -> f64 {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let name = PCWSTR(info.szDevice.as_ptr());
    unsafe {
        let _ = GetMonitorInfoW(screen, (&raw mut info).cast());
        let _ = EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode);
    }
    match mode.dmDisplayFrequency {
        // 0 and 1 stand for the hardware's default.
        0 | 1 => 60.,
        rate => rate.into(),
    }
}

/// A frame is normally taken within one refresh.
const PATIENCE: Duration = Duration::from_millis(100);
const WAITABLE: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
/// Allows a new frame while the screen is being redrawn.
const TEARING: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING;

impl Pane {
    fn new(painters: &[Painter], painter: usize, hwnd: HWND, area: Region) -> Result<Self> {
        let device = &painters[painter].gpu.device;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: area.w,
            Height: area.h,
            Format: SCREEN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        unsafe {
            let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let replaces = supports_tearing(&factory);
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Flags: flags(replaces).0 as u32,
                ..desc
            };
            let chain = factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None)?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            let chain: IDXGISwapChain2 = chain.cast()?;
            chain.SetMaximumFrameLatency(1)?;
            Ok(Self {
                area,
                painter,
                hwnd,
                view: view(device, &chain)?,
                taken: Owned::new(chain.GetFrameLatencyWaitableObject()),
                chain,
                ready: false,
                shown: None,
                pace: Pace::default(),
                screen: None,
                output: None,
                stretched: 0,
                combined: false,
                replaces,
                correction: Correction::None,
            })
        }
    }
    fn resized(self, device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let Self { view: old, .. } = self;
        drop(old);
        unsafe {
            (self.chain).ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                flags(self.replaces),
            )?;
            Ok(Self {
                area: Region::new(0, 0, width, height),
                view: view(device, &self.chain)?,
                ..self
            })
        }
    }
}
fn flags(replaces: bool) -> DXGI_SWAP_CHAIN_FLAG {
    if replaces {
        DXGI_SWAP_CHAIN_FLAG(WAITABLE.0 | TEARING.0)
    } else {
        WAITABLE
    }
}
fn supports_tearing(factory: &IDXGIFactory2) -> bool {
    let mut supported = windows::core::BOOL(0);
    let size = size_of_val(&supported) as u32;
    let feature = DXGI_FEATURE_PRESENT_ALLOW_TEARING;
    let result = factory.cast::<IDXGIFactory5>().and_then(|factory| unsafe {
        factory.CheckFeatureSupport(feature, (&raw mut supported).cast(), size)
    });
    result.is_ok() && supported.as_bool()
}
/// A window for one pane, which is not open yet. Windows passes the mouse input of a disabled child
/// on to its parent.
fn child(parent: HWND, area: Region) -> Result<HWND> {
    unsafe extern "system" fn proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, message, w, l) }
    }
    static CLASS: std::sync::Once = std::sync::Once::new();
    let name = w!("Winshot pane");
    unsafe {
        // Without a background, it never covers anything by itself.
        CLASS.call_once(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: name,
                ..Default::default()
            });
        });
        let (x, y, w, h) = (area.x, area.y, area.w as i32, area.h as i32);
        let (extra, style, parent) = (WINDOW_EX_STYLE(0), WS_CHILD | WS_DISABLED, Some(parent));
        let window = CreateWindowExW(
            extra, name, None, style, x, y, w, h, parent, None, None, None,
        );
        Ok(window?)
    }
}
/// Close the panes of a window that stays open. Otherwise they close with it.
fn discard(children: impl IntoIterator<Item = HWND>) {
    for child in children {
        let _ = unsafe { DestroyWindow(child) };
    }
}
unsafe fn view(device: &ID3D11Device, chain: &IDXGISwapChain2) -> Result<ID3D11RenderTargetView> {
    unsafe {
        let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
        let mut view = None;
        made(
            device.CreateRenderTargetView(&buffer, None, Some(&mut view)),
            view,
        )
    }
}
impl Painter {
    fn new(gpu: Gpu) -> Result<Self> {
        let context = unsafe { gpu.device.GetImmediateContext()? };
        let screen = buffer(&gpu.device, 16, D3D11_BIND_CONSTANT_BUFFER)?;
        Ok(Self {
            gpu,
            context,
            screen,
            vertices: None,
            indices: None,
            samplers: HashMap::new(),
            textures: HashMap::new(),
        })
    }
    fn update(&mut self, id: TextureId, change: &ImageDelta) -> Result<()> {
        let ImageData::Color(image) = &change.image;
        let (size, pixels) = (image.size.map(|side| side as u32), image.as_raw());
        let Some([x, y]) = change.pos.map(|at| at.map(|side| side as u32)) else {
            let texture = self.gpu.texture(
                size,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                D3D11_USAGE_DEFAULT,
                pixels,
            )?;
            self.textures.insert(id, (texture, change.options));
            return Ok(());
        };
        let (texture, _) = self.textures.get(&id).context("Missing texture")?;
        let area = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + size[0],
            bottom: y + size[1],
            back: 1,
        };
        unsafe {
            let resource = texture.0.GetResource()?;
            self.context.UpdateSubresource(
                &resource,
                0,
                Some(&area),
                pixels.as_ptr().cast(),
                size[0] * 4,
                0,
            );
        }
        Ok(())
    }
    fn sampler(&mut self, options: TextureOptions) -> Result<ID3D11SamplerState> {
        if let Some(sampler) = self.samplers.get(&options) {
            return Ok(sampler.clone());
        }
        use TextureFilter::*;
        let wrap = match options.wrap_mode {
            TextureWrapMode::ClampToEdge => D3D11_TEXTURE_ADDRESS_CLAMP,
            TextureWrapMode::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
            TextureWrapMode::MirroredRepeat => D3D11_TEXTURE_ADDRESS_MIRROR,
        };
        let desc = D3D11_SAMPLER_DESC {
            Filter: match (options.minification, options.magnification) {
                (Nearest, Nearest) => D3D11_FILTER_MIN_MAG_MIP_POINT,
                (Nearest, Linear) => D3D11_FILTER_MIN_POINT_MAG_LINEAR_MIP_POINT,
                (Linear, Nearest) => D3D11_FILTER_MIN_LINEAR_MAG_MIP_POINT,
                (Linear, Linear) => D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            },
            AddressU: wrap,
            AddressV: wrap,
            AddressW: wrap,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler = None;
        let result = unsafe {
            self.gpu
                .device
                .CreateSamplerState(&desc, Some(&mut sampler))
        };
        let sampler = made(result, sampler)?;
        self.samplers.insert(options, sampler.clone());
        Ok(sampler)
    }
    /// Send a window's shapes to the graphics card.
    fn load<'a>(
        &mut self,
        size: [u32; 2],
        scale: f32,
        primitives: &'a [ClippedPrimitive],
    ) -> Result<Vec<(egui::Rect, &'a egui::Mesh)>> {
        let meshes: Vec<_> = primitives
            .iter()
            .filter_map(|p| match &p.primitive {
                Primitive::Mesh(mesh) if !mesh.indices.is_empty() => Some((p.clip_rect, mesh)),
                _ => None,
            })
            .collect();
        let [width, height] = size.map(|side| side as f32 / scale);
        fill(
            &self.context,
            &self.screen,
            [&[width, height, 0., 0.][..]].into_iter(),
        )?;
        let device = &self.gpu.device;
        let count = meshes.iter().map(|(_, m)| m.vertices.len()).sum();
        let vertices = room::<Vertex>(device, &mut self.vertices, count, D3D11_BIND_VERTEX_BUFFER)?;
        fill(
            &self.context,
            &vertices,
            meshes.iter().map(|(_, m)| &m.vertices[..]),
        )?;
        let count = meshes.iter().map(|(_, m)| m.indices.len()).sum();
        let indices = room::<u32>(device, &mut self.indices, count, D3D11_BIND_INDEX_BUFFER)?;
        fill(
            &self.context,
            &indices,
            meshes.iter().map(|(_, m)| &m.indices[..]),
        )?;
        Ok(meshes)
    }
    /// Draw the `area` of a window of this size. Its shapes must have been loaded.
    fn draw(
        &mut self,
        view: &ID3D11RenderTargetView,
        size: [u32; 2],
        area: Region,
        scale: f32,
        meshes: &[(egui::Rect, &egui::Mesh)],
        pictures: &HashMap<u64, Shown>,
    ) -> Result<()> {
        let context = self.context.clone();
        let buffers = self.vertices.as_ref().zip(self.indices.as_ref());
        let (vertices, indices) = buffers.context("Nothing was loaded")?;
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(view.clone())]), None);
            context.ClearRenderTargetView(view, &[0.06, 0.06, 0.07, 1.]);
            context.OMSetBlendState(&self.gpu.blend, None, u32::MAX);
            context.RSSetState(&self.gpu.raster);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: -area.x as f32,
                TopLeftY: -area.y as f32,
                Width: size[0] as f32,
                Height: size[1] as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            context.IASetInputLayout(&self.gpu.layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<Vertex>() as u32;
            let vertices = Some(vertices.raw.clone());
            context.IASetVertexBuffers(0, 1, Some(&vertices), Some(&stride), Some(&0));
            context.IASetIndexBuffer(&indices.raw, DXGI_FORMAT_R32_UINT, 0);
            context.VSSetShader(&self.gpu.vertex, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.screen.clone())]));
            context.PSSetShader(&self.gpu.pixel, None);
        }
        let (mut first, mut base) = (0, 0);
        for (clip, mesh) in meshes {
            let found = match mesh.texture_id {
                TextureId::User(id) => (pictures.get(&id))
                    .filter(|shown| shown.device == self.gpu.device)
                    .map(|shown| (&shown.texture.0, shown.options)),
                id => (self.textures.get(&id)).map(|(texture, options)| (&texture.0, *options)),
            };
            let side = |v: f32, from: i32, length: u32| {
                ((v * scale).round() as i32 - from).clamp(0, length as i32)
            };
            let cut = windows::Win32::Foundation::RECT {
                left: side(clip.min.x, area.x, area.w),
                top: side(clip.min.y, area.y, area.h),
                right: side(clip.max.x, area.x, area.w),
                bottom: side(clip.max.y, area.y, area.h),
            };
            if let Some((texture, options)) = found
                && cut.left < cut.right
                && cut.top < cut.bottom
            {
                let texture = texture.clone();
                let sampler = self.sampler(options)?;
                unsafe {
                    context.RSSetScissorRects(Some(&[cut]));
                    context.PSSetShaderResources(0, Some(&[Some(texture)]));
                    context.PSSetSamplers(0, Some(&[Some(sampler)]));
                    context.DrawIndexed(mesh.indices.len() as u32, first, base);
                }
            }
            first += mesh.indices.len() as u32;
            base += mesh.vertices.len() as i32;
        }
        Ok(())
    }
}
fn buffer(device: &ID3D11Device, size: u32, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let mut buffer = None;
    made(
        unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) },
        buffer,
    )
}
/// A constant buffer that is only used once.
pub(crate) fn buffer_of(device: &ID3D11Device, values: &[f32; 4]) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of_val(values) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: values.as_ptr().cast(),
        ..Default::default()
    };
    let mut buffer = None;
    made(
        unsafe { device.CreateBuffer(&desc, Some(&data), Some(&mut buffer)) },
        buffer,
    )
}
/// A buffer with space for `count` items. It grows with the largest frame.
fn room<T>(
    device: &ID3D11Device,
    held: &mut Option<Buffer>,
    count: usize,
    bind: D3D11_BIND_FLAG,
) -> Result<ID3D11Buffer> {
    let size = u32::try_from(count.max(1024) * size_of::<T>())?;
    if held.as_ref().is_none_or(|b| b.size < size) {
        let size = size.checked_next_power_of_two().unwrap_or(size);
        let raw = buffer(device, size, bind)?;
        *held = Some(Buffer { raw, size });
    }
    Ok(held.as_ref().unwrap().raw.clone())
}
/// Replace a buffer's contents. It must have enough space.
fn fill<'a, T: Copy + 'a>(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    parts: impl Iterator<Item = &'a [T]>,
) -> Result<()> {
    unsafe {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let mut at = mapped.pData.cast::<T>();
        for part in parts {
            std::ptr::copy_nonoverlapping(part.as_ptr(), at, part.len());
            at = at.add(part.len());
        }
        context.Unmap(buffer, 0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::raster::Raster;
    use egui::{Color32, ColorImage, Rect, Stroke, pos2, vec2};

    /// Draw on the processor's Direct3D device and read the picture back.
    fn render(
        painter: &mut Painter,
        size: [u32; 2],
        scale: f32,
        shapes: &[ClippedPrimitive],
        pictures: &HashMap<u64, Shown>,
    ) -> Vec<[u8; 4]> {
        let whole = Region::new(0, 0, size[0], size[1]);
        render_part(painter, size, whole, scale, shapes, pictures)
    }
    fn render_part(
        painter: &mut Painter,
        size: [u32; 2],
        area: Region,
        scale: f32,
        shapes: &[ClippedPrimitive],
        pictures: &HashMap<u64, Shown>,
    ) -> Vec<[u8; 4]> {
        let device = painter.gpu.device.clone();
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: area.w,
            Height: area.h,
            MipLevels: 1,
            ArraySize: 1,
            Format: SCREEN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        unsafe {
            let (mut drawn, mut copy, mut view) = (None, None, None);
            let drawn = made(device.CreateTexture2D(&desc, None, Some(&mut drawn)), drawn).unwrap();
            let view = made(
                device.CreateRenderTargetView(&drawn, None, Some(&mut view)),
                view,
            )
            .unwrap();
            let meshes = painter.load(size, scale, shapes).unwrap();
            painter
                .draw(&view, size, area, scale, &meshes, pictures)
                .unwrap();
            (desc.Usage, desc.BindFlags) = (D3D11_USAGE_STAGING, 0);
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let copy = made(device.CreateTexture2D(&desc, None, Some(&mut copy)), copy).unwrap();
            painter.context.CopyResource(&copy, &drawn);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            painter
                .context
                .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .unwrap();
            let rows = (0..area.h as usize).flat_map(|y| {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                std::slice::from_raw_parts(row.cast::<[u8; 4]>(), area.w as usize).to_vec()
            });
            let pixels = rows.map(|[b, g, r, a]| [r, g, b, a]).collect();
            painter.context.Unmap(&copy, 0);
            pixels
        }
    }
    #[test]
    fn draws_the_same_picture_as_the_software_renderer() {
        let mut painter = Painter::new(Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap()).unwrap();
        let mut raster = Raster::default();
        let (size, scale) = ([360, 240], 1.5);
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(240., 160.))),
            ..Default::default()
        };
        ctx.set_pixels_per_point(scale);
        let mut image = ColorImage::filled([16, 16], Color32::from_rgb(20, 90, 200));
        image.pixels[17] = Color32::from_rgb(250, 240, 10);
        let picture = ctx.load_texture("picture", image, TextureOptions::NEAREST);
        // The second frame adds glyphs to the font texture that already exists.
        for text in ["Winshot", "Capture 3840 × 2160, 12 pt: öé"] {
            let output = ctx.run(input(), |ctx| {
                let p = ctx.debug_painter();
                p.rect_filled(
                    Rect::from_min_max(pos2(0., 0.), pos2(240., 160.)),
                    0,
                    Color32::from_rgb(40, 60, 90),
                );
                p.image(
                    picture.id(),
                    Rect::from_min_size(pos2(8., 8.), vec2(32., 32.)),
                    crate::style::UV,
                    Color32::WHITE,
                );
                p.rect_filled(
                    Rect::from_min_size(pos2(60., 10.), vec2(90., 40.)),
                    8,
                    Color32::from_black_alpha(120),
                );
                p.circle(
                    pos2(190., 40.),
                    20.,
                    Color32::from_rgba_unmultiplied(255, 60, 60, 160),
                    Stroke::new(2_f32, Color32::WHITE),
                );
                p.with_clip_rect(Rect::from_min_size(pos2(100., 60.), vec2(50., 50.)))
                    .circle_filled(pos2(100., 85.), 30., Color32::GREEN);
                p.text(
                    pos2(10., 120.),
                    egui::Align2::LEFT_CENTER,
                    text,
                    egui::FontId::proportional(14.),
                    Color32::WHITE,
                );
            });
            for (id, change) in &output.textures_delta.set {
                painter.update(*id, change).unwrap();
            }
            let shapes = ctx.tessellate(output.shapes.clone(), scale);
            let drawn = render(&mut painter, size, scale, &shapes, &HashMap::new());
            let expected = raster.frame(&ctx, output, size, true).unwrap().unwrap();
            let expected = expected.as_raw().as_chunks::<4>().0;
            let worst =
                |(a, b): (&[u8; 4], &[u8; 4])| (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap();
            let far = drawn
                .iter()
                .zip(expected)
                .map(worst)
                .filter(|&d| d > 3)
                .count();
            assert!(
                far < drawn.len() / 500,
                "{far} of {} pixels differ",
                drawn.len()
            );
            assert!(drawn.contains(&[250, 240, 10, 255]));
        }
    }
    #[test]
    fn a_frame_starts_just_before_the_refresh_that_shows_it() {
        let ms = |v: f64| Duration::from_secs_f64(v / 1000.);
        let near = |a: Instant, b: Instant| a.max(b) - a.min(b) < ms(0.01);
        let zero = Instant::now();
        let mut pace = Pace {
            period: ms(16.),
            ..Default::default()
        };
        // Nothing is known about the screen yet.
        assert_eq!(pace.start(zero, None, true), zero);
        pace.drawn(zero + ms(2.));
        // Frames that take 2 ms start 5 ms before the next one is taken.
        let mut at = zero + ms(18.);
        for clock in [Clock::Refresh, Clock::Refresh, Clock::Taken, Clock::Taken] {
            assert!(pace.early(at - ms(3.)) && !pace.early(at));
            let start = pace.start(at, Some((at, clock)), true);
            assert!(near(start, at + ms(11.)));
            pace.drawn(start + ms(2.));
            at += ms(16.);
        }
        // If the pointer rests for a moment, the rhythm goes on.
        assert!(near(pace.start(at + ms(1.), None, true), at + ms(11.)));
        pace.drawn(at + ms(13.));
        // Even if it is late for the next refresh, a frame is not put off to the one after.
        assert_eq!(pace.start(at + ms(30.), None, true), at + ms(30.));
        pace.drawn(at + ms(31.));
        // Without a need to be close to the pointer, there is no wait at all.
        assert_eq!(pace.start(at + ms(34.), None, false), at + ms(34.));
        pace.drawn(at + ms(36.));
        assert_eq!(pace.start(at + ms(500.), None, true), at + ms(500.));
        pace.drawn(at + ms(502.));

        // A frame that was done in time but taken late needs more time.
        at += ms(600.);
        pace.start(at, Some((at, Clock::Taken)), true);
        pace.drawn(at + ms(13.));
        pace.start(at + ms(32.), Some((at + ms(32.), Clock::Taken)), true);
        assert!(near(at + pace.spare, at + ms(4.5)));
        // One that was slow doesn't, nor does it put off the frames after it for long.
        pace.drawn(at + ms(80.));
        pace.start(at + ms(96.), Some((at + ms(96.), Clock::Taken)), true);
        assert!(near(at + pace.spare, at + ms(4.5)));
        assert!(pace.cost <= pace.period);
    }
    #[test]
    fn a_fast_screen_gets_a_frame_at_every_refresh() {
        let ms = |v: f64| Duration::from_secs_f64(v / 1000.);
        let zero = Instant::now();
        let mut pace = Pace {
            period: ms(4.),
            ..Default::default()
        };
        pace.start(zero, Some((zero, Clock::Taken)), true);
        pace.drawn(zero + ms(2.5));
        // The signal can be a little early, or have come while something else was done.
        for (i, clock) in [Some(Clock::Taken), None, Some(Clock::Taken), None]
            .into_iter()
            .enumerate()
        {
            let refresh = zero + ms(4. * (i + 1) as f64);
            let now = if clock.is_none() {
                refresh + ms(1.)
            } else {
                refresh - ms(0.4)
            };
            assert!(!pace.early(now));
            assert_eq!(pace.start(now, clock.map(|clock| (now, clock)), true), now);
            pace.drawn(now + ms(1.5));
        }
    }
    #[test]
    fn screens_show_their_parts_of_a_window() {
        let mut painter = Painter::new(Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap()).unwrap();
        let ctx = egui::Context::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            let p = ctx.debug_painter();
            p.rect_filled(
                Rect::from_min_size(pos2(5., 5.), vec2(80., 50.)),
                9,
                Color32::from_rgb(200, 90, 20),
            );
            p.line_segment([pos2(0., 60.), pos2(90., 10.)], (3., Color32::WHITE));
            p.with_clip_rect(Rect::from_min_size(pos2(50., 0.), vec2(30., 30.)))
                .circle_filled(pos2(60., 30.), 20., Color32::GREEN);
        });
        for (id, change) in &output.textures_delta.set {
            painter.update(*id, change).unwrap();
        }
        let shapes = ctx.tessellate(output.shapes, 1.);
        let size = [96, 64];
        let mut draw = |area| render_part(&mut painter, size, area, 1., &shapes, &HashMap::new());
        let whole = draw(Region::new(0, 0, 96, 64));
        assert!(whole.contains(&[255; 4]) && whole.iter().any(|p| p[1] > 250 && p[0] < 5));
        for part in [Region::new(0, 0, 60, 64), Region::new(60, 8, 36, 50)] {
            for (i, pixel) in draw(part).into_iter().enumerate() {
                let (x, y) = (i as u32 % part.w, i as u32 / part.w);
                let at = (y + part.y as u32) * size[0] + x + part.x as u32;
                let far = (0..4).any(|c| pixel[c].abs_diff(whole[at as usize][c]) > 1);
                assert!(!far, "{x},{y} of {part:?}");
            }
        }
    }
    #[test]
    fn a_card_only_draws_pictures_in_its_own_memory() {
        let gpus = [0; 2].map(|_| Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap());
        let mut painters = gpus
            .each_ref()
            .map(|gpu| Painter::new(gpu.clone()).unwrap());
        // The left half is on the first card and the right half on the second.
        let colors = [[10, 20, 230, 255], [240, 30, 15, 255]];
        let shown = |i: usize| Shown {
            texture: gpus[i].upload(1, 1, &colors[i]).unwrap(),
            options: TextureOptions::NEAREST,
            device: gpus[i].device.clone(),
        };
        let pictures = HashMap::from([(0, shown(0)), (1, shown(1))]);
        let shapes = [0, 1].map(|i| {
            let area = Rect::from_min_size(pos2(i as f32 * 8., 0.), vec2(8., 8.));
            let mut mesh = egui::Mesh::with_texture(TextureId::User(i));
            mesh.add_rect_with_uv(area, crate::style::UV, Color32::WHITE);
            ClippedPrimitive {
                clip_rect: area,
                primitive: Primitive::Mesh(mesh),
            }
        });
        for (i, painter) in painters.iter_mut().enumerate() {
            let pixels = render(painter, [16, 8], 1., &shapes, &pictures);
            let [b, g, r, a] = colors[i];
            for (at, pixel) in pixels.iter().enumerate() {
                assert_eq!(*pixel == [r, g, b, a], at % 16 / 8 == i, "{at} on card {i}");
            }
        }
    }
    #[test]
    fn draws_screen_pixels_exactly() {
        let gpu = Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap();
        let mut painter = Painter::new(gpu.clone()).unwrap();
        let (w, h) = (64, 48);
        let screen: Vec<[u8; 4]> = (0..w * h)
            .map(|i| [i as u8, (i / 7) as u8, (i * 5) as u8, 255])
            .collect();
        let texture = gpu.upload(w, h, screen.as_flattened()).unwrap();
        let shown = Shown {
            texture,
            options: TextureOptions::NEAREST,
            device: gpu.device.clone(),
        };
        let pictures = HashMap::from([(1, shown)]);
        let area = Rect::from_min_size(pos2(0., 0.), vec2(w as f32, h as f32));
        let mut mesh = egui::Mesh::with_texture(TextureId::User(1));
        mesh.add_rect_with_uv(area, crate::style::UV, Color32::WHITE);
        let shapes = [ClippedPrimitive {
            clip_rect: area,
            primitive: Primitive::Mesh(mesh),
        }];
        let drawn = render(&mut painter, [w, h], 1., &shapes, &pictures);
        assert!(
            drawn
                .iter()
                .zip(&screen)
                .all(|(d, s)| *d == [s[2], s[1], s[0], 255])
        );
        assert!(gpu.upload(w, h + 1, screen.as_flattened()).is_err());
    }
}
