//! Sample up to 320 columns. Center each row on its median luminance to
//! register text independently from a fixed gradient behind it.

use image::RgbaImage;
use rayon::prelude::*;

use super::{Axis, Rect, Span, UNCHANGED, overlap_rows, runs, shifted};

const MAX_COLUMNS: usize = 320;

#[derive(Debug)]
pub(super) struct Samples {
    pub width: usize,
    pub height: usize,
    pub columns: Vec<usize>,
    values: Vec<f32>,
    pub ignored: Span,
}

impl Samples {
    pub fn new(image: &RgbaImage, axis: Axis, pointer: Option<Rect>) -> Self {
        let (width, height) = match axis {
            Axis::Vertical => (image.width() as usize, image.height() as usize),
            Axis::Horizontal => (image.height() as usize, image.width() as usize),
        };
        let n = width.min(MAX_COLUMNS);
        let columns: Vec<_> = (0..n).map(|i| (2 * i + 1) * width / (2 * n)).collect();
        let bytes = image.as_raw();
        let (step, offset) = match axis {
            Axis::Vertical => (1, width),
            Axis::Horizontal => (height, 1),
        };
        let mut values = Vec::with_capacity(height * n);
        for y in 0..height {
            for &x in &columns {
                let i = (y * offset + x * step) * 4;
                values.push(
                    0.299 * bytes[i] as f32
                        + 0.587 * bytes[i + 1] as f32
                        + 0.114 * bytes[i + 2] as f32,
                );
            }
        }
        // A hovered row on a process list lights up across all columns.
        let ignored = pointer
            .filter(|p| axis == Axis::Vertical && p.rows().len() * 4 <= height)
            .map_or(0..0, Rect::rows);
        Self {
            width,
            height,
            columns,
            values,
            ignored,
        }
    }

    pub fn value(&self, y: usize, x: usize) -> f32 {
        self.values[y * self.columns.len() + x]
    }
    pub fn skips(&self, row: usize) -> bool {
        self.ignored.contains(&row)
    }

    pub fn change(&self, prev: &Self, rows: Span) -> Vec<f32> {
        let n = self.columns.len();
        let mut change = vec![0.0; n];
        let mut count = 0;
        for y in rows.step_by(2) {
            if self.skips(y) || prev.skips(y) {
                continue;
            }
            let i = y * n;
            for (j, delta) in change.iter_mut().enumerate() {
                *delta += (self.values[i + j] - prev.values[i + j]).abs();
            }
            count += 1;
        }
        for v in &mut change {
            *v /= count.max(1) as f32;
        }
        change
    }
}

/// Try spanning separate text columns first, then fall back to the most
/// active run if a sidebar moved at a different rate.
pub(super) fn bands(change: &[f32]) -> Vec<Span> {
    let gap = 2.max(change.len() * 6 / 100);
    let mut groups: Vec<Span> = vec![];
    for run in runs(change.iter().map(|&v| v > UNCHANGED)) {
        if let Some(last) = groups.last_mut()
            && run.start - last.end <= gap
        {
            last.end = run.end;
        } else {
            groups.push(run);
        }
    }
    let edge = 1.max(change.len() * 3 / 100);
    let mut result = vec![];
    let mut large = groups
        .iter()
        .filter(|g| g.len() >= edge.max(change.len() / 10));
    if let Some(first) = large.next()
        && let Some(last) = large.next_back()
    {
        result.push(first.start..last.end);
    }
    let busiest = groups
        .iter()
        .filter(|r| groups.len() == 1 || r.end != change.len() || r.len() > edge)
        .max_by_key(|r| {
            (
                change[(*r).clone()]
                    .iter()
                    .filter(|&&v| v > UNCHANGED)
                    .count(),
                std::cmp::Reverse(r.start),
            )
        });
    if let Some(run) = busiest
        && result.first() != Some(run)
    {
        result.push(run.clone());
    }
    result
}

#[derive(Debug)]
pub(super) struct Features {
    pub w: usize,
    pub h: usize,
    data: Vec<f32>,
    detail: Vec<f32>,
    ignored: Span,
}

