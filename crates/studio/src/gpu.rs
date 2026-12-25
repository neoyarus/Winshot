//! Draws a frame of the finished video with Direct3D 11, as `Scene::render` does on the CPU.

use crate::card::Planes;
use crate::media::Matrix;
use crate::model::{CensorStyle, CursorAppearance, Rect};
use crate::player::{OpenTexture, Shown};
use crate::raster::{Image, Pixel, blur_factor, bounds, box_radii, grown, round_box};
use crate::render::{Cache, Mask, Overlay, Picture, Scene};
use anyhow::{Context as _, Result, anyhow, ensure};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{Fxc::D3DCompile, *},
        Direct3D11::*,
        Dxgi::{Common::*, IDXGIDevice, IDXGIResource},
    },
};
use windows::core::{Interface, PCSTR, s};

const RGBA: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
/// The graphics memory, in bytes, that pictures can take before all of them are dropped.
const SPRITE_BUDGET: usize = 64 << 20;
type Args = [[f32; 4]; 18];

/// A frame of the recording: RGBA, or yuv420p and the size to convert it to.
#[derive(Clone, Copy)]
pub(crate) enum Content<'a> {
    Rgba(&'a Image),
    Yuv(&'a Image, Matrix, [usize; 2]),
    /// The graphics card decoded it.
    Decoded(&'a Planes, Matrix, [usize; 2]),
}

/// Direct3D returns what it creates through a pointer.
fn create<T>(call: impl FnOnce(Option<*mut Option<T>>) -> windows::core::Result<()>) -> Result<T> {
    let mut made = None;
    call(Some(&mut made))?;
    made.context("Direct3D returned nothing")
}

/// The textures that every frame uses again.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Y,
    U,
    V,
    Frame,
    Video,
    Webcam,
    Blur,
    HalfBlurred,
    Output,
    Packed,
    Readback,
}

/// What a texture is for.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    Draw,
    Upload,
    Readback,
    Decoded,
    Share,
}

#[derive(Clone)]
pub(crate) struct Texture {
    size: [usize; 2],
    format: DXGI_FORMAT,
    pub(crate) raw: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    target: Option<ID3D11RenderTargetView>,
}

impl Texture {
    fn new(
        device: &ID3D11Device,
        size: [usize; 2],
        format: DXGI_FORMAT,
        purpose: Use,
    ) -> Result<Self> {
        let sampled = D3D11_BIND_SHADER_RESOURCE.0;
        let (usage, bind, access) = match purpose {
            Use::Draw | Use::Share => {
                (D3D11_USAGE_DEFAULT, sampled | D3D11_BIND_RENDER_TARGET.0, 0)
            }
            Use::Upload => (D3D11_USAGE_DYNAMIC, sampled, D3D11_CPU_ACCESS_WRITE.0),
            Use::Readback => (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0),
            Use::Decoded => (D3D11_USAGE_DEFAULT, sampled, 0),
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size[0] as u32,
            Height: size[1] as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: bind as u32,
            CPUAccessFlags: access as u32,
            MiscFlags: if purpose == Use::Share {
                D3D11_RESOURCE_MISC_SHARED.0 as u32
            } else {
                0
            },
        };
        // SAFETY: The descriptor lives through the call, and the views are of this new texture.
        unsafe {
            let raw = create(|out| device.CreateTexture2D(&desc, None, out))?;
            let (mut view, mut target) = (None, None);
            if matches!(purpose, Use::Draw | Use::Upload | Use::Share) {
                view = Some(create(|out| {
                    device.CreateShaderResourceView(&raw, None, out)
                })?);
            }
            if matches!(purpose, Use::Draw | Use::Share) {
                target = Some(create(|out| {
                    device.CreateRenderTargetView(&raw, None, out)
                })?);
            }
            Ok(Self {
                size,
                format,
                raw,
                view,
                target,
            })
        }
    }

