//! Differentiate fixed window chrome from repeated text by checking both
//! where a pixel was and where a genuine scroll would have taken it.
use super::{Span, UNCHANGED, features::Samples, overlap_rows, runs, shifted};

pub(super) fn fixed_sides(
    prev: &Samples,
    cur: &Samples,
    band: &Span,
    shift: i32,
    rows: Span,
) -> Vec<Span> {
    let n = cur.columns.len();
    let change = cur.change(prev, rows.clone());
    let overlap = overlap_rows(cur.height, shift);
    let compare = overlap.start.max(rows.start)..overlap.end.min(rows.end);
    let fixed = |column: usize| {
        let mut low = 255.0f32;
        let mut high = 0.0f32;
        for y in rows.clone().step_by(2) {
            if cur.skips(y) {
                continue;
            }
            let v = cur.value(y, column);
            low = low.min(v);
            high = high.max(v);
        }
        if high - low < 8.0 {
            return false;
        }
        let delta = change[column];
        if shift == 0 || compare.len() < 8 {
            return delta <= UNCHANGED;
        }
        let mut at_shift = 0.0;
        let mut count = 0;
        for y in compare.clone().step_by(2) {
            let old = shifted(y, shift);
            if cur.skips(y) || prev.skips(old) {
                continue;
            }
            at_shift += (cur.value(y, column) - prev.value(old, column)).abs();
            count += 1;
        }
        if count == 0 {
            return delta <= UNCHANGED;
        }
        at_shift /= count as f32;
        (at_shift > 1.0f32.max(delta * 0.3) && at_shift > delta + 0.5)
            || (delta > UNCHANGED && at_shift > 2.0f32.max(delta * 0.3))
    };
    let step = cur.width as f64 / n as f64;
    let extends = |column: usize, beyond_first: bool| {
        if column >= n || change[column] > UNCHANGED {
            return false;
        }
        let top = rows
            .end
            .saturating_sub(shift.max(0) as usize + 8)
            .max(rows.start);
        !beyond_first
            || (top..rows.end).all(|y| (cur.value(y, column) - prev.value(y, column)).abs() <= 24.0)
    };
    let mut sides = vec![];
    for (cols, left) in [(0..band.start, true), (band.end..n, false)] {
        let low_limit = (cols.start as f64 * step) as usize;
        let high_limit = (cols.end as f64 * step).ceil() as usize;
        for run in runs(cols.clone().map(fixed)) {
            let start = cols.start + run.start;
            let end = cols.start + run.end;
            let (mut lo, mut hi) = (start, end);
            if left {
                lo = lo.saturating_sub(1);
                while hi < end + 6 && extends(hi, hi > end) {
                    hi += 1;
                }
            } else {
                hi += 1;
                while lo > start.saturating_sub(6) && extends(lo - 1, lo < start) {
                    lo -= 1;
                }
            }
            let lo = low_limit.max((lo as f64 * step) as usize);
            let hi = high_limit
                .min((hi as f64 * step).ceil() as usize)
                .min(cur.width);
            if hi > lo {
                sides.push(lo..hi);
            }
        }
    }
    sides
}

pub(super) fn bottom(prev: &Samples, cur: &Samples, band: &Span, shift: usize) -> usize {
    let h = cur.height;
    let cap = h * 65 / 100;
    let min_run = 4.max(band.len() * 5 / 100);
    let gap = 48.max(h / 12);
    let same = |y: usize, x: usize| (cur.value(y, x) - prev.value(y, x)).abs() < UNCHANGED;
    let top = (h / 3).max(1);
    let moving: Vec<bool> = cur
        .change(prev, 0..top)
        .into_iter()
        .map(|d| d > UNCHANGED)
        .collect();
    let stayed = |y: usize, x: usize, v: f32, threshold: f32| {
        if y + shift < h {
            (v - prev.value(y + shift, x)).abs() > threshold
        } else {
            y < shift || (v - cur.value(y - shift, x)).abs() > threshold
        }
    };

    // A plain border or the pixels outside a selected window have no
    // texture. Require a nearly full-width stationary row in this case.
    let mut edge = 0;
    for y in (h - cap..h).rev() {
        let (mut still, mut pinned, mut faint) = (0, 0, 0);
        let (mut low, mut high) = (255.0f32, 0.0f32);
        for x in band.clone() {
            let value = cur.value(y, x);
            low = low.min(value);
            high = high.max(value);
            if !same(y, x) {
                continue;
            }
            still += 1;
            if stayed(y, x, value, 4.0) {
                pinned += 1;
            }
            if stayed(y, x, value, UNCHANGED) {
                faint += 1;
            }
        }
        let differs = if high - low <= 8.0 { faint } else { pinned };
        if still * 20 < band.len() * 19 || differs * 4 < band.len() * 3 {
            break;
        }
        edge += 1;
    }
    let edge = if edge > 0 { edge + 4 } else { 0 };

    // Track a common horizontal section of a floating widget all the way up
    // through any blank padding. Isolated marks in monospaced text do not count.
    let mut region: Option<Span> = None;
    let mut hits = 0;
    let mut depth = 0;
    for offset in 0..cap {
        let y = h - 1 - offset;
        let (mut low, mut high) = (255.0f32, 0.0f32);
        let mut start = band.start;
        let mut evidence = 0;
        let mut x = start;
        while x < band.end {
            if !moving[x] || !same(y, x) {
                x += 1;
                start = x;
                low = 255.0;
                high = 0.0;
                evidence = 0;
                continue;
            }
            let value = cur.value(y, x);
            low = low.min(value);
            high = high.max(value);
            if stayed(y, x, value, 4.0) {
                evidence += 1;
            }
            x += 1;
            if x - start < min_run || high - low <= 24.0 || evidence < 2.max(min_run / 4) {
                continue;
            }
            while x < band.end && same(y, x) {
                x += 1;
            }
            let mut stretch = start..x;
            if let Some(below) = &region {
                let shared = start.max(below.start)..x.min(below.end);
                if shared.len() >= min_run
                    && (y + 1..h - depth).all(|r| shared.clone().all(|c| same(r, c)))
                {
                    stretch = shared;
                } else if hits < 3 {
                    hits = 0;
                } else {
                    x += 1;
                    start = x;
                    low = 255.0;
                    high = 0.0;
                    evidence = 0;
                    continue;
                }
            }
            depth = offset + 1;
            hits += 1;
            region = Some(stretch);
            break;
        }
        if offset.saturating_sub(depth.saturating_sub(1)) > gap {
            break;
        }
    }
    if let Some(cols) = region
        && hits >= 3
    {
        let limit = cap.min(depth + 48.max(h / 8));
        while depth < limit && cols.clone().all(|x| same(h - 1 - depth, x)) {
            depth += 1;
        }
        return edge.max(cap.min(depth + 4));
    }
    edge
}
