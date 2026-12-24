//! Which graphics drivers may encode video.

use crate::gpu::Gpu;
use std::sync::RwLock;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIDevice,
    IDXGIFactory1,
};
use windows::core::Interface;

const AMD: u32 = 0x1002;
/// The first AMD driver whose encoder crashes the process, in about 3% of recordings. Later drivers do the same.
const FIRST_FAULTY_AMD: [u16; 4] = [32, 0, 32029, 2010];
static BLOCKLIST: RwLock<Vec<String>> = RwLock::new(Vec::new());

pub fn set_hardware_encoder_blocklist(list: Vec<String>) {
    *BLOCKLIST.write().unwrap_or_else(|e| e.into_inner()) = list;
}

pub fn allows_hardware(gpu: &Gpu) -> bool {
    let Some((vendor, version)) = gpu.driver() else {
        return true;
    };
    let list = BLOCKLIST.read().unwrap_or_else(|e| e.into_inner());
    let allowed = is_allowed(vendor, version, &list);
    if !allowed {
        log::info!(target: "winshot_diagnostics", "Hardware video encoder disabled for {vendor:04x}:{}; using the software encoder", version_string(version));
    }
    allowed
}

fn version_string([a, b, c, d]: [u16; 4]) -> String {
    format!("{a}.{b}.{c}.{d}")
}

fn is_allowed(vendor: u32, version: [u16; 4], list: &[String]) -> bool {
    if vendor == AMD && version >= FIRST_FAULTY_AMD {
        return false;
    }
    let version = version_string(version);
    let identity = format!("{vendor:04x}:{version}");
    let wildcard = format!("*:{version}");
    !list
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(&identity) || entry.eq_ignore_ascii_case(&wildcard))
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
    let list = BLOCKLIST.read().unwrap_or_else(|e| e.into_inner());
    studio_encoder(&drivers, &list)
}

fn studio_encoder(drivers: &[(u32, Option<[u16; 4]>)], list: &[String]) -> Option<&'static str> {
    // FFmpeg can pick another adapter of the same vendor on a multi-GPU system.
    let safe = |vendor| {
        let mut same = drivers.iter().filter(|driver| driver.0 == vendor);
        same.all(|&(_, version)| match version {
            Some(version) => is_allowed(vendor, version, list),
            None => vendor != AMD,
        })
    };
    drivers.iter().find_map(|&(vendor, _)| match vendor {
        _ if !safe(vendor) => None,
        AMD => Some("h264_amf"),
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
        assert!(is_allowed(0x1002, [32, 0, 31000, 9999], &[]));
        assert!(!is_allowed(0x1002, [32, 0, 32029, 2010], &[]));
        assert!(!is_allowed(0x1002, [32, 0, 32031, 5009], &[]));
        assert!(is_allowed(0x10de, [32, 0, 32031, 5009], &[]));
    }

    #[test]
    fn learned_entries_match_a_vendor_or_any_vendor_at_that_version() {
        let list = ["10DE:32.0.1.2".into(), "*:32.0.3.4".into()];
        assert!(!is_allowed(0x10de, [32, 0, 1, 2], &list));
        assert!(is_allowed(0x8086, [32, 0, 1, 2], &list));
        assert!(!is_allowed(0x8086, [32, 0, 3, 4], &list));
        assert!(is_allowed(0x10de, [32, 0, 3, 5], &list));
    }

    #[test]
    fn studio_skips_amf_if_any_amd_adapter_is_blocked_or_unknown() {
        let safe = (AMD, Some([32, 0, 32029, 2009]));
        let blocked = (AMD, Some([32, 0, 32029, 2010]));
        assert_eq!(studio_encoder(&[safe], &[]), Some("h264_amf"));
        assert_eq!(studio_encoder(&[safe, blocked], &[]), None);
        assert_eq!(studio_encoder(&[(AMD, None)], &[]), None);
        assert_eq!(
            studio_encoder(&[blocked, (0x10de, None)], &[]),
            Some("h264_nvenc")
        );
        assert_eq!(studio_encoder(&[(0x8086, None)], &[]), Some("h264_qsv"));
        let learned = ["10de:32.0.1.2".into()];
        let nvidia = (0x10de, Some([32, 0, 1, 2]));
        assert_eq!(studio_encoder(&[nvidia, safe], &learned), Some("h264_amf"));
        assert_eq!(studio_encoder(&[nvidia], &learned), None);
    }
}