    /// Room for a frame from the graphics card's decoder.
    pub(crate) fn planes(device: &ID3D11Device, [w, h]: [usize; 2]) -> Result<Planes> {
        let both = Self::new(device, [w, h], DXGI_FORMAT_NV12, Use::Decoded)?;
        let plane = |format, size| -> Result<Self> {
            let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            };
            // SAFETY: The descriptor lives through the call.
            let view = unsafe {
                create(|out| device.CreateShaderResourceView(&both.raw, Some(&desc), out))?
            };
            Ok(Self {
                size,
                format,
                view: Some(view),
                ..both.clone()
            })
        };
        Ok([
            plane(DXGI_FORMAT_R8_UNORM, [w, h])?,
            plane(DXGI_FORMAT_R8G8_UNORM, [w / 2, h / 2])?,
        ])
    }

    fn area(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size[0] as f64, self.size[1] as f64)
    }

    fn inverse_size(&self) -> [f32; 2] {
        self.size.map(|n| 1.0 / n as f32)
    }
}

#[derive(Clone, Copy)]
enum Shader {
    Compose,
    Quad,
    Shape,
    Pointer,
    Reduce,
    BoxBlur,
    Mask,
    PackRgb,
    Convert,
}

/// The shaders' names, in the order of `Shader`.
const PIXEL_ENTRIES: [PCSTR; 9] = [
    s!("compose"),
    s!("quad"),
    s!("shape"),
    s!("pointer"),
    s!("reduce"),
    s!("box_blur"),
    s!("mask"),
    s!("pack_rgb"),
    s!("convert"),
];

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let source = include_bytes!("studio.hlsl");
    let (mut code, mut errors) = (None, None);
    // SAFETY: Both output pointers are valid, and source, entry and target live through the call.
    unsafe {
        let bytes = |blob: &ID3DBlob| {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec()
        };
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
            Some(&mut errors),
        )
        .with_context(|| {
            let detail = errors.as_ref().map(bytes).unwrap_or_default();
            String::from_utf8_lossy(&detail).into_owned()
        })?;
        code.as_ref()
            .map(bytes)
            .context("Direct3D returned no shader")
    }
}

/// The vertex shader and the pixel shaders.
type Bytecode = (Vec<u8>, Vec<Vec<u8>>);

fn compile_all() -> Result<Bytecode> {
    let pixels = (0..PIXEL_ENTRIES.len())
        .into_par_iter()
        .map(|i| compile(PIXEL_ENTRIES[i], s!("ps_5_0")))
        .collect::<Result<_>>()?;
    Ok((compile(s!("vertex"), s!("vs_5_0"))?, pixels))
}

pub(crate) struct Gpu {
    pub(crate) device: ID3D11Device,
    context: ID3D11DeviceContext,
    pixels: Vec<ID3D11PixelShader>,
    constants: ID3D11Buffer,
    over: ID3D11BlendState,
    textures: HashMap<Slot, Texture>,
    /// Pictures that stay the same from frame to frame, by address. The weak reference keeps an
    /// address from being used again.
    sprites: HashMap<*const Image, (Weak<Image>, Texture)>,
    /// Pictures the window can draw, the one shown longest ago first.
    shown: Vec<(Texture, Arc<Shown>)>,
}

