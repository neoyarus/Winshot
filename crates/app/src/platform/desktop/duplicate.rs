//! Copies a screen on the graphics card, in a fraction of the time GDI takes. Anything unusual
//! is an error, and the caller then uses GDI.
use super::{Region, cursor};
use crate::host::device::{Gpu, Texture, buffer_of, made};
use anyhow::{Context as _, Result, ensure};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Devices::Display::*,
        Graphics::{
            Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::Performance::QueryPerformanceCounter,
        UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetCursorInfo},
    },
    core::Interface,
};

/// A new frame normally arrives within one or two refreshes.
const PATIENCE: Duration = Duration::from_millis(100);

/// Copies the monitor that covers exactly `part` as opaque BGRA. `read` gets the pixels and the
/// length of a row in bytes.
pub fn screen(gpu: &Gpu, part: Region, read: impl FnOnce(&[u8], usize)) -> Result<Texture> {
    unsafe {
        let mut asked = 0;
        QueryPerformanceCounter(&mut asked)?;
        let device = &gpu.device;
        let (output, desc) = output(device, part)?;
        let (copies, white) = match desc.ColorSpace {
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 => (output.DuplicateOutput(device)?, 0.),
            DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 => {
                let white = sdr_white(&desc.DeviceName).context("The HDR brightness is unknown")?;
                let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT];
                (output.DuplicateOutput1(device, 0, &formats)?, white)
            }
            other => anyhow::bail!("Unknown color space {}", other.0),
        };
        let frame = next_frame(&copies, asked, part)?;
        let turns = (desc.Rotation.0 - DXGI_MODE_ROTATION_IDENTITY.0).max(0) as f32;
        let (texture, stage) = upright(gpu, &frame, part, [turns, white, 0., 0.])?;
        let context = device.GetImmediateContext()?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // Waiting inside Map would keep the window from using the device meanwhile.
        let no_wait = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
        context.Flush();
        while let Err(error) = context.Map(&stage, 0, D3D11_MAP_READ, no_wait, Some(&mut mapped)) {
            ensure!(error.code() == DXGI_ERROR_WAS_STILL_DRAWING, error);
            std::thread::sleep(Duration::from_micros(300));
        }
        let pitch = mapped.RowPitch as usize;
        read(
            std::slice::from_raw_parts(mapped.pData.cast(), pitch * part.h as usize),
            pitch,
        );
        context.Unmap(&stage, 0);
        copies.ReleaseFrame()?;
        // A card that was lost meanwhile leaves nonsense behind.
        device.GetDeviceRemovedReason()?;
        Ok(texture)
    }
}

unsafe fn output(device: &ID3D11Device, part: Region) -> Result<(IDXGIOutput6, DXGI_OUTPUT_DESC1)> {
    unsafe {
        let mut adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
        if !adapter.GetParent::<IDXGIFactory1>()?.IsCurrent().as_bool() {
            // A screen was added, turned or switched to HDR, which only a new factory notices.
            let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
            adapter = factory.EnumAdapterByLuid(adapter.GetDesc()?.AdapterLuid)?;
        }
        for i in 0.. {
            let output: IDXGIOutput6 = adapter.EnumOutputs(i)?.cast()?;
            let desc = output.GetDesc1()?;
            let r = desc.DesktopCoordinates;
            if [r.left, r.top, r.right, r.bottom] == [part.x, part.y, part.right(), part.bottom()] {
                return Ok((output, desc));
            }
        }
        unreachable!("EnumOutputs ends with an error")
    }
}

