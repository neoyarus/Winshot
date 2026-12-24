//! Direct comparisons for scrollbar and frozen header detection.

use image::RgbaImage;

const DIFFERENCE_THRESHOLD: u64 = 8;

/// A zero-copy view of 32-bit pixels, with optional scan-line padding.
/// Both frames must use the same byte order. Their fourth channel is ignored.
#[derive(Debug, Clone, Copy)]
pub struct FrameView<'a> {
    bytes: &'a [u8],
    width: usize,
    height: usize,
    stride: usize,
}

impl<'a> FrameView<'a> {
    pub fn new(bytes: &'a [u8], width: u32, height: u32, stride: usize) -> Option<Self> {
        let width = width as usize;
        let height = height as usize;
        if width == 0
            || height == 0
            || stride < width.checked_mul(4)?
            || stride.checked_mul(height)? > bytes.len()
        {
            return None;
        }
        Some(Self {
            bytes,
            width,
            height,
            stride,
        })
    }
    pub fn from_image(image: &'a RgbaImage) -> Option<Self> {
        Self::new(
            image.as_raw(),
            image.width(),
            image.height(),
            image.width() as usize * 4,
        )
    }
    pub fn offset(&self, x: usize, y: usize) -> Option<usize> {
        (x < self.width && y < self.height).then(|| y * self.stride + x * 4)
    }
    pub fn stride(&self) -> usize {
        self.stride
    }

    fn difference(&self, other: &Self, x: usize, y: usize) -> u64 {
        let i = y * self.stride + x * 4;
        let j = y * other.stride + x * 4;
        (0..3)
            .map(|c| u64::from(self.bytes[i + c].abs_diff(other.bytes[j + c])))
            .sum()
    }

    /// Width of the changing strip at the trailing edge.
    pub fn scrollbar_width(&self, previous: &Self) -> Option<u32> {
        if self.width != previous.width || self.height != previous.height {
            return None;
        }
        let start = self.height / 5;
        let end = self.height * 4 / 5;
        if start >= end {
            return Some(0);
        }
        let step = ((end - start) / 40).max(1);
        let mut width = 0;
        for i in 0..(self.width / 8).min(50) {
            let x = self.width - 1 - i;
            let sad: u64 = (start..end)
                .step_by(step)
                .map(|y| self.difference(previous, x, y))
                .sum();
            if sad / (end - start).div_ceil(step) as u64 > DIFFERENCE_THRESHOLD {
                width = i + 1;
            } else if width > 0 {
                break;
            }
        }
        Some(width as u32)
    }

    /// Height of the stationary header. Identical frames return their full height.
    pub fn frozen_top_rows(&self, previous: &Self, right_margin: u32) -> Option<u32> {
        if self.width != previous.width || self.height != previous.height {
            return None;
        }
        let end = self.width.saturating_sub(right_margin as usize).max(1);
        for y in 0..self.height {
            let sad: u64 = (0..end)
                .step_by(4)
                .map(|x| self.difference(previous, x, y))
                .sum();
            if sad / end.div_ceil(4) as u64 > DIFFERENCE_THRESHOLD {
                return Some(y as u32);
            }
        }
        Some(self.height as u32)
    }
}

pub fn validated_vertical_shift(shift: f64, frame_height: u32) -> Option<f64> {
    (shift.abs() < frame_height as f64).then_some(shift)
}