impl Gpu {
    pub(crate) fn new(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        static SHADERS: OnceLock<Result<Bytecode>> = OnceLock::new();
        let (mut device, mut context) = (None, None);
        // SAFETY: Every descriptor and output pointer lives through its call.
        unsafe {
            let mut start = |flags| {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    flags,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            // A card that cannot decode video can still draw.
            start(D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
                .or_else(|_| start(D3D11_CREATE_DEVICE_FLAG(0)))?;
            let device = device.context("Direct3D returned no device")?;
            let context = context.context("Direct3D returned no context")?;
            let (vertex, pixels) = SHADERS
                .get_or_init(compile_all)
                .as_ref()
                .map_err(|e| anyhow!("{e:#}"))?;
            let vertex = create(|out| device.CreateVertexShader(vertex, None, out))?;
            let pixels = pixels
                .iter()
                .map(|code| create(|out| device.CreatePixelShader(code, None, out)))
                .collect::<Result<_>>()?;
            let buffer = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Args>() as u32,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let constants = create(|out| device.CreateBuffer(&buffer, None, out))?;
            let mut blend = D3D11_BLEND_DESC::default();
            blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let over = create(|out| device.CreateBlendState(&blend, out))?;
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&vertex, None);
            context.PSSetConstantBuffers(0, Some(&[Some(constants.clone())]));
            Ok(Self {
                device,
                context,
                pixels,
                constants,
                over,
                textures: HashMap::new(),
                sprites: HashMap::new(),
                shown: vec![],
            })
        }
    }

    /// Whether this is a graphics card and not the software Windows puts in place of a missing one.
    pub(crate) fn is_card(&self) -> bool {
        const MICROSOFT: u32 = 0x1414;
        // SAFETY: These calls only read from the live device.
        unsafe {
            self.device
                .cast::<IDXGIDevice>()
                .and_then(|device| device.GetAdapter()?.GetDesc())
                .is_ok_and(|adapter| adapter.VendorId != MICROSOFT)
        }
    }

    fn texture(&mut self, slot: Slot, size: [usize; 2]) -> Result<Texture> {
        if let Some(texture) = self.textures.get(&slot).filter(|t| t.size == size) {
            return Ok(texture.clone());
        }
        let (format, purpose) = match slot {
            Slot::Y | Slot::U | Slot::V => (DXGI_FORMAT_R8_UNORM, Use::Upload),
            Slot::Frame | Slot::Webcam => (RGBA, Use::Upload),
            Slot::Blur | Slot::HalfBlurred => (DXGI_FORMAT_R32G32B32A32_FLOAT, Use::Draw),
            Slot::Video | Slot::Output | Slot::Packed => (RGBA, Use::Draw),
            Slot::Readback => (RGBA, Use::Readback),
        };
        let texture = Texture::new(&self.device, size, format, purpose)?;
        self.textures.insert(slot, texture.clone());
        Ok(texture)
    }

    fn write(&self, texture: &Texture, px: &[u8]) -> Result<()> {
        let [w, h] = texture.size;
        let stride = if texture.format == RGBA { w * 4 } else { w };
        ensure!(px.len() == stride * h, "Invalid Studio texture data");
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: Until Unmap, each of the texture's `h` rows takes at least `stride` bytes.
        unsafe {
            let write = D3D11_MAP_WRITE_DISCARD;
            self.context
                .Map(&texture.raw, 0, write, 0, Some(&mut mapped))?;
            for (y, row) in px.chunks_exact(stride).enumerate() {
                let to = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                std::ptr::copy_nonoverlapping(row.as_ptr(), to, stride);
            }
            self.context.Unmap(&texture.raw, 0);
        }
        Ok(())
    }

    fn upload(&mut self, slot: Slot, size: [usize; 2], px: &[u8]) -> Result<Texture> {
        let texture = self.texture(slot, size)?;
        self.write(&texture, px)?;
        Ok(texture)
    }

    fn sprite(&mut self, image: &Arc<Image>) -> Result<Texture> {
        let key = Arc::as_ptr(image);
        if let Some((_, texture)) = self.sprites.get(&key) {
            return Ok(texture.clone());
        }
        self.sprites
            .retain(|_, (image, _)| image.strong_count() > 0);
        let sizes = self.sprites.values().map(|(_, texture)| texture.size);
        if sizes.map(|[w, h]| w * h * 4).sum::<usize>() > SPRITE_BUDGET {
            self.sprites.clear();
        }
        let texture = Texture::new(&self.device, [image.w, image.h], RGBA, Use::Upload)?;
        self.write(&texture, &image.px)?;
        self.sprites
            .insert(key, (Arc::downgrade(image), texture.clone()));
        Ok(texture)
    }

    /// Runs a shader for every pixel of `target` that `area` touches.
    fn pass(&self, target: &Texture, area: Rect, shader: Shader, args: &Args, inputs: &[&Texture]) {
        let (x0, y0, x1, y1) = bounds(area, target.size[0], target.size[1]);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let viewport = D3D11_VIEWPORT {
            TopLeftX: x0 as f32,
            TopLeftY: y0 as f32,
            Width: (x1 - x0) as f32,
            Height: (y1 - y0) as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let blends = matches!(
            shader,
            Shader::Quad | Shader::Shape | Shader::Pointer | Shader::Mask
        );
        let views: Vec<_> = inputs.iter().map(|t| t.view.clone()).collect();
        let (context, args) = (&self.context, args.as_ptr().cast());
        // SAFETY: The buffer holds one Args. No input is the target, and both are unbound again.
        unsafe {
            context.UpdateSubresource(&self.constants, 0, None, args, 0, 0);
            context.RSSetViewports(Some(&[viewport]));
            context.OMSetRenderTargets(Some(std::slice::from_ref(&target.target)), None);
            context.OMSetBlendState(blends.then_some(&self.over), None, u32::MAX);
            context.PSSetShader(&self.pixels[shader as usize], None);
            context.PSSetShaderResources(0, Some(&views));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[const { None }; 3]));
            context.OMSetRenderTargets(None, None);
        }
    }