impl Features {
    fn new(w: usize, data: Vec<f32>, ignored: Span) -> Self {
        let detail: Vec<f32> = data
            .chunks_exact(w)
            .map(|row| row.iter().map(|v| v.abs()).sum())
            .collect();
        Self {
            w,
            h: detail.len(),
            data,
            detail,
            ignored,
        }
    }
    fn centered(s: &Samples, band: &Span) -> Self {
        let w = band.len();
        let mut data = Vec::with_capacity(w * s.height);
        for row in s.values.chunks_exact(s.columns.len()) {
            let values = &row[band.clone()];
            let mut histogram = [0u16; 256];
            for &x in values {
                histogram[x as u8 as usize] += 1;
            }
            let mut need = w.div_ceil(2) as i32;
            let median = histogram
                .iter()
                .position(|&n| {
                    need -= n as i32;
                    need <= 0
                })
                .unwrap_or(0) as f32;
            data.extend(values.iter().map(|v| *v - median));
        }
        Self::new(w, data, s.ignored.clone())
    }
    fn select(&self, kept: &[usize]) -> Self {
        let data = self
            .data
            .chunks_exact(self.w)
            .flat_map(|row| kept.iter().map(move |&i| row[i]))
            .collect();
        Self::new(kept.len(), data, self.ignored.clone())
    }
    fn reduce(&self, phase: usize) -> Self {
        let step = 1.max(self.w / 96);
        let w = self.w.div_ceil(step);
        let h = (self.h - 2) / 4;
        let mut data = Vec::with_capacity(h * w);
        for i in 0..h {
            let y = 4 * i + phase;
            for x in (0..self.w).step_by(step) {
                let total =
                    self.get(y, x) + self.get(y + 1, x) + self.get(y + 2, x) + self.get(y + 3, x);
                data.push(total * 0.25);
            }
        }
        let ignored = if self.ignored.is_empty() {
            0..0
        } else {
            self.ignored.start.saturating_sub(phase) / 4
                ..self.ignored.end.saturating_sub(phase).div_ceil(4)
        };
        Self::new(w, data, ignored)
    }
    pub fn get(&self, row: usize, col: usize) -> f32 {
        self.data[row * self.w + col]
    }
    pub fn row(&self, row: usize) -> &[f32] {
        &self.data[row * self.w..(row + 1) * self.w]
    }
    pub fn skips(&self, row: usize) -> bool {
        self.ignored.contains(&row)
    }
    pub fn texture(&self) -> f32 {
        let sum: f32 = self.data.iter().step_by(3).map(|v| v.abs()).sum();
        sum / self.data.len().div_ceil(3).max(1) as f32
    }
}

/// Original and shifted images sampled at exactly the same positions.
pub(super) struct Pair {
    pub prev: Features,
    pub cur: Features,
    pub kept: Vec<usize>,
    pub level: f32,
}

#[derive(Debug, Copy, Clone)]
pub(super) struct Score {
    pub shift: i32,
    pub cost: f32,
}

impl Pair {
    pub fn in_band(prev: &Samples, cur: &Samples, band: &Span) -> Self {
        let mut prev = Features::centered(prev, band);
        let mut cur = Features::centered(cur, band);
        let mut detail = vec![0.0; cur.w];
        for y in (0..cur.h).step_by(2) {
            for (x, d) in detail.iter_mut().enumerate() {
                *d += prev.get(y, x).abs() + cur.get(y, x).abs();
            }
        }
        let mut kept: Vec<_> = (0..cur.w).filter(|&x| detail[x] > cur.h as f32).collect();
        if kept.len() >= 8 && kept.len() < cur.w {
            cur = cur.select(&kept);
            prev = prev.select(&kept);
        } else {
            kept = (0..cur.w).collect();
        }
        let level = cur.texture();
        Self {
            prev,
            cur,
            kept,
            level,
        }
    }

