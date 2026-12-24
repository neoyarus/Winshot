//! The offscreen D3D11 compositor. Each Studio worker owns its immediate context.

use crate::media::Matrix;
use crate::model::{CensorStyle, CursorAppearance, Rect};
use crate::raster::{Channels, Image, Pixel, blur_factor, bounds, box_radii, grown, round_box};
use crate::render::{Cache, Mask, Overlay, Picture, Scene};
use anyhow::{Context as _, Result, ensure};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};
use windows::Win32::{
    Foundation::{HMODULE, RECT},
    Graphics::{
        Direct3D::{Fxc::D3DCompile, *},
        Direct3D11::*,
        Dxgi::{Common::*, IDXGIDevice},
    },
};
use windows::core::{Interface, PCSTR, s};

const RGBA: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const PLANE: DXGI_FORMAT = DXGI_FORMAT_R8_UNORM;
const FLOAT_RGBA: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const TEXTURE_LIMIT: usize = D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION as usize;
const SPRITE_BUDGET: usize = 64 << 20;
type Args = [[f32; 4]; 18];

/// A frame of the recording: RGBA, or yuv420p planes and the size to convert them to.
#[derive(Clone, Copy)]
pub(crate) enum Content<'a> {
    Rgba(&'a Image),
    Yuv(&'a Image, Matrix, [usize; 2]),
}

#[derive(Clone)]
struct Texture {
    size: [usize; 2],
    raw: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    target: Option<ID3D11RenderTargetView>,
}

impl Texture {
    fn new(
        device: &ID3D11Device,
        size: [usize; 2],
        format: DXGI_FORMAT,
        usage: D3D11_USAGE,
        image: Option<&Image>,
    ) -> Result<Self> {
        ensure!(
            size.iter().all(|n| (1..=TEXTURE_LIMIT).contains(n)),
            "Studio texture exceeds the Direct3D size limit"
        );
        ensure!(
            image.is_none_or(
                |image| [image.w, image.h] == size && image.px.len() == image.w * image.h * 4
            ),
            "Invalid Studio texture data"
        );
        let bind = match usage {
            D3D11_USAGE_STAGING => 0,
            D3D11_USAGE_DEFAULT => D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0,
            _ => D3D11_BIND_SHADER_RESOURCE.0,
        };
        let data = image.map(|image| D3D11_SUBRESOURCE_DATA {
            pSysMem: image.px.as_ptr().cast(),
            SysMemPitch: image.w as u32 * 4,
            SysMemSlicePitch: 0,
        });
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
            CPUAccessFlags: match usage {
                D3D11_USAGE_STAGING => D3D11_CPU_ACCESS_READ.0 as u32,
                D3D11_USAGE_DYNAMIC => D3D11_CPU_ACCESS_WRITE.0 as u32,
                _ => 0,
            },
            ..Default::default()
        };
        let (mut raw, mut view, mut target) = (None, None, None);
        // SAFETY: Descriptors match the resource and initial data remains valid through the call.
        unsafe {
            device.CreateTexture2D(&desc, data.as_ref().map(std::ptr::from_ref), Some(&mut raw))?;
            let raw = raw.context("Direct3D returned no texture")?;
            if bind & D3D11_BIND_SHADER_RESOURCE.0 != 0 {
                device.CreateShaderResourceView(&raw, None, Some(&mut view))?;
                ensure!(view.is_some(), "Direct3D returned no shader resource view");
            }
            if bind & D3D11_BIND_RENDER_TARGET.0 != 0 {
                device.CreateRenderTargetView(&raw, None, Some(&mut target))?;
                ensure!(target.is_some(), "Direct3D returned no render target view");
            }
            Ok(Self {
                size,
                raw,
                view,
                target,
            })
        }
    }

    fn fit(
        held: &mut Option<Self>,
        device: &ID3D11Device,
        size: [usize; 2],
        format: DXGI_FORMAT,
        usage: D3D11_USAGE,
    ) -> Result<Self> {
        if held.as_ref().is_none_or(|texture| texture.size != size) {
            *held = Some(Self::new(device, size, format, usage, None)?);
        }
        Ok(held.as_ref().unwrap().clone())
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
        let result = D3DCompile(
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
        );
        let bytes = |blob: &ID3DBlob| {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec()
        };
        if let Err(error) = result {
            let detail = errors.as_ref().map(bytes).unwrap_or_default();
            return Err(error).context(
                String::from_utf8_lossy(&detail)
                    .trim_end_matches('\0')
                    .to_string(),
            );
        }
        Ok(bytes(
            &code.context("Direct3D returned no shader bytecode")?,
        ))
    }
}

