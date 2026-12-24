//! Append only newly revealed rows. A fixed banner is retained once at the
//! end. Holes from a cursor or an animation are repaired from later overlap.

use image::RgbaImage;
use std::collections::HashMap;
use std::sync::Arc;

use super::{Rect, Span, luma, matcher::Registration, overlap, runs};

pub(super) struct Assembly {
    first: Arc<RgbaImage>,
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
    pub strips: usize,
    pub bottom: usize,
    first_rows: usize,
    pending_bottom: usize,
    revisit: usize,
    sticky: Vec<f32>,
    dynamic: Vec<Rect>,
    restored_columns: Vec<Span>,
    holes: Vec<Rect>,
    handles_pinned: bool,
    max_pixels: usize,
}

struct Side {
    cols: Span,
    color: [u8; 4],
}

impl Assembly {
    pub fn new(first: Arc<RgbaImage>, handles_pinned: bool, max_pixels: usize) -> Self {
        let (width, height) = (first.width() as usize, first.height() as usize);
        let bytes = first.as_raw().clone();
        Self {
            first,
            width,
            height,
            bytes,
            strips: 0,
            bottom: 0,
            first_rows: height,
            pending_bottom: 0,
            revisit: 0,
            sticky: vec![0.0; width],
            dynamic: vec![],
            restored_columns: vec![],
            holes: vec![],
            handles_pinned,
            max_pixels,
        }
    }

    /// Reserve for the complete result, including any footer still held back.
    /// A rejected strip leaves the previous image available for export.
    fn reserve(&mut self, rows: usize) -> bool {
        let pixels = self.width * (self.height + self.bottom + rows);
        if pixels > self.max_pixels {
            return false;
        }
        let needed = pixels * 4;
        if needed <= self.bytes.capacity() {
            return true;
        }
        let limit = self.max_pixels * 4;
        let target = needed.max(self.bytes.capacity() * 3 / 2).min(limit);
        self.bytes
            .try_reserve_exact(target - self.bytes.len())
            .is_ok()
    }

    /// Return None on the memory limit, otherwise whether the output grew.
    pub fn add(
        &mut self,
        frame: &RgbaImage,
        previous: &RgbaImage,
        reg: &Registration,
        pointer: Option<Rect>,
    ) -> Option<bool> {
        if reg.shift < 0 {
            self.revisit = self
                .revisit
                .saturating_add(reg.shift.unsigned_abs() as usize);
            return Some(false);
        }
        let shift = reg.shift as usize;
        let h = frame.height() as usize;
        let revisited = self.revisit.min(shift);
        let held = if self.handles_pinned && reg.bottom > 0 {
            (h * 3 / 4).min(reg.bottom + 4.max(h / 60))
        } else {
            0
        };
        let grown = if held > self.bottom && self.pending_bottom > self.bottom {
            held.min(self.pending_bottom)
        } else {
            0
        };
        let frame_bottom = h - if self.strips == 0 { held } else { self.bottom };
        let added = (shift - revisited).min(frame_bottom);
        // A footer that grew after several frames can normally replace the
        // last few rows. On short captures or while revisiting previous rows
        // it must be appended instead. Budget for that before mutating state.
        let cut = grown.saturating_sub(self.bottom);
        let deferred = if revisited > 0 || self.height + added - self.first_rows <= cut {
            cut
        } else {
            0
        };
        if !self.reserve(added + deferred) {
            return None;
        }
        self.revisit -= revisited;
        if self.handles_pinned {
            if self.strips == 0 {
                if revisited == shift {
                    return Some(false);
                }
                self.bottom = held;
                self.truncate(self.height - held);
                self.first_rows = self.height;
            } else {
                self.pending_bottom = if held > self.bottom { held } else { 0 };
            }
        }
        if added == 0 {
            if grown > 0 {
                self.defer_growth(grown);
            }
            return Some(false);
        }
        let rows = frame_bottom - added..frame_bottom;
        let sides = if self.handles_pinned {
            self.sides(reg, rows.clone(), frame, previous)
        } else {
            vec![]
        };
        let frame_top = self.height + added - frame_bottom;
        let guard = (frame_bottom / 8).max(reg.following.start);
        let end = reg.following.end.min(frame_bottom);
        let following = guard..guard.max(end);
        let mut patches = vec![];
        let mut pastes = vec![];
        if revisited == 0 {
            for &rect in &reg.dynamic {
                if rect.y1 <= frame_bottom
                    && !self.mostly_sticky(rect)
                    && !pointer.is_some_and(|p| rect.intersects(p) && rect.area() < 4 * p.area())
                {
                    self.track_region(rect.down(frame_top));
                }
            }
            // The same frame must contain a margin of already aligned pixels
            // on both sides of a moving region before it can replace a seam.
            self.dynamic.retain(|r| r.y1 > frame_top);
            for &region in &self.dynamic {
                let Some(rect) = region.up(frame_top) else {
                    continue;
                };
                if rect.y0 >= following.start
                    && rect.y1 <= following.end
                    && !pointer.is_some_and(|p| rect.intersects(p))
                    && !reg.fixed.iter().any(|c| overlap(c, &rect.cols()))
                    && !sides.iter().any(|s| overlap(&s.cols, &rect.cols()))
                    && !self.mostly_sticky(rect)
                {
                    pastes.push(rect);
                }
            }
            if self.strips == 0
                && let Some(p) = pointer
            {
                self.record_hole(p, 0..self.first_rows, 0, &reg.band, &sides, &reg.fixed);
            }
            self.holes.retain(|&hole| {
                let Some(rect) = hole.up(frame_top) else {
                    return false;
                };
                if rect.y0 < following.start {
                    return false;
                }
                if rect.y1 > rows.start.min(following.end)
                    || pointer.is_some_and(|p| rect.intersects(p))
                {
                    return true;
                }
                patches.push(rect);
                false
            });
            if let Some(p) = pointer {
                self.record_hole(p, rows.clone(), frame_top, &reg.band, &sides, &reg.fixed);
            }
        }
        let before = self.height;
        self.append(frame, rows);
        self.fill_sides(&sides, before..self.height);
        let replacements: Vec<_> = pastes
            .iter()
            .filter_map(|&rect| self.consistent(rect, &following, frame, frame_top, frame_bottom))
            .collect();
        for rect in replacements {
            if !pointer.is_some_and(|p| rect.intersects(p)) {
                self.copy_piece(frame, rect, frame_top);
            }
        }
        for rect in patches {
            self.copy_piece(frame, rect, frame_top);
        }
        self.strips += 1;
        for rect in pastes {
            if frame_top + rect.y0 < self.first_rows {
                self.restored_columns.push(rect.x0..rect.x1.min(self.width));
            }
        }
        self.restore_sidebars();
        if grown > 0 {
            if revisited == 0 {
                self.repair(grown, frame, reg, &sides);
            } else {
                self.defer_growth(grown);
            }
        }
        Some(true)
    }

