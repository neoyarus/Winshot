//! Which graphics drivers may encode video.

use crate::gpu::Gpu;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIDevice,
    IDXGIFactory1,
};
use windows::core::Interface;

const AMD: u32 = 0x1002;
/// The first AMD driver whose encoder crashes the process, in about 3% of recordings. Later drivers do the same.
const FIRST_FAULTY_AMD: [u16; 4] = [32, 0, 32029, 2010];

pub fn allows_hardware(gpu: &Gpu) -> bool {
    gpu.driver()
        .is_none_or(|(vendor, version)| is_allowed(vendor, version))
}

fn is_allowed(vendor: u32, version: [u16; 4]) -> bool {
    vendor != AMD || version < FIRST_FAULTY_AMD
}

/// Pick a vendor-specific FFmpeg encoder without loading an encoder or creating a device.
pub fn studio_hardware_encoder() -> Option<&'static str> {
    let mut drivers = Vec::new();
    // SAFETY: these calls only enumerate the adapters and query driver metadata.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for index in 0.. {
            let adapter = match factory.EnumAdapters1(index) {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(_) => return None,
            };
            let desc = adapter.GetDesc1().ok()?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let version = adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok();
            let version = version.map(|v| [48, 32, 16, 0].map(|shift| (v >> shift) as u16));
            drivers.push((desc.VendorId, version));
        }
    }
    studio_encoder(&drivers)
}

fn studio_encoder(drivers: &[(u32, Option<[u16; 4]>)]) -> Option<&'static str> {
    // AMF can pick another AMD adapter on a multi-GPU system.
    let safe_amd = drivers.iter().all(|&(vendor, version)| {
        vendor != AMD || version.is_some_and(|version| is_allowed(vendor, version))
    });
    drivers.iter().find_map(|&(vendor, _)| match vendor {
        AMD if safe_amd => Some("h264_amf"),
        0x10de => Some("h264_nvenc"),
        0x8086 => Some("h264_qsv"),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::{AMD, is_allowed, studio_encoder};

    #[test]
    fn blocks_faulty_amd_drivers_only() {
        assert!(is_allowed(0x1002, [32, 0, 31000, 9999]));
        assert!(!is_allowed(0x1002, [32, 0, 32029, 2010]));
        assert!(!is_allowed(0x1002, [32, 0, 32031, 5009]));
        assert!(is_allowed(0x10de, [32, 0, 32031, 5009]));
    }

    #[test]
    fn studio_skips_amf_if_any_amd_adapter_is_blocked_or_unknown() {
        let safe = (AMD, Some([32, 0, 32029, 2009]));
        let blocked = (AMD, Some([32, 0, 32029, 2010]));
        assert_eq!(studio_encoder(&[safe]), Some("h264_amf"));
        assert_eq!(studio_encoder(&[safe, blocked]), None);
        assert_eq!(studio_encoder(&[(AMD, None)]), None);
        assert_eq!(
            studio_encoder(&[blocked, (0x10de, None)]),
            Some("h264_nvenc")
        );
        assert_eq!(studio_encoder(&[(0x8086, None)]), Some("h264_qsv"));
    }
}