struct Bytecode {
    vertex: Vec<u8>,
    pixels: Vec<Vec<u8>>,
}

impl Bytecode {
    fn compile() -> Result<Self> {
        Ok(Self {
            vertex: compile(s!("vertex"), s!("vs_5_0"))?,
            pixels: (0..PIXEL_ENTRIES.len())
                .into_par_iter()
                .map(|i| compile(PIXEL_ENTRIES[i], s!("ps_5_0")))
                .collect::<Result<_>>()?,
        })
    }
}

#[derive(Clone, Copy)]
enum Blend {
    Replace,
    Over,
    Dim,
    Mix(f32),
}

fn blend_state(device: &ID3D11Device, blend: Blend) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    let (src, dst, alpha_src, alpha_dst) = match blend {
        Blend::Over => (
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_ALPHA,
        ),
        Blend::Dim => (
            D3D11_BLEND_ZERO,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        ),
        Blend::Mix(_) => (
            D3D11_BLEND_BLEND_FACTOR,
            D3D11_BLEND_INV_BLEND_FACTOR,
            D3D11_BLEND_BLEND_FACTOR,
            D3D11_BLEND_INV_BLEND_FACTOR,
        ),
        Blend::Replace => unreachable!(),
    };
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: src,
        DestBlend: dst,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: alpha_src,
        DestBlendAlpha: alpha_dst,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut state = None;
    // SAFETY: The descriptor and output slot are valid until CreateBlendState returns.
    unsafe { device.CreateBlendState(&desc, Some(&mut state))? };
    state.context("Direct3D returned no blend state")
}

pub(crate) struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pixels: Vec<ID3D11PixelShader>,
    constants: ID3D11Buffer,
    over: ID3D11BlendState,
    dim: ID3D11BlendState,
    mix: ID3D11BlendState,
    planes: [Option<Texture>; 3],
    video: Option<Texture>,
    webcam: Option<Texture>,
    masked: Option<Texture>,
    blur: [Option<Texture>; 2],
    output: Option<Texture>,
    packed: Option<Texture>,
    artwork: Option<(Weak<Image>, Texture)>,
    sprites: HashMap<usize, (Weak<Image>, Texture, usize)>,
    sprite_bytes: usize,
    staging: [Option<Texture>; 2],
}