    fn upload_planes(&mut self, image: &Image) -> Result<[Texture; 3]> {
        let (w, h) = (image.w, image.h);
        let (y, chroma) = image.px.split_at(w * h);
        let (u, v) = chroma.split_at(w * h / 4);
        Ok([
            self.upload(Slot::Y, [w, h], y)?,
            self.upload(Slot::U, [w / 2, h / 2], u)?,
            self.upload(Slot::V, [w / 2, h / 2], v)?,
        ])
    }

    /// Converts and scales a frame into the texture that censors are drawn on.
    fn convert(&mut self, planes: &[Texture], matrix: Matrix, size: [usize; 2]) -> Result<Texture> {
        let [w, h] = planes[0].size;
        let video = self.texture(Slot::Video, size)?;
        let mut args = Args::default();
        args[0][0] = w as f32 / size[0] as f32;
        args[0][1] = h as f32 / size[1] as f32;
        args[0][2] = (planes.len() == 2) as u8 as f32;
        args[1] = matrix;
        let planes: Vec<_> = planes.iter().collect();
        self.pass(&video, video.area(), Shader::Convert, &args, &planes);
        Ok(video)
    }

    fn censor(&mut self, video: &Texture, mask: Mask) -> Result<()> {
        let (x0, y0, x1, y1) = bounds(mask.area, video.size[0], video.size[1]);
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        let mut args = Args::default();
        if mask.style == CensorStyle::Solid {
            args[1][1] = mask.opacity;
            self.pass(video, mask.area, Shader::Mask, &args, &[]);
            return Ok(());
        }
        let factor = blur_factor(mask.sigma);
        let (w, h) = ((x1 - x0).div_ceil(factor), (y1 - y0).div_ceil(factor));
        // Large enough for every censor, so that they do not replace each other's textures.
        let [held_w, held_h] = self.textures.get(&Slot::Blur).map_or([0; 2], |t| t.size);
        let size = [w.max(held_w), h.max(held_h)];
        let blur = self.texture(Slot::Blur, size)?;
        let half = self.texture(Slot::HalfBlurred, size)?;
        let area = Rect::new(0.0, 0.0, w as f64, h as f64);
        args[0] = [x0 as f32, y0 as f32, x1 as f32, y1 as f32];
        args[1][0] = factor as f32;
        self.pass(&blur, area, Shader::Reduce, &args, &[video]);
        let sigma = mask.sigma / factor as f64;
        if sigma > 0.3 {
            args[1] = [w as f32, h as f32, 0.0, 0.0];
            for radius in box_radii(sigma) {
                args[0] = [radius as f32, 1.0, 0.0, 0.0];
                self.pass(&half, area, Shader::BoxBlur, &args, &[&blur]);
                args[0] = [radius as f32, 0.0, 1.0, 0.0];
                self.pass(&blur, area, Shader::BoxBlur, &args, &[&half]);
            }
        }
        args[0] = [mask.area.x as f32, mask.area.y as f32, w as f32, h as f32];
        let block = if mask.style == CensorStyle::Pixelate {
            mask.block
        } else {
            0.0
        };
        args[1] = [factor as f32, mask.opacity, block, 0.0];
        let [u, v] = blur.inverse_size();
        args[2] = [u, v, 0.0, 0.0];
        self.pass(video, mask.area, Shader::Mask, &args, &[&blur]);
        Ok(())
    }

    fn compose(
        &mut self,
        scene: &Scene,
        cache: &mut Cache,
        video: &Texture,
        output: &Texture,
        time: f64,
    ) -> Result<()> {
        let layout = scene.layout;
        let comp = scene.composition(video.size, time);
        let mut args = Args::default();
        args[0] = [
            comp.steps.len() as f32,
            layout.background as u8 as f32,
            comp.border as u8 as f32,
            comp.passthrough as u8 as f32,
        ];
        let (round, radius) = round_box(layout.video, layout.radius);
        args[1] = [
            layout.video.x as f32,
            layout.video.y as f32,
            radius,
            comp.line,
        ];
        args[2] = [comp.crop[0], comp.crop[1], comp.ratio[0], comp.ratio[1]];
        args[3] = round;
        let [u, v] = video.inverse_size();
        let [x, y] = output.inverse_size();
        args[4] = [u, v, x, y];
        args[6..6 + comp.steps.len()].copy_from_slice(&comp.steps);
        let mut inputs = vec![video];
        let artwork;
        if layout.background {
            artwork = self.sprite(&scene.artwork(cache))?;
            inputs.push(&artwork);
        }
        self.pass(output, output.area(), Shader::Compose, &args, &inputs);
        Ok(())
    }

