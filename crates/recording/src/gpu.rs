//! Direct3D: cropping, drawing over frames, and converting them for the encoder.

use crate::pixels::{Area, Patch};
use anyhow::{Context, Result};
use std::mem::ManuallyDrop;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::*,
        Direct3D11::*,
        Dxgi::{Common::*, IDXGIDevice},
    },
};
use windows::core::Interface;

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        Self::create(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| Self::software())
    }

    pub fn software() -> Result<Self> {
        Self::create(D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_FLAG(0))
    }

    fn create(driver: D3D_DRIVER_TYPE, flags: D3D11_CREATE_DEVICE_FLAG) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                flags | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .context("Direct3D is not available")?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (
            device.context("Direct3D is not available")?,
            context.context("Direct3D is not available")?,
        );
        // The capture and the encoder use the device from their own threads.
        let _ = unsafe {
            device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true)
        };
        Ok(Self { device, context })
    }

    /// The graphics card's vendor and driver version.
    pub fn driver(&self) -> Option<(u32, [u16; 4])> {
        unsafe {
            let adapter = self.device.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?;
            let version = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok()?;
            let part = |shift: u32| (version >> shift) as u16;
            Some((
                adapter.GetDesc().ok()?.VendorId,
                [part(48), part(32), part(16), part(0)],
            ))
        }
    }

    pub fn texture(
        &self,
        width: usize,
        height: usize,
        format: DXGI_FORMAT,
        bind: D3D11_BIND_FLAG,
        readable: bool,
    ) -> Result<ID3D11Texture2D> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: width as u32,
            Height: height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if readable {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind.0 as u32,
            CPUAccessFlags: if readable {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe {
            self.device
                .CreateTexture2D(&description, None, Some(&mut texture))
        }
        .context("the graphics card is out of memory")?;
        texture.context("the graphics card is out of memory")
    }
}

/// Copies textures back to the CPU through one reused staging texture.
#[derive(Default)]
pub struct Readback {
    staging: Option<(usize, usize, DXGI_FORMAT, ID3D11Texture2D)>,
}

impl Readback {
    /// Gives `read` the pixels of `area` and their row pitch. NV12 has its chroma plane at `pitch * height`.
    pub fn read<T>(
        &mut self,
        gpu: &Gpu,
        source: &ID3D11Texture2D,
        format: DXGI_FORMAT,
        area: Area,
        read: impl FnOnce(&[u8], usize) -> T,
    ) -> Result<T> {
        let (width, height) = (area.width, area.height);
        let fits = |s: &(usize, usize, DXGI_FORMAT, _)| {
            s.2 == format
                && if format == DXGI_FORMAT_NV12 {
                    (s.0, s.1) == (width, height)
                } else {
                    s.0 >= width && s.1 >= height
                }
        };
        if !self.staging.as_ref().is_some_and(fits) {
            self.staging = Some((
                width,
                height,
                format,
                gpu.texture(width, height, format, D3D11_BIND_FLAG(0), true)?,
            ));
        }
        let Some((_, _, _, staging)) = &self.staging else {
            unreachable!()
        };
        unsafe {
            let area = box_of(area);
            gpu.context
                .CopySubresourceRegion(staging, 0, 0, 0, 0, source, 0, Some(&area));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .context("the graphics card stopped responding")?;
            let pitch = map.RowPitch as usize;
            let rows = if format == DXGI_FORMAT_NV12 {
                height * 3 / 2
            } else {
                height
            };
            let row = if format == DXGI_FORMAT_NV12 {
                width
            } else {
                width * 4
            };
            let bytes =
                std::slice::from_raw_parts(map.pData as *const u8, pitch * (rows - 1) + row);
            let result = read(bytes, pitch);
            gpu.context.Unmap(staging, 0);
            Ok(result)
        }
    }
}

pub fn box_of(area: Area) -> D3D11_BOX {
    D3D11_BOX {
        left: area.x as u32,
        top: area.y as u32,
        front: 0,
        right: (area.x + area.width) as u32,
        bottom: (area.y + area.height) as u32,
        back: 1,
    }
}

/// Draws patches over a texture by reading back only the parts they touch.
pub fn draw(
    gpu: &Gpu,
    readback: &mut Readback,
    target: &ID3D11Texture2D,
    (width, height): (usize, usize),
    patches: &[Patch],
) -> Result<()> {
    for patch in patches {
        let Some(area) = patch.area(width, height) else {
            continue;
        };
        let stride = area.width * 4;
        let mut pixels = readback.read(
            gpu,
            target,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            area,
            |bytes, pitch| {
                let mut copy = Vec::with_capacity(stride * area.height);
                for y in 0..area.height {
                    copy.extend_from_slice(&bytes[y * pitch..][..stride]);
                }
                copy
            },
        )?;
        patch.blend(&mut pixels, stride, area);
        unsafe {
            gpu.context.UpdateSubresource(
                target,
                0,
                Some(&box_of(area)),
                pixels.as_ptr().cast(),
                stride as u32,
                0,
            )
        };
    }
    Ok(())
}

/// Converts BGRA textures to NV12 with the graphics card's video processor.
pub struct Converter {
    gpu: Gpu,
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    formats: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    width: usize,
    height: usize,
}

impl Converter {
    pub fn new(gpu: &Gpu, width: usize, height: usize, fps: u32) -> Result<Self> {
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: width as u32,
            InputHeight: height as u32,
            OutputFrameRate: rate,
            OutputWidth: width as u32,
            OutputHeight: height as u32,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        unsafe {
            let video: ID3D11VideoDevice = gpu.device.cast()?;
            let context: ID3D11VideoContext = gpu.context.cast()?;
            let formats = video.CreateVideoProcessorEnumerator(&content)?;
            let processor = video.CreateVideoProcessor(&formats, 0)?;
            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            // Bit 2 selects BT.709 and bits 4 to 5 the range: full for the input, 16 to 235 for the output.
            context.VideoProcessorSetStreamColorSpace(
                &processor,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 },
            );
            context.VideoProcessorSetOutputColorSpace(
                &processor,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: 1 << 2 | 1 << 4,
                },
            );
            Ok(Self {
                gpu: gpu.clone(),
                video,
                context,
                formats,
                processor,
                width,
                height,
            })
        }
    }

    /// Writes into `reuse` when given. The hardware encoder keeps its frames, so those need a new texture each.
    pub fn convert(
        &self,
        frame: &ID3D11Texture2D,
        reuse: Option<ID3D11Texture2D>,
    ) -> Result<ID3D11Texture2D> {
        let target = match reuse {
            Some(texture) => texture,
            None => self.gpu.texture(
                self.width,
                self.height,
                DXGI_FORMAT_NV12,
                D3D11_BIND_RENDER_TARGET,
                false,
            )?,
        };
        unsafe {
            let (mut input, mut output) = (None, None);
            self.video.CreateVideoProcessorInputView(
                frame,
                &self.formats,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut input),
            )?;
            self.video.CreateVideoProcessorOutputView(
                &target,
                &self.formats,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut output),
            )?;
            let output = output.context("the video processor has no output")?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                &output,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(target)
    }
}