impl Gpu {
    pub(crate) fn new(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        static BYTECODE: OnceLock<Result<Bytecode>> = OnceLock::new();
        let (mut device, mut context) = (None, None);
        // SAFETY: No window or borrowed adapter is needed. All D3D state belongs to this context.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("Direct3D returned no device")?;
            let context = context.context("Direct3D returned no context")?;
            let bytecode = BYTECODE
                .get_or_init(Bytecode::compile)
                .as_ref()
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            let mut vertex = None;
            device.CreateVertexShader(&bytecode.vertex, None, Some(&mut vertex))?;
            let pixels = bytecode
                .pixels
                .iter()
                .map(|bytes| {
                    let mut shader = None;
                    device.CreatePixelShader(bytes, None, Some(&mut shader))?;
                    shader.context("Direct3D returned no pixel shader")
                })
                .collect::<Result<_>>()?;
            let (mut constants, mut raster, mut sampler) = (None, None, None);
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Args>() as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ScissorEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            let constants = constants.context("Direct3D returned no constant buffer")?;
            let vertex = vertex.context("Direct3D returned no vertex shader")?;
            let raster = raster.context("Direct3D returned no rasterizer")?;
            ensure!(sampler.is_some(), "Direct3D returned no sampler");
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&vertex, None);
            context.RSSetState(&raster);
            context.PSSetConstantBuffers(0, Some(&[Some(constants.clone())]));
            context.PSSetSamplers(0, Some(&[sampler]));
            Ok(Self {
                over: blend_state(&device, Blend::Over)?,
                dim: blend_state(&device, Blend::Dim)?,
                mix: blend_state(&device, Blend::Mix(0.0))?,
                device,
                context,
                pixels,
                constants,
                planes: [None, None, None],
                video: None,
                webcam: None,
                masked: None,
                blur: [None, None],
                output: None,
                packed: None,
                artwork: None,
                sprites: HashMap::new(),
                sprite_bytes: 0,
                staging: [None, None],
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

    fn upload(&self, texture: &Texture, px: &[u8], texel: usize) -> Result<()> {
        let stride = texture.size[0] * texel;
        ensure!(
            px.len() == stride * texture.size[1],
            "Invalid Studio texture data"
        );
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: This is a dynamic texture with `texel` bytes a pixel. Rows fit the mapped pitch and are unmapped before drawing.
        unsafe {
            self.context.Map(
                &texture.raw,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )?;
            let pitch = mapped.RowPitch as usize;
            let dest = mapped.pData.cast::<u8>();
            if pitch == stride {
                std::ptr::copy_nonoverlapping(px.as_ptr(), dest, px.len());
            } else {
                for (y, row) in px.chunks_exact(stride).enumerate() {
                    std::ptr::copy_nonoverlapping(row.as_ptr(), dest.add(y * pitch), stride);
                }
            }
            self.context.Unmap(&texture.raw, 0);
        }
        Ok(())
    }

    fn sprite(&mut self, image: &Arc<Image>) -> Result<Texture> {
        let key = Arc::as_ptr(image) as usize;
        if let Some((_, texture, _)) = self.sprites.get(&key) {
            return Ok(texture.clone());
        }
        let size = image.px.len();
        if self.sprite_bytes + size > SPRITE_BUDGET {
            self.sprites.retain(|_, (image, _, bytes)| {
                let live = image.strong_count() != 0;
                if !live {
                    self.sprite_bytes -= *bytes;
                }
                live
            });
            if self.sprite_bytes + size > SPRITE_BUDGET {
                self.sprites.clear();
                self.sprite_bytes = 0;
            }
        }
        let texture = Texture::new(
            &self.device,
            [image.w, image.h],
            RGBA,
            D3D11_USAGE_IMMUTABLE,
            Some(image),
        )?;
        self.sprites
            .insert(key, (Arc::downgrade(image), texture.clone(), size));
        self.sprite_bytes += size;
        Ok(texture)
    }

    fn pass<const N: usize>(
        &self,
        target: &Texture,
        area: Rect,
        shader: Shader,
        args: &Args,
        inputs: [Option<&Texture>; N],
        blend: Blend,
    ) -> Result<()> {
        let [w, h] = target.size;
        let (left, top, right, bottom) = bounds(area, w, h);
        if left >= right || top >= bottom {
            return Ok(());
        }
        let scissor = RECT {
            left: left as i32,
            top: top as i32,
            right: right as i32,
            bottom: bottom as i32,
        };
        let viewport = D3D11_VIEWPORT {
            Width: w as f32,
            Height: h as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let (blend, factor) = match blend {
            Blend::Replace => (None, None),
            Blend::Over => (Some(&self.over), None),
            Blend::Dim => (Some(&self.dim), None),
            Blend::Mix(opacity) => (Some(&self.mix), Some([opacity; 4])),
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let context = &self.context;
        // SAFETY: The buffer holds one Args. No input aliases the render target; bindings are cleared after drawing.
        unsafe {
            context.Map(
                &self.constants,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )?;
            mapped.pData.cast::<Args>().write(*args);
            context.Unmap(&self.constants, 0);
            context.RSSetViewports(Some(&[viewport]));
            context.RSSetScissorRects(Some(&[scissor]));
            context.OMSetRenderTargets(Some(std::slice::from_ref(&target.target)), None);
            context.OMSetBlendState(blend, factor.as_ref(), u32::MAX);
            context.PSSetShader(&self.pixels[shader as usize], None);
            context.PSSetShaderResources(0, Some(&inputs.map(|t| t.and_then(|t| t.view.clone()))));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[const { None }; N]));
            context.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    /// Converts and scales a frame into the texture that censors are drawn on.
    fn convert(&mut self, image: &Image, matrix: Matrix, size: [usize; 2]) -> Result<Texture> {
        let (w, h) = (image.w, image.h);
        ensure!(
            image.px.len() == w * h * 3 / 2,
            "Invalid Studio texture data"
        );
        let (luma, chroma) = image.px.split_at(w * h);
        let (u, v) = chroma.split_at(w * h / 4);
        let mut inputs = [const { None }; 3];
        for (i, px) in [luma, u, v].into_iter().enumerate() {
            let size = if i == 0 { [w, h] } else { [w / 2, h / 2] };
            let plane = Texture::fit(
                &mut self.planes[i],
                &self.device,
                size,
                PLANE,
                D3D11_USAGE_DYNAMIC,
            )?;
            self.upload(&plane, px, 1)?;
            inputs[i] = Some(plane);
        }
        let video = Texture::fit(
            &mut self.masked,
            &self.device,
            size,
            RGBA,
            D3D11_USAGE_DEFAULT,
        )?;
        let mut args = Args::default();
        args[0][0] = w as f32 / size[0] as f32;
        args[0][1] = h as f32 / size[1] as f32;
        args[1] = matrix;
        self.pass(
            &video,
            Rect::new(0.0, 0.0, size[0] as f64, size[1] as f64),
            Shader::Convert,
            &args,
            inputs.each_ref().map(Option::as_ref),
            Blend::Replace,
        )?;
        Ok(video)
    }

    fn censor(&mut self, video: &Texture, mask: Mask) -> Result<()> {
        let [w, h] = video.size;
        let (x0, y0, x1, y1) = bounds(mask.area, w, h);
        let mut args = Args::default();
        args[1][1] = mask.opacity;
        if mask.style == CensorStyle::Solid {
            return self.pass(
                video,
                mask.area,
                Shader::Mask,
                &args,
                [None, None],
                Blend::Over,
            );
        }
        let factor = blur_factor(mask.sigma);
        let (bw, bh) = ((x1 - x0).div_ceil(factor), (y1 - y0).div_ceil(factor));
        let size = [bw, bh].map(usize::next_power_of_two);
        let size = self.blur[0]
            .as_ref()
            .map_or(size, |b| [size[0].max(b.size[0]), size[1].max(b.size[1])]);
        let a = Texture::fit(
            &mut self.blur[0],
            &self.device,
            size,
            FLOAT_RGBA,
            D3D11_USAGE_DEFAULT,
        )?;
        let b = Texture::fit(
            &mut self.blur[1],
            &self.device,
            size,
            FLOAT_RGBA,
            D3D11_USAGE_DEFAULT,
        )?;
        let scratch = Rect::new(0.0, 0.0, bw as f64, bh as f64);
        args[0] = [x0 as f32, y0 as f32, x1 as f32, y1 as f32];
        args[1][0] = factor as f32;
        self.pass(
            &a,
            scratch,
            Shader::Reduce,
            &args,
            [Some(video), None],
            Blend::Replace,
        )?;
        let sigma = mask.sigma / factor as f64;
        if sigma > 0.3 {
            args[1] = [bw as f32, bh as f32, 0.0, 0.0];
            for radius in box_radii(sigma).into_iter().filter(|&r| r != 0) {
                args[0] = [radius as f32, 1.0, 0.0, 0.0];
                self.pass(
                    &b,
                    scratch,
                    Shader::BoxBlur,
                    &args,
                    [Some(&a), None],
                    Blend::Replace,
                )?;
                args[0] = [radius as f32, 0.0, 1.0, 0.0];
                self.pass(
                    &a,
                    scratch,
                    Shader::BoxBlur,
                    &args,
                    [Some(&b), None],
                    Blend::Replace,
                )?;
            }
        }
        args[0] = [mask.area.x as f32, mask.area.y as f32, bw as f32, bh as f32];
        let block = if mask.style == CensorStyle::Pixelate {
            mask.block
        } else {
            0.0
        };
        args[1] = [factor as f32, 0.0, block, 0.0];
        let [u, v] = a.inverse_size();
        args[2] = [u, v, 0.0, 0.0];
        self.pass(
            video,
            mask.area,
            Shader::Mask,
            &args,
            [Some(&a), None],
            Blend::Mix(mask.opacity),
        )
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
        let comp = scene.composition(video.size, scene.camera(time), time);
        let mut args = Args::default();
        args[0] = [
            comp.steps.len() as f32,
            layout.background as u8 as f32,
            comp.border as u8 as f32,
            comp.passthrough as u8 as f32,
        ];
        let (round, radius) = round_args(layout.video, layout.radius);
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
        let art = if layout.background {
            let image = scene.artwork(cache);
            let key = Arc::downgrade(&image);
            if self
                .artwork
                .as_ref()
                .is_none_or(|(old, _)| !old.ptr_eq(&key))
            {
                let texture = Texture::new(
                    &self.device,
                    [image.w, image.h],
                    RGBA,
                    D3D11_USAGE_IMMUTABLE,
                    Some(&image),
                )?;
                self.artwork = Some((key, texture));
            }
            self.artwork.as_ref().map(|(_, texture)| texture)
        } else {
            None
        };
        let area = Rect::new(0.0, 0.0, layout.width, layout.height);
        self.pass(
            output,
            area,
            Shader::Compose,
            &args,
            [Some(video), art],
            Blend::Replace,
        )
    }

    fn overlay(&mut self, output: &Texture, overlay: Overlay<'_>) -> Result<()> {
        let mut args = Args::default();
        let mut texture = None;
        let mut blend = Blend::Over;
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
                        let webcam = Texture::fit(
                            &mut self.webcam,
                            &self.device,
                            [image.w, image.h],
                            RGBA,
                            D3D11_USAGE_DYNAMIC,
                        )?;
                        self.upload(&webcam, &image.px, 4)?;
                        webcam
                    }
                };
                let [u, v] = image.inverse_size();
                let (round, radius) = round_args(to, radius);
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
                blend = Blend::Dim;
                (
                    Rect::new(0.0, 0.0, output.size[0] as f64, output.size[1] as f64),
                    Shader::Shape,
                )
            }
            Overlay::Round(rect, radius, color) => {
                let (round, radius) = round_args(rect, radius);
                args[0] = round;
                args[1] = unorm(color);
                args[2][1] = radius;
                (grown(rect, 1.0), Shader::Shape)
            }
        };
        self.pass(output, area, shader, &args, [texture.as_ref(), None], blend)
    }