    fn overlay(&mut self, output: &Texture, overlay: Overlay<'_>) -> Result<()> {
        let mut args = Args::default();
        let mut texture = None;
        let (area, shader) = match overlay {
            Overlay::Image {
                picture,
                from,
                to,
                opacity,
                mirror,
                radius,
            } => {
                let image = match picture {
                    Picture::Cached(image) => self.sprite(&image)?,
                    Picture::Webcam(image) => {
                        self.upload(Slot::Webcam, [image.w, image.h], &image.px)?
                    }
                };
                let [u, v] = image.inverse_size();
                let (round, radius) = round_box(to, radius);
                args[0] = round;
                args[1] = [radius, opacity as f32, mirror as u8 as f32, from.w as f32];
                args[2] = [
                    to.x as f32,
                    to.y as f32,
                    (from.w / to.w) as f32,
                    (from.h / to.h) as f32,
                ];
                args[3] = [from.x as f32, from.y as f32, u, v];
                texture = Some(image);
                (to, Shader::Quad)
            }
            Overlay::Cursor(c) => {
                let appearance = match c.appearance {
                    CursorAppearance::System => 0.0,
                    CursorAppearance::Dot => 1.0,
                    CursorAppearance::Ring => 2.0,
                };
                args[0] = [c.spots.len() as f32, appearance, c.scale, c.share];
                args[1] = [c.sin, c.cos, c.reach, 0.0];
                if let Some(sprite) = c.sprite {
                    args[0][1] = 3.0;
                    args[2] = [sprite.hot[0], sprite.hot[1], sprite.size[0], sprite.size[1]];
                    texture = Some(self.sprite(&sprite.image)?);
                }
                for (args, point) in args[6..].iter_mut().zip(c.spots) {
                    *args = [point.x as f32, point.y as f32, 0.0, 0.0];
                }
                (c.area, Shader::Pointer)
            }
            Overlay::Ellipse {
                area,
                center,
                radius,
                half_line,
                color,
            } => {
                args[0] = [
                    center.x as f32,
                    center.y as f32,
                    radius,
                    half_line.unwrap_or(-1.0),
                ];
                args[1] = unorm(color);
                args[2][0] = 1.0;
                (grown(area, 1.0), Shader::Shape)
            }
            Overlay::Spotlight {
                center,
                inner,
                outer,
                strength,
            } => {
                args[0] = [center.x as f32, center.y as f32, inner, outer - inner];
                args[2] = [2.0, strength, 0.0, 0.0];
                (output.area(), Shader::Shape)
            }
            Overlay::Round(rect, radius, color) => {
                let (round, radius) = round_box(rect, radius);
                args[0] = round;
                args[1] = unorm(color);
                args[2][1] = radius;
                (grown(rect, 1.0), Shader::Shape)
            }
        };
        let inputs: Vec<_> = texture.iter().collect();
        self.pass(output, area, shader, &args, &inputs);
        Ok(())
    }

    /// Returns the finished picture as packed RGB.
    pub(crate) fn render(
        &mut self,
        scene: &Scene,
        cache: &mut Cache,
        content: Content<'_>,
        webcam: Option<&Image>,
        time: f64,
    ) -> Result<Vec<u8>> {
        let [w, h] = [scene.layout.width as usize, scene.layout.height as usize];
        let output = self.texture(Slot::Output, [w, h])?;
        self.draw(scene, cache, content, webcam, time, &output)?;
        let packed = self.texture(Slot::Packed, [(w * 3).div_ceil(4), h])?;
        let args = Args::default();
        self.pass(&packed, packed.area(), Shader::PackRgb, &args, &[&output]);
        self.read(&packed, w * 3)
    }

