//! Draws egui with Direct3D 11. A device stays ready between captures. Direct3D 12 also works, but AMD's driver then treats Winshot as a game: with
//! Anti-Lag or Enhanced Sync turned on, it ignores vertical sync and keeps a processor core busy.
use anyhow::{Context as _, Result};
use egui::{
    ImageData, TextureFilter, TextureId, TextureOptions, TextureWrapMode, ViewportId,
    ViewportIdSet,
    epaint::{ClippedPrimitive, ImageDelta, Primitive, Vertex},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE, HWND},
        Graphics::{
            Direct3D::{Fxc::D3DCompile, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Interface, PCSTR, s},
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
        unsafe {
            let mut device = None;
            let result = D3D11CreateDevice(
                None,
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
            device.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(1)?;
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
    /// Send opaque BGRA pixels to a new texture. Works on any thread.
    pub fn upload(&self, width: u32, height: u32, pixels: &[u8]) -> Result<Texture> {
        self.texture([width, height], SCREEN, D3D11_USAGE_IMMUTABLE, pixels)
    }
}

#[derive(Default)]
struct State {
    gpu: Option<Gpu>,
    failed: bool,
    /// The device of the open windows, while they are drawn with one.
    windows: Option<Gpu>,
    pictures: HashMap<u64, (Texture, TextureOptions)>,
    next: u64,
}
impl State {
    fn insert(&mut self, shared: &Shared, texture: Texture, options: TextureOptions) -> Picture {
        self.next += 1;
        self.pictures.insert(self.next, (texture, options));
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
        // A driver update or reset removes the device.
        let removed = |gpu: &Gpu| unsafe { gpu.device.GetDeviceRemovedReason() }.is_err();
        if state.gpu.as_ref().is_some_and(removed) {
            state.gpu = None;
        }
        if state.gpu.is_none() && !state.failed {
            state.gpu = Gpu::create(D3D_DRIVER_TYPE_HARDWARE).ok();
            state.failed = state.gpu.is_none();
        }
        state.gpu.clone()
    }
    /// Replace an idle device. The driver keeps a lot of memory with one that
    /// has drawn a large window.
    pub fn renew(&self) {
        let shared = self.clone();
        std::thread::spawn(move || {
            if let Ok(gpu) = Gpu::create(D3D_DRIVER_TYPE_HARDWARE) {
                let old = shared.0.lock().unwrap().gpu.replace(gpu);
                drop(old);
            }
        });
    }
    /// Let egui draw a texture. `None` if the windows now use another device.
    pub fn show(&self, gpu: &Gpu, texture: Texture) -> Option<Picture> {
        let mut state = self.0.lock().unwrap();
        if state.gpu.as_ref()?.device != gpu.device {
            return None;
        }
        Some(state.insert(self, texture, TextureOptions::NEAREST))
    }
    /// Let egui draw a texture that another device shares. `None` if the windows can't.
    pub fn open(&self, handle: isize) -> Option<Picture> {
        let mut state = self.0.lock().unwrap();
        let device = &state.windows.as_ref()?.device;
        let (mut texture, mut view) = (None::<ID3D11Texture2D>, None);
        let view = unsafe {
            let handle = HANDLE(handle as *mut _);
            device.OpenSharedResource(handle, &mut texture).ok()?;
            let result = device.CreateShaderResourceView(&texture?, None, Some(&mut view));
            made(result, view).ok()?
        };
        Some(state.insert(self, Texture(view), TextureOptions::LINEAR))
    }
    /// Create the device in the background, before the first capture needs it.
    pub fn prepare(&self) {
        if !software() {
            let shared = self.clone();
            std::thread::spawn(move || shared.gpu());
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

struct Target {
    chain: IDXGISwapChain1,
    view: ID3D11RenderTargetView,
    size: [u32; 2],
}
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
    painter: Option<Painter>,
    targets: HashMap<ViewportId, Target>,
    software_only: bool,
}
impl Device {
    pub fn new(shared: Shared) -> Self {
        Self {
            shared,
            painter: None,
            targets: HashMap::new(),
            software_only: software(),
        }
    }
    /// Draw this window with Direct3D. Returns false if it has to use GDI, as
    /// on some virtual displays.
    pub fn attach(
        &mut self,
        hwnd: windows_sys::Win32::Foundation::HWND,
        size: [u32; 2],
        id: ViewportId,
    ) -> bool {
        if self.software_only {
            return false;
        }
        let result = self.try_attach(HWND(hwnd), size, id);
        let mut state = self.shared.0.lock().unwrap();
        if result.is_err() {
            self.software_only = true;
            // Textures made for this device can't be shown either.
            (state.gpu, state.windows) = (None, None);
        } else {
            state.windows = self.painter.as_ref().map(|painter| painter.gpu.clone());
        }
        result.is_ok()
    }
    fn try_attach(&mut self, hwnd: HWND, size: [u32; 2], id: ViewportId) -> Result<()> {
        if self.painter.is_none() {
            let gpu = self.shared.gpu().context("Direct3D is unavailable")?;
            self.painter = Some(Painter::new(gpu)?);
        }
        let device = &self.painter.as_ref().unwrap().gpu.device;
        let [width, height] = size.map(|side| side.max(1));
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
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
            let chain = factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None)?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            let view = view(device, &chain)?;
            let size = [width, height];
            self.targets.insert(id, Target { chain, view, size });
        }
        Ok(())
    }
    pub fn resize(&mut self, id: ViewportId, width: u32, height: u32) {
        let (Some(painter), Some(target)) = (&self.painter, self.targets.remove(&id)) else {
            return;
        };
        let Target {
            chain,
            view: old,
            size,
        } = target;
        if size == [width, height] || width == 0 || height == 0 {
            self.targets.insert(
                id,
                Target {
                    chain,
                    view: old,
                    size,
                },
            );
            return;
        }
        unsafe {
            // Resizing fails while anything refers to the old buffers.
            painter.context.ClearState();
            drop(old);
            let flags = DXGI_SWAP_CHAIN_FLAG(0);
            let resized = chain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, flags);
            if resized.is_ok()
                && let Ok(view) = view(&painter.gpu.device, &chain)
            {
                let size = [width, height];
                self.targets.insert(id, Target { chain, view, size });
            }
        }
    }
    pub fn paint(
        &mut self,
        id: ViewportId,
        pixels_per_point: f32,
        primitives: &[ClippedPrimitive],
        textures: &egui::TexturesDelta,
    ) -> Result<()> {
        let (Some(painter), Some(target)) = (&mut self.painter, self.targets.get(&id)) else {
            return Ok(());
        };
        for (id, change) in &textures.set {
            painter.update(*id, change)?;
        }
        let state = self.shared.0.lock().unwrap();
        painter.draw(
            &target.view,
            target.size,
            pixels_per_point,
            primitives,
            &state.pictures,
        )?;
        drop(state);
        for id in &textures.free {
            painter.textures.remove(id);
        }
        unsafe { target.chain.Present(1, DXGI_PRESENT(0)).ok()? };
        Ok(())
    }
    pub fn free<'a>(&mut self, textures: impl IntoIterator<Item = &'a TextureId>) {
        if let Some(painter) = &mut self.painter {
            for id in textures {
                painter.textures.remove(id);
            }
        }
    }
    /// Close the swap chains of all other windows.
    pub fn keep(&mut self, windows: &ViewportIdSet) {
        let before = self.targets.len();
        self.targets.retain(|id, _| windows.contains(id));
        if let Some(painter) = &self.painter
            && self.targets.len() < before
        {
            // A swap chain is destroyed only once the context lets go of it.
            unsafe {
                painter.context.ClearState();
                painter.context.Flush();
            }
        }
        if self.targets.is_empty() {
            self.painter = None;
            self.shared.0.lock().unwrap().windows = None;
        }
    }
}
unsafe fn view(device: &ID3D11Device, chain: &IDXGISwapChain1) -> Result<ID3D11RenderTargetView> {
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
    fn draw(
        &mut self,
        view: &ID3D11RenderTargetView,
        [width, height]: [u32; 2],
        scale: f32,
        primitives: &[ClippedPrimitive],
        pictures: &HashMap<u64, (Texture, TextureOptions)>,
    ) -> Result<()> {
        let meshes: Vec<_> = primitives
            .iter()
            .filter_map(|p| match &p.primitive {
                Primitive::Mesh(mesh) if !mesh.indices.is_empty() => Some((p.clip_rect, mesh)),
                _ => None,
            })
            .collect();
        let size = [width as f32 / scale, height as f32 / scale, 0., 0.];
        let context = self.context.clone();
        fill(&context, &self.screen, [&size[..]].into_iter())?;
        let device = &self.gpu.device;
        let count = meshes.iter().map(|(_, m)| m.vertices.len()).sum();
        let vertices = room::<Vertex>(device, &mut self.vertices, count, D3D11_BIND_VERTEX_BUFFER)?;
        fill(
            &context,
            &vertices,
            meshes.iter().map(|(_, m)| &m.vertices[..]),
        )?;
        let count = meshes.iter().map(|(_, m)| m.indices.len()).sum();
        let indices = room::<u32>(device, &mut self.indices, count, D3D11_BIND_INDEX_BUFFER)?;
        fill(
            &context,
            &indices,
            meshes.iter().map(|(_, m)| &m.indices[..]),
        )?;
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(view.clone())]), None);
            context.ClearRenderTargetView(view, &[0.06, 0.06, 0.07, 1.]);
            context.OMSetBlendState(&self.gpu.blend, None, u32::MAX);
            context.RSSetState(&self.gpu.raster);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            context.IASetInputLayout(&self.gpu.layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<Vertex>() as u32;
            context.IASetVertexBuffers(0, 1, Some(&Some(vertices)), Some(&stride), Some(&0));
            context.IASetIndexBuffer(&indices, DXGI_FORMAT_R32_UINT, 0);
            context.VSSetShader(&self.gpu.vertex, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.screen.clone())]));
            context.PSSetShader(&self.gpu.pixel, None);
        }
        let (mut first, mut base) = (0, 0);
        for (clip, mesh) in meshes {
            let found = match mesh.texture_id {
                TextureId::User(id) => pictures.get(&id),
                id => self.textures.get(&id),
            };
            let found = found.map(|(texture, options)| (&texture.0, *options));
            let side = |v: f32, max: u32| ((v * scale).round() as u32).min(max) as i32;
            let area = windows::Win32::Foundation::RECT {
                left: side(clip.min.x, width),
                top: side(clip.min.y, height),
                right: side(clip.max.x, width),
                bottom: side(clip.max.y, height),
            };
            if let Some((texture, options)) = found
                && area.left < area.right
                && area.top < area.bottom
            {
                let texture = texture.clone();
                let sampler = self.sampler(options)?;
                unsafe {
                    context.RSSetScissorRects(Some(&[area]));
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
        pictures: &HashMap<u64, (Texture, TextureOptions)>,
    ) -> Vec<[u8; 4]> {
        let device = painter.gpu.device.clone();
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: size[0],
            Height: size[1],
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
            painter.draw(&view, size, scale, shapes, pictures).unwrap();
            (desc.Usage, desc.BindFlags) = (D3D11_USAGE_STAGING, 0);
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let copy = made(device.CreateTexture2D(&desc, None, Some(&mut copy)), copy).unwrap();
            painter.context.CopyResource(&copy, &drawn);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            painter
                .context
                .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .unwrap();
            let rows = (0..size[1] as usize).flat_map(|y| {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                std::slice::from_raw_parts(row.cast::<[u8; 4]>(), size[0] as usize).to_vec()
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
    fn draws_screen_pixels_exactly() {
        let gpu = Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap();
        let mut painter = Painter::new(gpu.clone()).unwrap();
        let (w, h) = (64, 48);
        let screen: Vec<[u8; 4]> = (0..w * h)
            .map(|i| [i as u8, (i / 7) as u8, (i * 5) as u8, 255])
            .collect();
        let texture = gpu.upload(w, h, screen.as_flattened()).unwrap();
        let pictures = HashMap::from([(1, (texture, TextureOptions::NEAREST))]);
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