    pub(crate) fn submit(
        &mut self,
        scene: &Scene,
        cache: &mut Cache,
        content: Content<'_>,
        webcam: Option<&Image>,
        time: f64,
        readback: (usize, Channels),
    ) -> Result<()> {
        let mut video = match content {
            Content::Rgba(image) => {
                let video = Texture::fit(
                    &mut self.video,
                    &self.device,
                    [image.w, image.h],
                    RGBA,
                    D3D11_USAGE_DYNAMIC,
                )?;
                self.upload(&video, &image.px, 4)?;
                video
            }
            Content::Yuv(planes, matrix, size) => self.convert(planes, matrix, size)?,
        };
        let [w, h] = video.size;
        let mut masks = scene
            .masks(w, h, time)
            .filter(|m| {
                let (x0, y0, x1, y1) = bounds(m.area, w, h);
                x0 < x1 && y0 < y1
            })
            .peekable();
        if masks.peek().is_some() && matches!(content, Content::Rgba(_)) {
            let masked = Texture::fit(
                &mut self.masked,
                &self.device,
                video.size,
                RGBA,
                D3D11_USAGE_DEFAULT,
            )?;
            // SAFETY: Both unmapped RGBA textures have the same dimensions and neither is bound.
            unsafe { self.context.CopyResource(&masked.raw, &video.raw) };
            video = masked;
        }
        for mask in masks {
            self.censor(&video, mask)?;
        }
        let size = [scene.layout.width as usize, scene.layout.height as usize];
        let output = Texture::fit(
            &mut self.output,
            &self.device,
            size,
            RGBA,
            D3D11_USAGE_DEFAULT,
        )?;
        self.compose(scene, cache, &video, &output, time)?;
        scene.overlays(cache, webcam, scene.camera(time), time, &mut |overlay| {
            self.overlay(&output, overlay)
        })?;
        let (slot, channels) = readback;
        let output = if channels == Channels::Rgb {
            let size = [(size[0] * 3).div_ceil(4), size[1]];
            let packed = Texture::fit(
                &mut self.packed,
                &self.device,
                size,
                RGBA,
                D3D11_USAGE_DEFAULT,
            )?;
            self.pass(
                &packed,
                Rect::new(0.0, 0.0, size[0] as f64, size[1] as f64),
                Shader::PackRgb,
                &Args::default(),
                [Some(&output), None],
                Blend::Replace,
            )?;
            packed
        } else {
            output
        };
        let stage = Texture::fit(
            &mut self.staging[slot],
            &self.device,
            output.size,
            RGBA,
            D3D11_USAGE_STAGING,
        )?;
        // SAFETY: Both unmapped RGBA textures have the same dimensions and neither is bound.
        unsafe { self.context.CopyResource(&stage.raw, &output.raw) };
        Ok(())
    }

