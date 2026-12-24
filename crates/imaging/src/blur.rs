use rayon::prelude::*;

/// Blur premultiplied RGBA with three box blurs that together come close to a Gaussian.
pub fn gaussian_blur_rgba(bytes: &mut [u8], width: usize, sigma: f64) {
    let variance = sigma * sigma;
    let mut small = (4.0 * variance + 1.0).sqrt() as usize;
    small -= usize::from(small.is_multiple_of(2));
    let s = small as f64;
    let small_passes = 0.75 * (s + 3.0) - 3.0 * variance / (s + 1.0);
    let small_passes = small_passes.round_ties_even() as usize;
    let radii = std::array::from_fn(|pass| small / 2 + usize::from(pass >= small_passes));
    box_blur_rgba(bytes, width, radii);
}

/// Averages with up to `radius` neighbors on every side, once per radius.
pub(crate) fn box_blur_rgba(bytes: &mut [u8], width: usize, radii: [usize; 3]) {
    const BAND: usize = 192;
    let stride = 4 * width;
    let mut rows = vec![0; bytes.len()];
    for radius in radii.into_iter().filter(|&r| r != 0) {
        rows.par_chunks_exact_mut(stride)
            .zip(bytes.par_chunks_exact(stride))
            .with_min_len(8)
            .for_each(|(out, row)| average(row, 4, radius, 0, out));
        bytes
            .par_chunks_mut(BAND * stride)
            .enumerate()
            .for_each(|(i, band)| average(&rows, stride, radius, i * BAND, band));
    }
}

/// Averages items with their neighbors up to `radius` away, where an item is a pixel of a row or a
/// row of an image, `size` bytes long. `out` gets the averages from item `start` on.
#[inline(always)]
fn average(items: &[u8], size: usize, radius: usize, start: usize, out: &mut [u8]) {
    let last = items.len() / size - 1;
    let item = |i: usize| &items[i.min(last) * size..][..size];
    let reciprocal = 1.0 / (2 * radius + 1) as f64;
    let mut sums = vec![0_u32; size];
    for i in start..=start + 2 * radius {
        for (sum, &value) in sums.iter_mut().zip(item(i.saturating_sub(radius))) {
            *sum += u32::from(value);
        }
    }
    for (i, out) in (start..).zip(out.chunks_exact_mut(size)) {
        let (old, new) = (item(i.saturating_sub(radius)), item(i + radius + 1));
        for (((sum, out), &old), &new) in sums.iter_mut().zip(out).zip(old).zip(new) {
            // An odd number of items keeps the average away from halves.
            *out = (f64::from(*sum) * reciprocal + 0.5) as u8;
            *sum = *sum + u32::from(new) - u32::from(old);
        }
    }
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
