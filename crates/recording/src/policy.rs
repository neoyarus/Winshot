//! Which graphics drivers may encode video.

use crate::gpu::Gpu;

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

#[cfg(test)]
mod tests {
    use super::is_allowed;

    #[test]
    fn blocks_faulty_amd_drivers_only() {
        assert!(is_allowed(0x1002, [32, 0, 31000, 9999]));
        assert!(!is_allowed(0x1002, [32, 0, 32029, 2010]));
        assert!(!is_allowed(0x1002, [32, 0, 32031, 5009]));
        assert!(is_allowed(0x10de, [32, 0, 32031, 5009]));
    }
}