    /// Room for a picture that the window can draw, but does not at the moment.
    pub(crate) fn share(
        &mut self,
        scene: &Scene,
        open: &OpenTexture,
    ) -> Result<(Texture, Arc<Shown>)> {
        let size = [scene.layout.width as usize, scene.layout.height as usize];
        self.shown.retain(|(texture, _)| texture.size == size);
        let free = |(_, shown): &(_, Arc<Shown>)| Arc::strong_count(shown) == 1;
        // The window can still be drawing the one it has just let go of, so there is a third.
        if self.shown.len() > 2
            && let Some(i) = self.shown.iter().position(free)
        {
            return Ok(self.shown.remove(i));
        }
        let texture = Texture::new(&self.device, size, RGBA, Use::Share)?;
        // SAFETY: The texture is alive, and was made to be shared.
        let handle = unsafe { texture.raw.cast::<IDXGIResource>()?.GetSharedHandle()? };
        let shown = open(handle.0 as isize).context("The window cannot draw this texture")?;
        Ok((texture, Arc::new(shown)))
    }

    /// Draws the finished picture where the window can use it.
    pub(crate) fn show(
        &mut self,
        scene: &Scene,
        cache: &mut Cache,
        content: Content<'_>,
        webcam: Option<&Image>,
        time: f64,
        (texture, shown): (Texture, Arc<Shown>),
    ) -> Result<Arc<Shown>> {
        self.draw(scene, cache, content, webcam, time, &texture)?;
        // The window's device does not wait for this one. Reading a pixel does.
        let pixel = self.texture(Slot::Packed, [1, 1])?;
        let area = D3D11_BOX {
            right: 1,
            bottom: 1,
            back: 1,
            ..Default::default()
        };
        // SAFETY: Both are unbound RGBA textures with at least this pixel.
        unsafe {
            let from = Some(&raw const area);
            self.context
                .CopySubresourceRegion(&pixel.raw, 0, 0, 0, 0, &texture.raw, 0, from)
        };
        self.read(&pixel, 4)?;
        self.shown.push((texture, shown.clone()));
        Ok(shown)
    }

    fn draw(
        &mut self,
        scene: &Scene,
        cache: &mut Cache,
        content: Content<'_>,
        webcam: Option<&Image>,
        time: f64,
        output: &Texture,
    ) -> Result<()> {
        let video = match content {
            Content::Rgba(image) => {
                let size = [image.w, image.h];
                let frame = self.upload(Slot::Frame, size, &image.px)?;
                let video = self.texture(Slot::Video, size)?;
                // SAFETY: Both are unbound RGBA textures of the same size.
                unsafe { self.context.CopyResource(&video.raw, &frame.raw) };
                video
            }
            Content::Yuv(image, matrix, size) => {
                let planes = self.upload_planes(image)?;
                self.convert(&planes, matrix, size)?
            }
            Content::Decoded(planes, matrix, size) => self.convert(planes, matrix, size)?,
        };
        for mask in scene.masks(video.size[0], video.size[1], time) {
            self.censor(&video, mask)?;
        }
        self.compose(scene, cache, &video, output, time)?;
        for overlay in scene.overlays(cache, webcam, time) {
            self.overlay(output, overlay)?;
        }
        Ok(())
    }

    /// The first `stride` bytes of each row.
    fn read(&mut self, texture: &Texture, stride: usize) -> Result<Vec<u8>> {
        let [w, h] = texture.size;
        ensure!(stride <= w * 4, "Invalid Studio download stride");
        let stage = self.texture(Slot::Readback, texture.size)?;
        let mut px = Vec::with_capacity(stride * h);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: Both textures are RGBA of the same size. Map waits for the copy, and until Unmap
        // each of the `h` rows holds at least `w * 4` bytes.
        unsafe {
            self.context.CopyResource(&stage.raw, &texture.raw);
            self.context
                .Map(&stage.raw, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..h {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                px.extend_from_slice(std::slice::from_raw_parts(row, stride));
            }
            self.context.Unmap(&stage.raw, 0);
            // A card that was lost meanwhile leaves nonsense behind.
            self.device.GetDeviceRemovedReason()?;
        }
        Ok(px)
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: This is the worker's own context. Its textures only go once it is flushed.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }
    }
}

fn unorm(color: Pixel) -> [f32; 4] {
    color.map(|v| v / 255.0)
}

#[cfg(test)]
mod tests;