    fn sides(
        &mut self,
        reg: &Registration,
        rows: Span,
        frame: &RgbaImage,
        previous: &RgbaImage,
    ) -> Vec<Side> {
        let strict = self.bottom * 2 > frame.height() as usize;
        let mut fixed = vec![false; self.width];
        let mut diverging = vec![false; self.width];
        for cols in &reg.fixed {
            fixed[cols.clone()].fill(true);
        }
        for cols in &reg.divergent {
            diverging[cols.clone()].fill(true);
        }
        let mut fill = vec![false; self.width];
        let mut carry = vec![false; self.width];
        for x in 0..self.width {
            let before = self.sticky[x];
            self.sticky[x] = 0.5 * before + if fixed[x] { 0.5 } else { -0.5 };
            fill[x] = fixed[x] && (diverging[x] || before > if strict { 0.2 } else { -0.6 });
            carry[x] = if fixed[x] {
                !fill[x]
            } else {
                !strict && before > 0.7
            };
        }
        let mut cols_to_fill = vec![];
        for cols in runs(fill) {
            if strict && !reg.divergent.iter().any(|s| overlap(s, &cols)) {
                cols_to_fill.extend(static_columns(&cols, &rows, frame, previous));
            } else {
                cols_to_fill.push(cols);
            }
        }
        for cols in runs(carry) {
            if strict && cols.len() * 8 < self.width {
                continue;
            }
            let still: usize = static_columns(&cols, &rows, frame, previous)
                .iter()
                .map(Span::len)
                .sum();
            if still * 10 >= cols.len() * 9 {
                cols_to_fill.push(cols);
            }
        }
        cols_to_fill
            .into_iter()
            .filter_map(|cols| {
                let color = background(frame, &cols, frame.height() as usize - self.bottom)?;
                Some(Side { cols, color })
            })
            .collect()
    }

