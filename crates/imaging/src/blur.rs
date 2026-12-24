use rayon::prelude::*;

/// Blur premultiplied RGBA with the three box widths used for censors.
pub fn gaussian_blur_rgba(bytes: &mut [u8], width: usize, sigma: f64) {
    let mut small = (4.0 * sigma * sigma + 1.0).sqrt().floor() as i64;
    small -= i64::from(small % 2 == 0);
    let s = small as f64;
    let small_passes = ((12.0 * sigma * sigma - 3.0 * s * s - 12.0 * s - 9.0) / (-4.0 * s - 4.0))
        .round_ties_even() as i64;
    let radii = std::array::from_fn(|pass| {
        let kernel = if (pass as i64) < small_passes {
            small
        } else {
            small + 2
        };
        ((kernel - 1) / 2).max(0) as usize
    });
    box_blur_rgba(bytes, width, radii);
}

pub(crate) fn box_blur_rgba(bytes: &mut [u8], width: usize, radii: [usize; 3]) {
    if bytes.is_empty() || radii == [0; 3] {
        return;
    }
    let (pixels, rest) = bytes.as_chunks_mut::<4>();
    assert!(width != 0 && rest.is_empty() && pixels.len().is_multiple_of(width));
    let height = pixels.len() / width;
    let mut rows = vec![[0; 4]; pixels.len()];
    for radius in radii.into_iter().filter(|&r| r != 0) {
        box_rows(pixels, &mut rows, width, radius);
        box_columns(
            rows.as_flattened(),
            pixels.as_flattened_mut(),
            4 * width,
            height,
            radius,
        );
    }
}

fn box_rows(src: &[[u8; 4]], dst: &mut [[u8; 4]], w: usize, radius: usize) {
    let reciprocal = 1.0 / (2 * radius + 1) as f64;
    dst.par_chunks_exact_mut(w)
        .zip(src.par_chunks_exact(w))
        .with_min_len(8)
        .for_each(|(out, row)| {
            let first = row[0];
            let last = row[w - 1];
            let mut sum = first.map(|c| u32::from(c) * (radius as u32 + 1));
            let count = radius.min(w - 1);
            for p in &row[1..1 + count] {
                for c in 0..4 {
                    sum[c] += u32::from(p[c]);
                }
            }
            for c in 0..4 {
                sum[c] += u32::from(last[c]) * (radius - count) as u32;
            }
            for (x, p) in out.iter_mut().enumerate() {
                let left = row[x.saturating_sub(radius)];
                let right = row[(x + radius + 1).min(w - 1)];
                for c in 0..4 {
                    p[c] = rounded(sum[c], reciprocal);
                    sum[c] += u32::from(right[c]);
                    sum[c] -= u32::from(left[c]);
                }
            }
        });
}

fn box_columns(src: &[u8], dst: &mut [u8], stride: usize, height: usize, radius: usize) {
    const BAND_ROWS: usize = 192;
    let reciprocal = 1.0 / (2 * radius + 1) as f64;
    let row = |y: usize| &src[y * stride..(y + 1) * stride];
    // Each band can filter whole contiguous rows using its own sliding sums.
    dst.par_chunks_mut(stride * BAND_ROWS)
        .enumerate()
        .for_each(|(i, band)| {
            let top = i * BAND_ROWS;
            let first = top.saturating_sub(radius);
            let last = (top + radius).min(height - 1);
            let before = radius.saturating_sub(top) as u32;
            let after = (top + radius).saturating_sub(height - 1) as u32;
            let mut sums: Vec<_> = row(first)
                .iter()
                .zip(row(last))
                .map(|(&a, &b)| u32::from(a) * before + u32::from(b) * after)
                .collect();
            for y in first..=last {
                for (sum, &value) in sums.iter_mut().zip(row(y)) {
                    *sum += u32::from(value);
                }
            }
            for (y, out) in (top..).zip(band.chunks_exact_mut(stride)) {
                let above = row(y.saturating_sub(radius));
                let below = row((y + radius + 1).min(height - 1));
                for (((sum, pixel), &a), &b) in sums.iter_mut().zip(out).zip(above).zip(below) {
                    *pixel = rounded(*sum, reciprocal);
                    *sum += u32::from(b);
                    *sum -= u32::from(a);
                }
            }
        });
}

#[inline]
fn rounded(sum: u32, reciprocal: f64) -> u8 {
    // An odd diameter keeps the exact quotient away from half-integers.
    (f64::from(sum) * reciprocal + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_matches_clamped_integer_filter_across_bands() {
        for (w, h, radius) in [(1, 39, 20), (37, 1, 3), (51, 67, 5), (34, 401, 40)] {
            let mut image: Vec<[u8; 4]> = (0..w * h)
                .map(|i| std::array::from_fn(|c| (i * (27 + 31 * c) + i / 7) as u8))
                .collect();
            let pass = |input: &[[u8; 4]], horizontal: bool| {
                let diameter = 2 * radius + 1;
                (0..w * h)
                    .map(|i| {
                        let (x, y) = (i % w, i / w);
                        let (at, extent) = if horizontal { (x, w) } else { (y, h) };
                        std::array::from_fn(|c| {
                            let sum = (0..diameter)
                                .map(|j| {
                                    let sample = (at + j).saturating_sub(radius).min(extent - 1);
                                    let i = if horizontal {
                                        y * w + sample
                                    } else {
                                        sample * w + x
                                    };
                                    usize::from(input[i][c])
                                })
                                .sum::<usize>();
                            ((sum + radius) / diameter) as u8
                        })
                    })
                    .collect::<Vec<_>>()
            };
            let expected = pass(&pass(&image, true), false);
            box_blur_rgba(image.as_flattened_mut(), w, [radius, 0, 0]);
            assert_eq!(image, expected);
        }
    }
}