/// Waits for a frame that was drawn after `asked`, so windows hidden before that are gone.
unsafe fn next_frame(
    copies: &IDXGIOutputDuplication,
    asked: i64,
    part: Region,
) -> Result<ID3D11Texture2D> {
    let until = Instant::now() + PATIENCE;
    let mut drawn_pointer = false;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        ensure!(!left.is_zero(), "No new frame arrived");
        let (mut info, mut frame) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        unsafe {
            copies.AcquireNextFrame(left.as_millis() as u32 + 1, &mut info, &mut frame)?;
            if info.LastMouseUpdateTime != 0 {
                drawn_pointer = !info.PointerPosition.Visible.as_bool();
            }
            if info.LastPresentTime >= asked {
                let (x, y) = cursor();
                ensure!(
                    !(drawn_pointer && part.contains(x, y) && pointer_shows()),
                    "The pointer is part of the picture"
                );
                return Ok(frame.context("The frame is missing")?.cast()?);
            }
            copies.ReleaseFrame()?;
        }
    }
}

fn pointer_shows() -> bool {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetCursorInfo(&mut info) }.is_ok() && info.flags.0 & CURSOR_SHOWING.0 != 0
}

/// Draws the frame the way it hangs on the desk, in SDR. Returns that and a copy to read from.
unsafe fn upright(
    gpu: &Gpu,
    frame: &ID3D11Texture2D,
    part: Region,
    how: [f32; 4],
) -> Result<(Texture, ID3D11Texture2D)> {
    unsafe {
        let device = &gpu.device;
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: part.w,
            Height: part.h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..Default::default()
        };
        let (mut to, mut stage) = (None, None);
        let to = made(device.CreateTexture2D(&desc, None, Some(&mut to)), to)?;
        (desc.Usage, desc.BindFlags) = (D3D11_USAGE_STAGING, 0);
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let stage = made(device.CreateTexture2D(&desc, None, Some(&mut stage)), stage)?;
        let (mut source, mut target, mut result) = (None, None, None);
        made(
            device.CreateShaderResourceView(frame, None, Some(&mut source)),
            source.as_ref(),
        )?;
        made(
            device.CreateRenderTargetView(&to, None, Some(&mut target)),
            target.as_ref(),
        )?;
        let result = made(
            device.CreateShaderResourceView(&to, None, Some(&mut result)),
            result,
        )?;
        // The windows draw with the immediate context meanwhile. A list of commands runs as a
        // whole and leaves their state alone.
        let mut commands = None;
        let commands = made(
            device.CreateDeferredContext(0, Some(&mut commands)),
            commands,
        )?;
        commands.OMSetRenderTargets(Some(&[target]), None);
        commands.RSSetViewports(Some(&[D3D11_VIEWPORT {
            Width: part.w as f32,
            Height: part.h as f32,
            MaxDepth: 1.,
            ..Default::default()
        }]));
        commands.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        commands.VSSetShader(&gpu.corner, None);
        commands.PSSetShader(&gpu.upright, None);
        commands.PSSetConstantBuffers(0, Some(&[Some(buffer_of(device, &how)?)]));
        commands.PSSetShaderResources(0, Some(&[source]));
        commands.Draw(3, 0);
        commands.CopyResource(&stage, &to);
        let mut list = None;
        let list = made(commands.FinishCommandList(false, Some(&mut list)), list)?;
        device
            .GetImmediateContext()?
            .ExecuteCommandList(&list, true);
        Ok((Texture(result), stage))
    }
}