    fn mostly_sticky(&self, rect: Rect) -> bool {
        let end = rect.x1.min(self.width);
        rect.x0 < end
            && self.sticky[rect.x0..end]
                .iter()
                .filter(|&&v| v > 0.2)
                .count()
                * 2
                >= end - rect.x0
    }
    fn track_region(&mut self, mut rect: Rect) {
        self.dynamic.retain(|&region| {
            if region.inflated(16).intersects(rect) {
                rect = rect.union(region);
                false
            } else {
                true
            }
        });
        self.dynamic.push(rect);
    }
    fn record_hole(
        &mut self,
        pointer: Rect,
        rows: Span,
        top: usize,
        band: &Span,
        sides: &[Side],
        fixed: &[Span],
    ) {
        let rows = pointer.y0.max(rows.start)..pointer.y1.min(rows.end);
        let columns = pointer.x0.max(band.start)..pointer.x1.min(band.end);
        if rows.is_empty() || columns.is_empty() {
            return;
        }
        let mut segments = vec![columns];
        for side in sides.iter().map(|s| &s.cols).chain(fixed) {
            let mut keep = Vec::new();
            for part in segments {
                if !overlap(&part, side) {
                    keep.push(part);
                } else {
                    if part.start < side.start {
                        keep.push(part.start..side.start);
                    }
                    if side.end < part.end {
                        keep.push(side.end..part.end);
                    }
                }
            }
            segments = keep;
        }
        for cols in segments {
            self.holes.push(Rect::new(cols, rows.clone()).down(top));
        }
    }

    fn defer_growth(&mut self, grown: usize) {
        self.revisit = self.revisit.saturating_add(grown - self.bottom);
        self.bottom = grown;
    }

    fn repair(&mut self, grown: usize, frame: &RgbaImage, reg: &Registration, sides: &[Side]) {
        let cut = grown - self.bottom;
        let strips = self.height - self.first_rows;
        if strips <= cut {
            self.defer_growth(grown);
            return;
        }
        self.truncate(self.height - cut);
        self.bottom = grown;
        let h = frame.height() as usize;
        let top = (h / 8).max(reg.following.start);
        let rows = (h - grown).saturating_sub(top).min(strips - cut);
        if rows == 0 {
            return;
        }
        self.copy_rect(
            frame,
            Rect::new(0..self.width, h - grown - rows..h - grown),
            self.height - rows,
        );
        self.fill_sides(sides, self.height - rows..self.height);
    }

    fn restore_sidebars(&mut self) {
        if self.restored_columns.is_empty() {
            return;
        }
        let first = Arc::clone(&self.first);
        let rows = self
            .first_rows
            .min(first.height() as usize)
            .min(self.height);
        for cols in std::mem::take(&mut self.restored_columns) {
            let mut count = 0;
            for run in runs(self.sticky[cols.clone()].iter().map(|&v| v > 0.7)) {
                count += run.len();
                self.copy_rect(
                    &first,
                    Rect::new(cols.start + run.start..cols.start + run.end, 0..rows),
                    0,
                );
            }
            if count < cols.len() {
                self.restored_columns.push(cols);
            }
        }
    }

    fn truncate(&mut self, height: usize) {
        self.bytes.truncate(height * self.width * 4);
        self.height = height;
    }

    fn append(&mut self, frame: &RgbaImage, rows: Span) {
        let stride = self.width * 4;
        self.bytes
            .extend_from_slice(&frame.as_raw()[rows.start * stride..rows.end * stride]);
        self.height += rows.len();
    }
    fn copy_piece(&mut self, frame: &RgbaImage, mut rect: Rect, frame_top: usize) {
        rect.x1 = rect.x1.min(self.width);
        rect.y1 = rect
            .y1
            .min(frame.height() as usize)
            .min(self.height.saturating_sub(frame_top));
        if rect.area() > 0 {
            self.copy_rect(frame, rect, frame_top + rect.y0);
        }
    }
    fn copy_rect(&mut self, frame: &RgbaImage, rect: Rect, top: usize) {
        let stride = self.width * 4;
        let len = rect.cols().len() * 4;
        for (offset, y) in rect.rows().enumerate() {
            let dst = (top + offset) * stride + rect.x0 * 4;
            let src = y * stride + rect.x0 * 4;
            self.bytes[dst..dst + len].copy_from_slice(&frame.as_raw()[src..src + len]);
        }
    }
    fn fill_sides(&mut self, sides: &[Side], rows: Span) {
        for side in sides {
            for y in rows.clone() {
                let row = y * self.width;
                let slice = &mut self.bytes[4 * (row + side.cols.start)..4 * (row + side.cols.end)];
                slice.as_chunks_mut::<4>().0.fill(side.color);
            }
        }
    }
    pub fn finish(mut self, frame: &RgbaImage) -> RgbaImage {
        if self.bottom > 0 {
            let end = frame.height() as usize;
            self.append(frame, end - self.bottom..end);
        }
        RgbaImage::from_raw(self.width as u32, self.height as u32, self.bytes)
            .expect("complete rows")
    }

