//! Incremental scroll capture with content registration in physical pixels.

mod analyze;
mod assembly;
mod blocks;
mod features;
mod matcher;
mod pinned;
mod stitch;

#[cfg(test)]
mod tests;

pub use analyze::{FrameView, validated_vertical_shift};
use std::ops::Range;
pub use stitch::{Outcome, ScrollStitcher};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Vertical,
    Horizontal,
}

pub(super) const UNCHANGED: f32 = 1.5;
const BLOCK_ROWS: usize = 16;
type Span = Range<usize>;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Rect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Rect {
    fn new(cols: Span, rows: Span) -> Self {
        Self {
            x0: cols.start,
            x1: cols.end,
            y0: rows.start,
            y1: rows.end,
        }
    }
    fn cols(self) -> Span {
        self.x0..self.x1
    }
    fn rows(self) -> Span {
        self.y0..self.y1
    }
    fn area(self) -> usize {
        self.cols().len() * self.rows().len()
    }
    fn intersects(self, other: Self) -> bool {
        overlap(&self.cols(), &other.cols()) && overlap(&self.rows(), &other.rows())
    }
    fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            x1: self.x1.max(other.x1),
            y0: self.y0.min(other.y0),
            y1: self.y1.max(other.y1),
        }
    }
    fn inflated(self, margin: usize) -> Self {
        Self {
            x0: self.x0.saturating_sub(margin),
            x1: self.x1 + margin,
            y0: self.y0.saturating_sub(margin),
            y1: self.y1 + margin,
        }
    }
    fn down(self, top: usize) -> Self {
        Self {
            y0: self.y0 + top,
            y1: self.y1 + top,
            ..self
        }
    }
    fn up(self, top: usize) -> Option<Self> {
        Some(Self {
            y0: self.y0.checked_sub(top)?,
            y1: self.y1.checked_sub(top)?,
            ..self
        })
    }
}

fn overlap(a: &Span, b: &Span) -> bool {
    a.start < b.end && a.end > b.start
}

fn overlap_rows(height: usize, shift: i32) -> Span {
    ((-shift).max(0) as usize)..height.saturating_sub(shift.max(0) as usize)
}

fn shifted(row: usize, shift: i32) -> usize {
    row.wrapping_add_signed(shift as isize)
}

fn luma(p: &[u8]) -> i32 {
    (i32::from(p[0]) * 299 + i32::from(p[1]) * 587 + i32::from(p[2]) * 114) / 1000
}

/// Turn a raw mask into half-open coordinates.
fn runs(flags: impl IntoIterator<Item = bool>) -> Vec<Span> {
    let mut start = None;
    let mut result = vec![];
    for (i, flag) in flags.into_iter().chain([false]).enumerate() {
        if flag {
            start.get_or_insert(i);
        } else if let Some(x) = start.take() {
            result.push(x..i);
        }
    }
    result
}
