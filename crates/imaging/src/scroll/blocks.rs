//! Detect portions that none of the candidate shifts explain. This lets
//! registration ignore a playing video, a sticky header or an independently
//! scrolling side panel, while retaining the real pixel coordinates for repair.

use super::features::{Pair, Score, edge_band, sad, threshold};
use super::{BLOCK_ROWS, Rect, Span, overlap_rows, shifted};

pub(super) struct Blocks<'a> {
    pair: &'a Pair,
    groups: Vec<Span>,
    mask: Vec<bool>,
    mismatch: f32,
}

#[derive(Default, Copy, Clone)]
pub(super) struct Edges {
    pub top: usize,
    pub bottom: usize,
}

// Keep the central range of groups. The two excluded edges move independently.
pub(super) struct Layout {
    pub edges: Edges,
    pub center: Span,
}

impl<'a> Blocks<'a> {
    pub fn new(pair: &'a Pair, centers: &[i32]) -> Self {
        let w = pair.cur.w;
        let n = (w / 8).clamp(1, 8);
        let mut grid = Self {
            pair,
            groups: (0..n).map(|i| i * w / n..(i + 1) * w / n).collect(),
            mask: vec![false; pair.cur.h.div_ceil(BLOCK_ROWS) * n],
            mismatch: 0.0,
        };
        let mut quartile = f32::INFINITY;
        let mut minimum = vec![f32::INFINITY; grid.mask.len()];
        let mut observed = vec![0; grid.mask.len()];
        let mut valid = vec![];
        for &shift in centers {
            valid.clear();
            for (i, cost) in grid.costs(shift).into_iter().enumerate() {
                if let Some(v) = cost {
                    valid.push(v);
                    minimum[i] = minimum[i].min(v);
                    observed[i] += 1;
                }
            }
            if valid.len() >= 4 {
                let q = valid.len() / 4;
                let (_, x, _) = valid.select_nth_unstable_by(q, f32::total_cmp);
                quartile = quartile.min(*x);
            }
        }
        grid.mismatch = 0.15 * pair.level;
        if quartile.is_finite() {
            grid.mismatch = grid.mismatch.max(3.0 * quartile);
        }
        for (i, flag) in grid.mask.iter_mut().enumerate() {
            *flag = observed[i] >= 2 && minimum[i] > grid.mismatch;
        }
        grid
    }

    fn costs(&self, shift: i32) -> Vec<Option<f32>> {
        let n = self.groups.len();
        let mut sums = vec![0.0; self.mask.len()];
        let mut counts = vec![0usize; sums.len()];
        for y in overlap_rows(self.pair.cur.h, shift) {
            let old = shifted(y, shift);
            if self.pair.cur.skips(y) || self.pair.prev.skips(old) {
                continue;
            }
            let cur = self.pair.cur.row(y);
            let prev = self.pair.prev.row(old);
            let offset = y / BLOCK_ROWS * n;
            for (i, group) in self.groups.iter().enumerate() {
                sums[offset + i] += sad(&cur[group.clone()], &prev[group.clone()]);
                counts[offset + i] += group.len();
            }
        }
        sums.into_iter()
            .zip(counts)
            .map(|(sum, n)| (n > 0).then(|| sum / n as f32))
            .collect()
    }

    pub fn cost(&self, shift: i32) -> Option<f32> {
        self.cost_in(shift, 0..self.groups.len())
    }
    fn cost_in(&self, shift: i32, center: Span) -> Option<f32> {
        let h = self.pair.cur.h;
        if overlap_rows(h, shift).len() < 4.max(h / 5) {
            return None;
        }
        let n = self.groups.len();
        let mut defined = 0;
        let mut rows = Vec::with_capacity(self.mask.len() / n);
        let costs = self.costs(shift);
        for (row, blocks) in costs.chunks_exact(n).enumerate() {
            let mut used = 0;
            let mut sum = 0.0;
            let before = defined;
            for (i, &block) in blocks.iter().enumerate() {
                if let Some(cost) = block {
                    defined += 1;
                    if !self.mask[row * n + i] && center.contains(&i) {
                        used += 1;
                        sum += cost;
                    }
                }
            }
            if before != defined {
                rows.push(if used > 0 { sum / used as f32 } else { -1.0 });
            }
        }
        let mut valid: Vec<_> = rows.iter().copied().filter(|&x| x >= 0.0).collect();
        if valid.is_empty() {
            return None;
        }
        let threshold = threshold(&mut valid, self.pair.level);
        let bridge = 1.max(40 / BLOCK_ROWS);
        let first = edge_band(&rows, threshold, bridge, false);
        let end = rows.len() - edge_band(&rows, threshold, bridge, true);
        let mut count = 0;
        let mut total = 0.0;
        for &cost in &rows[first..end] {
            if cost >= 0.0 {
                total += cost;
                count += 1;
            }
        }
        if count < 2.max(rows.len() / 3) || count * n < 4.max(defined * 3 / 10) / 2 {
            return None;
        }
        Some(total / count as f32)
    }