    // Widen a partially detected animation until all four sides align.
    fn consistent(
        &self,
        mut rect: Rect,
        following: &Span,
        frame: &RgbaImage,
        frame_top: usize,
        bottom: usize,
    ) -> Option<Rect> {
        const STEP: usize = 8;
        const BAND: usize = 6;
        let limit = (bottom / 2).max(480);
        let mismatch = |rows: Span, cols: Span| {
            let mut diff = 0;
            let mut count = 0;
            let dy = (rows.len() / 8).max(1);
            let dx = (cols.len() / 64).max(1);
            for y in rows.step_by(dy) {
                if y >= bottom || y + frame_top >= self.height {
                    continue;
                }
                for x in cols.clone().step_by(dx) {
                    if x >= self.width {
                        continue;
                    }
                    let i = ((frame_top + y) * self.width + x) * 4;
                    let a = luma(&frame[(x as u32, y as u32)].0);
                    diff += (a - luma(&self.bytes[i..i + 4])).abs();
                    count += 1;
                }
            }
            (count >= 8).then_some(diff > count * 3)
        };
        let has_detail = |rows: Span, cols: Span| {
            let dx = (cols.len() / 96).max(1);
            for row in rows {
                if row >= bottom {
                    continue;
                }
                let (mut low, mut high) = (255, 0);
                for x in cols.clone().step_by(dx) {
                    if x >= self.width {
                        continue;
                    }
                    let v = luma(&frame[(x as u32, row as u32)].0);
                    low = low.min(v);
                    high = high.max(v);
                }
                if high - low > 40 {
                    return true;
                }
            }
            false
        };
        for _ in 0..limit / STEP {
            let before = rect;
            if mismatch(rect.y0.saturating_sub(BAND)..rect.y0, rect.cols()) == Some(true) {
                rect.y0 = rect.y0.checked_sub(STEP)?;
            }
            if mismatch(rect.y1..rect.y1 + BAND, rect.cols()) == Some(true) {
                rect.y1 += STEP;
            }
            if mismatch(rect.rows(), rect.x0.saturating_sub(BAND)..rect.x0) == Some(true) {
                rect.x0 = rect.x0.checked_sub(STEP)?;
            }
            if mismatch(rect.rows(), rect.x1..rect.x1 + BAND) == Some(true) {
                rect.x1 += STEP;
            }
            if before == rect {
                break;
            }
            if rect.y0 < following.start || rect.y1 > following.end || rect.x1 > self.width {
                return None;
            }
        }
        if mismatch(rect.y0.saturating_sub(BAND)..rect.y0, rect.cols()) != Some(false)
            || mismatch(rect.y1..rect.y1 + BAND, rect.cols()) != Some(false)
        {
            return None;
        }
        if !has_detail(rect.y0.saturating_sub(2 * BAND)..rect.y0, rect.cols())
            && !has_detail(rect.y1..rect.y1 + 2 * BAND, rect.cols())
        {
            return None;
        }
        Some(rect)
    }
}

fn static_columns(cols: &Span, rows: &Span, frame: &RgbaImage, previous: &RgbaImage) -> Vec<Span> {
    let step = (rows.len() / 48).max(1);
    let mask = cols.clone().step_by(2).map(|x| {
        let mut count = 0;
        let mut changed = 0;
        for y in rows.clone().step_by(step) {
            let at = (x as u32, y as u32);
            if (luma(&frame[at].0) - luma(&previous[at].0)).abs() > 8 {
                changed += 1;
            }
            count += 1;
        }
        changed * 20 <= count
    });
    runs(mask)
        .into_iter()
        .map(|r| cols.start + r.start * 2..(cols.start + r.end * 2).min(cols.end))
        .filter(|r| r.len() >= 2)
        .collect()
}

// Quantize only the bucket key. Once the mode is known, use the mean of the
// original RGB values in that bucket. Prefer the first bucket in exact ties.
fn background(image: &RgbaImage, cols: &Span, end: usize) -> Option<[u8; 4]> {
    let dx = (cols.len() / 24).max(1);
    let dy = (end / 64).max(1);
    let mut buckets = HashMap::new();
    let mut sums: Vec<[u32; 4]> = Vec::new();
    for y in (0..end).step_by(dy) {
        for x in cols.clone().step_by(dx) {
            let p = image[(x as u32, y as u32)];
            let key = [p[0] >> 3, p[1] >> 3, p[2] >> 3];
            let index = *buckets.entry(key).or_insert_with(|| {
                sums.push([0; 4]);
                sums.len() - 1
            });
            let sum = &mut sums[index];
            for i in 0..3 {
                sum[i] += p[i] as u32;
            }
            sum[3] += 1;
        }
    }
    let sum = sums.iter().rev().max_by_key(|s| s[3])?;
    let channel = |i: usize| ((sum[i] + sum[3] / 2) / sum[3]) as u8;
    Some([channel(0), channel(1), channel(2), 255])
}