/// How bright Windows shows SDR white on an HDR screen, in units of 80 nits.
fn sdr_white(screen: &[u16; 32]) -> Option<f32> {
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes)
            .ok()
            .ok()?;
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        path.iter().take(paths as usize).find_map(|path| {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of_val(&source) as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            };
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
            white.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: size_of_val(&white) as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            };
            (DisplayConfigGetDeviceInfo(&mut source.header) == 0
                && source.viewGdiDeviceName == *screen
                && DisplayConfigGetDeviceInfo(&mut white.header) == 0
                && white.SDRWhiteLevel > 0)
                .then_some(white.SDRWhiteLevel as f32 / 1000.)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};

    fn draw<T: Copy>(
        gpu: &Gpu,
        [w, h]: [u32; 2],
        format: DXGI_FORMAT,
        frame: &[T],
        how: [f32; 4],
    ) -> Vec<[u8; 4]> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: frame.as_ptr().cast(),
            SysMemPitch: w * size_of::<T>() as u32,
            ..Default::default()
        };
        let (w, h) = if how[0] as u32 % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        };
        unsafe {
            let mut texture = None;
            gpu.device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                .unwrap();
            let part = Region::new(0, 0, w, h);
            let (_, stage) = upright(gpu, &texture.unwrap(), part, how).unwrap();
            let context = gpu.device.GetImmediateContext().unwrap();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .unwrap();
            let row = |y| mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
            let pixels = (0..h as usize)
                .flat_map(|y| std::slice::from_raw_parts(row(y).cast(), w as usize))
                .copied()
                .collect();
            context.Unmap(&stage, 0);
            pixels
        }
    }

    #[test]
    fn turned_screens_come_out_upright() {
        let gpu = Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap();
        // The picture 1 2 3 / 4 5 6 as the card holds it for each way a monitor can hang.
        for (turns, size, held) in [
            (0, [3, 2], [1, 2, 3, 4, 5, 6]),
            (1, [2, 3], [3, 6, 2, 5, 1, 4]),
            (2, [3, 2], [6, 5, 4, 3, 2, 1]),
            (3, [2, 3], [4, 1, 5, 2, 6, 3]),
        ] {
            let frame = held.map(|n| [n, 2 * n, 3 * n, 0u8]);
            let how = [turns as f32, 0., 0., 0.];
            let drawn = draw(&gpu, size, DXGI_FORMAT_B8G8R8A8_UNORM, &frame, how);
            let wanted = [1, 2, 3, 4, 5, 6].map(|n| [n, 2 * n, 3 * n, 255]);
            assert_eq!(drawn, wanted, "{turns}");
        }
    }

    #[test]
    fn hdr_white_and_grays_become_sdr() {
        let gpu = Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap();
        // Half floats: 0, 0.0025, 0.5, 1.5, 3, 8 and -1, on a screen that shows white at 3.
        let frame = [0x0000u16, 0x191f, 0x3800, 0x3e00, 0x4200, 0x4800, 0xbc00];
        let frame = frame.map(|v| [v, v, v, 0x3c00]);
        let how = [0., 3., 0., 0.];
        let drawn = draw(&gpu, [7, 1], DXGI_FORMAT_R16G16B16A16_FLOAT, &frame, how);
        let levels = drawn.iter().map(|p| p[0]).collect::<Vec<_>>();
        // 0.5 / 3 is 0.167 of white in light, which sRGB stores as 0.445.
        assert_eq!(levels, [0, 3, 113, 188, 255, 255, 0]);
        assert!(
            drawn
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255)
        );
    }

    /// Run on a desktop where nothing moves.
    #[test]
    #[ignore = "needs a desktop"]
    fn the_card_and_gdi_copy_the_same_picture() {
        let gpu = Gpu::create(D3D_DRIVER_TYPE_HARDWARE).unwrap();
        for part in super::super::screens() {
            let gdi = super::super::capture(part, false).unwrap();
            let start = Instant::now();
            let mut card = vec![];
            screen(&gpu, part, |pixels, pitch| {
                let row = part.w as usize * 4;
                card.extend(pixels.chunks(pitch).flat_map(|r| r[..row].to_vec()));
            })
            .unwrap();
            let took = start.elapsed();
            let gdi = gdi.as_raw().as_chunks::<4>().0;
            let mut off = [0; 256];
            for (a, b) in gdi.iter().zip(card.as_chunks::<4>().0) {
                let far = (0..3).map(|i| a[i].abs_diff(b[2 - i])).max().unwrap();
                off[far as usize] += 1;
            }
            let all = part.w as usize * part.h as usize;
            let (same, near) = (off[0], off[1..17].iter().sum::<usize>());
            println!(
                "{part:?}: {took:?}, {:.2}% the same, {:.2}% up to 16 levels off, {} pixels more",
                same as f64 / all as f64 * 100.,
                near as f64 / all as f64 * 100.,
                all - same - near
            );
            assert!(same > all * 9 / 10);
        }
    }
}