    pub fn limits(&self) -> (i32, i32) {
        (-(self.cur.h as i32 / 2), (self.cur.h * 4 / 5) as i32)
    }

    /// For text with nearly repeating rows, use two staggered sets of
    /// four-pixel averages to avoid losing a half-block shift.
    pub fn coarse(&self) -> Vec<i32> {
        if self.cur.h < 18 {
            return vec![0];
        }
        let (min, max) = self.limits();
        let shifts: Vec<_> = (min / 4..=max / 4).collect();
        let b = self.cur.reduce(0);
        let mut entries = vec![];
        for phase in [0, 2] {
            let a = self.prev.reduce(phase);
            for mut score in scores(&a, &b, &shifts, self.level, 4) {
                score.shift = score.shift * 4 + phase as i32;
                if (min..=max).contains(&score.shift) {
                    entries.push(score);
                }
            }
        }
        entries.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        let mut picks: Vec<i32> = Vec::with_capacity(5);
        for Score { shift, .. } in entries {
            if picks.iter().all(|s| s.abs_diff(shift) > 12) {
                picks.push(shift);
            }
            if picks.len() == 4 {
                break;
            }
        }
        if !picks.contains(&0) {
            picks.push(0);
        }
        picks
    }

    pub fn refine(&self) -> Vec<Score> {
        let (min, max) = self.limits();
        let mut shifts = vec![];
        for center in self.coarse() {
            shifts.extend((center - 6).max(min)..=(center + 6).min(max));
        }
        scores(&self.prev, &self.cur, &shifts, self.level, 1)
    }

    pub fn cost(&self, shift: i32) -> Option<f32> {
        Workspace::default().body_cost(&self.prev, &self.cur, shift, self.level, 1)
    }

    // A weak average fit on a heavily textured image is not sufficient.
    // Some part of the overlap must actually line up. This prevents a
    // different page with a similar high-frequency pattern from being added.
    pub fn supported(&self, shift: i32) -> bool {
        let mut matches = 0;
        let mut count = 0;
        for y in overlap_rows(self.cur.h, shift).step_by(2) {
            let old = shifted(y, shift);
            if self.cur.skips(y) || self.prev.skips(old) {
                continue;
            }
            for (a, b) in self.cur.row(y).iter().zip(self.prev.row(old)).step_by(2) {
                matches += usize::from((a - b).abs() <= 3.0);
                count += 1;
            }
        }
        count > 0 && matches * 5 >= count
    }

    /// A repeated row can fit the matched body yet cut off the unique last
    /// rows of a list. Recheck all tied shifts on their common overlap.
    pub fn fits_more(
        &self,
        chosen: Score,
        mut tied: Vec<Score>,
        pinned: usize,
        moving: bool,
    ) -> Option<Score> {
        tied.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        let mut candidates = vec![chosen];
        for score in tied {
            if candidates.iter().all(|s| s.shift.abs_diff(score.shift) > 3) {
                candidates.push(score);
            }
        }
        if candidates.len() < 2 {
            return None;
        }
        let h = self.cur.h;
        let mut rows = 0..h;
        for score in &candidates {
            rows.start = rows.start.max((-score.shift).max(0) as usize);
            rows.end = rows
                .end
                .min((h.saturating_sub(pinned)).saturating_add_signed(-score.shift as isize));
        }
        if rows.len() < 16.max(h / 6) {
            return None;
        }
        let threshold = (0.15 * self.level).max(2.0 * UNCHANGED) * self.cur.w as f32;
        let mut misses = vec![0; candidates.len()];
        let mut matched = vec![false; candidates.len()];
        let mut total = 0;
        for y in rows {
            if self.cur.skips(y)
                || candidates
                    .iter()
                    .any(|s| self.prev.skips(shifted(y, s.shift)))
            {
                continue;
            }
            let current = self.cur.row(y);
            if moving && !self.prev.skips(y) && sad(current, self.prev.row(y)) <= threshold {
                continue;
            }
            for (fits, candidate) in matched.iter_mut().zip(&candidates) {
                *fits = sad(current, self.prev.row(shifted(y, candidate.shift))) <= threshold;
            }
            if matched.iter().any(|&fits| fits) {
                total += 1;
                for (miss, &fits) in misses.iter_mut().zip(&matched) {
                    *miss += i32::from(!fits);
                }
            }
        }
        let (best, &cost) = misses.iter().enumerate().min_by_key(|&(_, cost)| cost)?;
        (best != 0 && misses[0] - cost >= 8.max(total / 20)).then_some(candidates[best])
    }
}