    #[cfg(test)]
    fn read(&self, slot: usize) -> Result<Image> {
        let stage = self.staging[slot]
            .as_ref()
            .context("No Studio frame to read")?;
        let [w, h] = stage.size;
        Ok(Image {
            w,
            h,
            px: self.read_bytes(slot, w * 4)?,
        })
    }

    pub(crate) fn read_bytes(&self, slot: usize, stride: usize) -> Result<Vec<u8>> {
        let stage = self.staging[slot]
            .as_ref()
            .context("No Studio frame to read")?;
        let [w, h] = stage.size;
        ensure!(stride <= w * 4, "Invalid Studio download stride");
        let mut px = Vec::<u8>::with_capacity(stride * h);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: Map waits for the submitted copy. Each row is initialized from the mapped texture before setting len.
        unsafe {
            self.context
                .Map(&stage.raw, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            let source = mapped.pData.cast::<u8>();
            if stride == pitch {
                std::ptr::copy_nonoverlapping(source, px.as_mut_ptr(), stride * h);
            } else {
                for y in 0..h {
                    std::ptr::copy_nonoverlapping(
                        source.add(y * pitch),
                        px.as_mut_ptr().add(y * stride),
                        stride,
                    );
                }
            }
            px.set_len(stride * h);
            self.context.Unmap(&stage.raw, 0);
            self.device.GetDeviceRemovedReason()?;
        }
        Ok(px)
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: This is the worker's own immediate context. Release its bindings and submit deferred releases.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }
    }
}

fn round_args(rect: Rect, radius: f64) -> ([f32; 4], f32) {
    let (cx, cy, hw, hh, radius) = round_box(rect, radius);
    ([cx, cy, hw, hh], radius)
}

fn unorm(color: Pixel) -> [f32; 4] {
    color.map(|v| v / 255.0)
}

#[cfg(test)]
mod tests;
