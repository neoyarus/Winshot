//! Estimate signed displacement between two samples of the same viewport.

use super::blocks::Blocks;
use super::features::{Pair, Samples, Score, bands};
use super::pinned;
use super::{BLOCK_ROWS, Rect, Span, overlap_rows, shifted};

#[derive(Debug, Default, Clone)]
pub(super) struct Registration {
    pub shift: i32,
    pub bottom: usize,
    pub fixed: Vec<Span>,
    pub divergent: Vec<Span>,
    pub dynamic: Vec<Rect>,
    pub following: Span,
    pub band: Span,
    pub residual: f32,
}

pub(super) fn register(
    prev: &Samples,
    cur: &Samples,
    hint: i32,
    pinned: usize,
    forward: bool,
) -> Option<Registration> {
    if prev.width != cur.width || prev.height != cur.height || cur.height < 4 || cur.width == 0 {
        return None;
    }
    if let Some(reg) = exact(prev, cur) {
        return Some(reg);
    }
    if cur.height < 16 {
        return None;
    }
    let change = cur.change(prev, 0..cur.height);
    let ranges = bands(&change);
    if ranges.is_empty() {
        return Some(Registration::default());
    }
    ranges
        .iter()
        .find_map(|band| in_band(prev, cur, band, hint, pinned, forward))
}

// Fast path for pages which translate exactly. It also covers flat scanlines
// without horizontal texture (e.g. plots) where row-centering removes all
// features. A unique overlap is required, so repeated lines still use the
// motion-aware search below.
fn exact(prev: &Samples, cur: &Samples) -> Option<Registration> {
    // Check every sampled pixel, including cursor bounds. A cursor that
    // didn't cause a hover effect needn't disable exact registration.
    // A real highlight falls through to the masked feature matcher.
    let h = cur.height;
    let n = cur.columns.len();
    let rows_equal = |a: usize, b: usize| (0..n).all(|x| prev.value(a, x) == cur.value(b, x));
    if (0..h).all(|y| rows_equal(y, y)) {
        return Some(Registration::default());
    }
    let mut best = None;
    let mut budget = 12 * h;
    for shift in -(h as i32 / 2)..=(h * 4 / 5) as i32 {
        let rows = overlap_rows(h, shift);
        if shift == 0 || rows.len() < 4.max(h / 5) {
            continue;
        }
        if !(0..5).all(|k| {
            let y = rows.start + rows.len() * (2 * k + 1) / 10;
            let x = n * (2 * k + 1) / 10;
            prev.value(shifted(y, shift), x) == cur.value(y, x)
        }) {
            continue;
        }
        let mut exact = true;
        let mut moving = 0;
        for y in rows.clone() {
            budget = budget.checked_sub(1)?;
            if !rows_equal(shifted(y, shift), y) {
                exact = false;
                break;
            }
            if !rows_equal(y, y) {
                moving += 1;
            }
        }
        if !exact || moving * 8 < rows.len() {
            continue;
        }
        if best.is_some() {
            return None;
        }
        best = Some(Registration {
            shift,
            following: rows,
            band: 0..cur.width,
            ..Default::default()
        });
    }
    best
}

fn cheapest(scores: &[Score]) -> Option<Score> {
    scores
        .iter()
        .copied()
        .min_by(|a, b| a.cost.total_cmp(&b.cost))
}

fn period(scores: &[Score], limit: f32) -> Option<i32> {
    let mut entries: Vec<_> = scores.iter().copied().filter(|s| s.cost <= limit).collect();
    entries.sort_by_key(|s| s.shift);
    let mut unique: Vec<Score> = vec![];
    for score in entries {
        if let Some(last) = unique.last_mut()
            && score.shift - last.shift <= 3
        {
            if score.cost < last.cost {
                *last = score;
            }
        } else {
            unique.push(score);
        }
    }
    let gaps = unique.windows(2).map(|s| s[1].shift - s[0].shift);
    let period = gaps.clone().min()?;
    (period >= 8
        && gaps.into_iter().all(|gap| {
            let multiple = (gap as f64 / period as f64).round_ties_even() as i32;
            (gap - multiple * period).abs() <= 3
        }))
    .then_some(period)
}

