//! Which graphics drivers may encode video.

use crate::gpu::Gpu;
use std::sync::RwLock;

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

#[cfg(test)]
mod tests {
    use super::is_allowed;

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
}