// Accumulate in independent lanes to allow auto-vectorization of the hot loop.
pub(super) fn sad(a: &[f32], b: &[f32]) -> f32 {
    let (a, tail_a) = a.as_chunks::<8>();
    let (b, tail_b) = b.as_chunks::<8>();
    let mut sum = [0.0f32; 8];
    for (u, v) in a.iter().zip(b) {
        for k in 0..8 {
            sum[k] += (u[k] - v[k]).abs();
        }
    }
    sum.iter().sum::<f32>()
        + tail_a
            .iter()
            .zip(tail_b)
            .map(|(u, v)| (u - v).abs())
            .sum::<f32>()
}

pub(super) fn threshold(values: &mut [f32], level: f32) -> f32 {
    let i = values.len() / 2;
    let (_, median, _) = values.select_nth_unstable_by(i, f32::total_cmp);
    (0.08 * level).max(*median * 3.0)
}

pub(super) fn edge_band(rows: &[f32], threshold: f32, bridge: usize, from_end: bool) -> usize {
    let mut skip = 0;
    for i in 0..rows.len() * 35 / 100 {
        if rows[if from_end { rows.len() - 1 - i } else { i }] > threshold {
            skip = i + 1;
        } else if i >= skip + bridge {
            break;
        }
    }
    skip
}

#[derive(Default)]
struct Workspace {
    costs: Vec<f32>,
    detail: Vec<f32>,
    sorted: Vec<f32>,
}

impl Workspace {
    fn body_cost(
        &mut self,
        prev: &Features,
        cur: &Features,
        shift: i32,
        level: f32,
        scale: usize,
    ) -> Option<f32> {
        let rows = overlap_rows(cur.h, shift);
        if rows.len() < 4.max(cur.h / 5) {
            return None;
        }
        self.costs.clear();
        self.detail.clear();
        let w = cur.w as f32;
        for y in rows {
            let old = shifted(y, shift);
            if cur.skips(y) || prev.skips(old) {
                continue;
            }
            self.costs.push(sad(cur.row(y), prev.row(old)) / w);
            self.detail
                .push((cur.detail[y] + prev.detail[old]) / (2.0 * w));
        }
        let count = self.costs.len();
        if count < 4 {
            return None;
        }
        self.sorted.clone_from(&self.costs);
        let threshold = threshold(&mut self.sorted, level);
        let bridge = 2.max(40 / scale);
        let top = edge_band(&self.costs, threshold, bridge, false);
        let end = count - edge_band(&self.costs, threshold, bridge, true);
        let n = end - top;
        if n < 4.max(count / 3) {
            return None;
        }
        if self.detail[top..end].iter().sum::<f32>() / (n as f32) < 0.35 * level {
            return None;
        }
        Some(self.costs[top..end].iter().sum::<f32>() / n as f32)
    }
}

fn scores(prev: &Features, cur: &Features, shifts: &[i32], level: f32, scale: usize) -> Vec<Score> {
    let score = |work: &mut Workspace, &shift: &i32| {
        work.body_cost(prev, cur, shift, level, scale)
            .map(|cost| Score { shift, cost })
    };
    if cur.w * cur.h * shifts.len() >= 12_000_000 {
        shifts
            .par_iter()
            .with_min_len(4)
            .map_init(Workspace::default, score)
            .flatten()
            .collect()
    } else {
        let mut workspace = Workspace::default();
        shifts
            .iter()
            .filter_map(|s| score(&mut workspace, s))
            .collect()
    }
}