fn in_band(
    prev: &Samples,
    cur: &Samples,
    band: &Span,
    hint: i32,
    pinned: usize,
    forward: bool,
) -> Option<Registration> {
    let pair = Pair::in_band(prev, cur, band);
    let level = pair.level;
    if level < 0.3 {
        return None;
    }
    let (min, max) = pair.limits();
    let h = cur.height;
    let mut scores = pair.refine();
    let mut best = cheapest(&scores)?;
    let mut centers = vec![best.shift];
    let mut ordered = scores.clone();
    ordered.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    for score in ordered {
        if centers.iter().all(|s| s.abs_diff(score.shift) > 3) {
            centers.push(score.shift);
        }
        if centers.len() == 5 {
            break;
        }
    }
    if !centers.contains(&0) {
        centers.push(0);
    }
    if (min..=max).contains(&hint) && centers.iter().all(|s| s.abs_diff(hint) > 3) {
        centers.push(hint);
    }

    let grid = Blocks::new(&pair, &centers);
    let mut masked: Vec<Score> = vec![];
    for center in centers {
        for shift in min.max(center - 2)..=max.min(center + 2) {
            if !masked.iter().any(|s| s.shift == shift)
                && let Some(cost) = grid.cost(shift)
            {
                masked.push(Score { shift, cost });
            }
        }
    }
    let masking = !masked.is_empty();
    if let Some(candidate) = cheapest(&masked) {
        best = candidate;
        scores = masked;
    }

    // Identical rows align at multiple shifts. Evaluate the equivalent shift
    // closest to the measured motion, even if the coarse search skipped it.
    let tolerance = |cost: f32| (0.02 * level).max(cost * 0.08);
    if let Some(step) = period(&scores, best.cost + tolerance(best.cost)) {
        let target = if hint > 0 || !forward {
            hint
        } else {
            best.shift.rem_euclid(step)
        };
        let delta = ((target as f64 - best.shift as f64) / step as f64).round_ties_even() as i64;
        let nearest = best.shift as i64 + delta * step as i64;
        for candidate in (nearest - 2).max(min as i64)..=(nearest + 2).min(max as i64) {
            let shift = candidate as i32;
            if scores.iter().any(|s| s.shift == shift) {
                continue;
            }
            let cost = if masking {
                grid.cost(shift)
            } else {
                pair.cost(shift)
            };
            if let Some(cost) = cost {
                scores.push(Score { shift, cost });
            }
        }
    }

    if hint > 0 {
        let plausible = hint.saturating_mul(2).saturating_add(h as i32 / 6);
        if best.shift > plausible || best.shift < -(h as i32) / 6 {
            let steady = scores
                .iter()
                .filter(|s| (0..=plausible).contains(&s.shift))
                .min_by(|a, b| a.cost.total_cmp(&b.cost));
            if let Some(&s) = steady
                && s.cost <= best.cost * 1.6 + 0.05 * level
            {
                best = s;
            } else if best.shift < 0 || best.cost > 0.25 * level {
                return None;
            }
        }
    }
    if best.cost > 0.45 * level {
        best = grid.narrow(best.shift)?;
    }
    if best.cost > 0.45 * level {
        return None;
    }
    let mut tied: Vec<_> = scores
        .iter()
        .copied()
        .filter(|s| s.cost <= best.cost + tolerance(best.cost) && s.shift.abs_diff(best.shift) > 3)
        .collect();
    tied.push(best);
    best = *tied
        .iter()
        .min_by_key(|s| (forward && s.shift < 0, s.shift.abs_diff(hint)))?;
    if hint > 0 && best.shift > 0 && tied.len() > 1 {
        tied.retain(|s| s.shift < best.shift && (!forward || s.shift > 0));
        if let Some(other) = pair.fits_more(best, tied, pinned, true) {
            best = other;
        }
    }
    if best.shift != 0 {
        if best.cost > 4.0 && !pair.supported(best.shift) {
            return None;
        }
        let still = scores
            .iter()
            .find(|s| s.shift == 0)
            .map(|s| s.cost)
            .or_else(|| pair.cost(0));
        if still.is_some_and(|cost| cost < best.cost + 0.1 * level) {
            return Some(Registration::default());
        }
        if hint == 0
            && pair
                .fits_more(
                    best,
                    vec![Score {
                        shift: 0,
                        cost: still.unwrap_or(f32::MAX),
                    }],
                    pinned,
                    false,
                )
                .is_some()
        {
            return Some(Registration::default());
        }
    }
    let shift = best.shift;
    let mut reg = Registration {
        shift,
        residual: best.cost / level,
        ..Default::default()
    };
    if shift <= 0 {
        return Some(reg);
    }
    reg.bottom = pinned::bottom(prev, cur, band, shift as usize);
    let layout = grid.layout(shift);
    let lower = h - (h * 65 / 100).min(reg.bottom.max(pinned));
    let upper = (layout.edges.top * BLOCK_ROWS).min(lower / 2);
    reg.fixed = pinned::fixed_sides(prev, cur, band, shift, upper..lower);
    let step = cur.width as f64 / cur.columns.len() as f64;
    let left = (band.start as f64 * step) as usize;
    let right = ((band.end as f64 * step).ceil() as usize).min(cur.width);
    reg.band = left..right;
    let overlap = h - shift as usize;
    let top = overlap.min(layout.edges.top * BLOCK_ROWS);
    let end = overlap
        .div_ceil(BLOCK_ROWS)
        .saturating_sub(layout.edges.bottom)
        * BLOCK_ROWS;
    reg.following = top..top.max(end.min(overlap));
    let pixel = |i: usize| cur.columns[band.start + pair.kept[i]];
    reg.divergent = grid.sides(
        shift,
        &layout,
        reg.following.clone(),
        &reg.band,
        step,
        pixel,
    );
    reg.fixed.extend(reg.divergent.iter().cloned());
    reg.dynamic = grid.dynamic(shift as usize, &layout, step, pixel);
    Some(reg)
}