    pub fn layout(&self, shift: i32) -> Layout {
        let n = self.groups.len();
        let costs = self.costs(shift);
        let mut rows = Vec::with_capacity(costs.len() / n);
        for row in costs.chunks_exact(n) {
            let mut sum = 0.0;
            let mut count = 0;
            for value in row.iter().flatten() {
                sum += value;
                count += 1;
            }
            if count > 0 {
                rows.push(sum / count as f32);
            }
        }
        let mut edges = Edges::default();
        if !rows.is_empty() {
            let threshold = threshold(&mut rows.clone(), self.pair.level);
            let edge = |from_end| {
                let k = edge_band(&rows, threshold, 1.max(40 / BLOCK_ROWS), from_end);
                if k > 0 { k + 1 } else { 0 }
            };
            edges = Edges {
                top: edge(false),
                bottom: edge(true),
            };
        }
        let mut center = 0..n;
        if shift <= 0 || n < 4 {
            return Layout { edges, center };
        }
        let end = self
            .pair
            .cur
            .h
            .saturating_sub(shift as usize)
            .div_ceil(BLOCK_ROWS)
            .saturating_sub(edges.bottom);
        if end >= edges.top + 4 {
            let divergent = |i: usize| {
                let mut high = 0;
                let mut defined = 0;
                for row in edges.top..end {
                    if let Some(cost) = costs[row * n + i] {
                        defined += 1;
                        if cost > self.mismatch {
                            high += 1;
                        }
                    }
                }
                defined >= 4 && high * 10 > defined * 6
            };
            let left = (0..n).take_while(|&i| divergent(i)).count();
            let right = (left..n).rev().take_while(|&i| divergent(i)).count();
            if (left + right) * 2 < n {
                center = left..n - right;
            }
        }
        Layout { edges, center }
    }

    pub fn narrow(&self, shift: i32) -> Option<Score> {
        if shift <= 0 {
            return None;
        }
        let layout = self.layout(shift);
        if layout.center.len() == self.groups.len() {
            return None;
        }
        (shift - 2..=shift + 2)
            .filter_map(|s| {
                self.cost_in(s, layout.center.clone())
                    .map(|cost| Score { shift: s, cost })
            })
            .min_by(|a, b| a.cost.total_cmp(&b.cost))
    }

    pub fn sides(
        &self,
        shift: i32,
        layout: &Layout,
        rows: Span,
        band: &Span,
        sample_width: f64,
        pixel: impl Fn(usize) -> usize,
    ) -> Vec<Span> {
        let pair = self.pair;
        let diverges = |x: usize| {
            let mut sum = 0.0;
            let mut count = 0;
            for row in rows.clone() {
                let old = shifted(row, shift);
                if pair.cur.skips(row) || pair.prev.skips(old) {
                    continue;
                }
                sum += (pair.cur.get(row, x) - pair.prev.get(old, x)).abs();
                count += 1;
            }
            count > 0 && sum / (count as f32) > self.mismatch
        };
        // Refine to single sampled columns so a word straddling a coarse
        // group boundary is either kept or suppressed in full.
        let extend = |start: usize, step: isize| {
            let mut edge = start;
            let mut matching = 0;
            for i in 1..=pair.cur.w / 4 {
                let x = start.wrapping_add_signed(step * i as isize);
                if x >= pair.cur.w {
                    break;
                }
                if diverges(x) {
                    edge = x;
                    matching = 0;
                } else {
                    matching += 1;
                    if matching >= 3 {
                        break;
                    }
                }
            }
            edge
        };
        let mut sides = Vec::new();
        if layout.center.start > 0 {
            let end = extend(self.groups[layout.center.start - 1].end - 1, 1);
            let right = (pixel(end) as f64 + sample_width * 0.5).ceil() as usize;
            if band.start < right {
                sides.push(band.start..right.min(band.end));
            }
        }
        if layout.center.end < self.groups.len() {
            let start = extend(self.groups[layout.center.end].start, -1);
            let left = (pixel(start) as f64 - sample_width * 0.5) as usize;
            if left < band.end {
                sides.push(left..band.end);
            }
        }
        sides
    }

    pub fn dynamic(
        &self,
        shift: usize,
        layout: &Layout,
        sample_width: f64,
        pixel: impl Fn(usize) -> usize,
    ) -> Vec<Rect> {
        let n = self.groups.len();
        let rows = self.mask.len() / n;
        let overlap = self.pair.cur.h - shift;
        let end = ((overlap - 1) / BLOCK_ROWS).saturating_sub(layout.edges.bottom);
        let mut remaining = self.mask.clone();
        let mut result = Vec::new();
        let mut stack = vec![];
        for i in 0..remaining.len() {
            if !remaining[i] {
                continue;
            }
            remaining[i] = false;
            stack.push(i);
            let (mut y0, mut y1, mut x0, mut x1) = (rows, 0, n, 0);
            let mut count = 0;
            while let Some(block) = stack.pop() {
                let (row, col) = (block / n, block % n);
                y0 = y0.min(row);
                y1 = y1.max(row);
                x0 = x0.min(col);
                x1 = x1.max(col);
                count += 1;
                for (r, c) in [
                    (row.wrapping_sub(1), col),
                    (row + 1, col),
                    (row, col.wrapping_sub(1)),
                    (row, col + 1),
                ] {
                    if r < rows && c < n && remaining[r * n + c] {
                        remaining[r * n + c] = false;
                        stack.push(r * n + c);
                    }
                }
            }
            if y0 <= layout.edges.top
                || y1 >= end
                || count < 2
                || !layout.center.contains(&x0)
                || !layout.center.contains(&x1)
            {
                continue;
            }
            let left = (pixel(self.groups[x0].start) as f64 - sample_width * 0.5) as usize;
            let right =
                (pixel(self.groups[x1].end - 1) as f64 + sample_width * 0.5).ceil() as usize;
            result.push(Rect::new(
                left..right,
                y0 * BLOCK_ROWS..overlap.min((y1 + 1) * BLOCK_ROWS),
            ));
        }
        result
    }
}
