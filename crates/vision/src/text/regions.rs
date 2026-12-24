use crate::{
    Rect,
    geometry::rectangular_tiles,
    inference::{GPU_LARGE, Model, bgr_tile, gpu_size, run, with_model},
};
use anyhow::{Result, ensure};
use image::RgbaImage;

pub(crate) fn detect(image: &RgbaImage) -> Result<Vec<Rect>> {
    with_model(Model::Text, |session, gpu| {
        let mut boxes = Vec::new();
        let mut count = 0;
        let size = if gpu { GPU_LARGE } else { (1920, 1920) };
        for tile in rectangular_tiles(image.width(), image.height(), size, 96) {
            count += 1;
            let (width, height) = if gpu {
                gpu_size(tile.width, tile.height)
            } else {
                (
                    tile.width.next_multiple_of(32),
                    tile.height.next_multiple_of(32),
                )
            };
            let (width, height) = (width as usize, height as usize);
            let data = bgr_tile(image, tile, (width, height), [127.5; 3], 1. / 127.5);
            let output = run(session, data, 1, width, height)?;
            let (_, values) = output[0].try_extract_tensor::<f32>()?;
            ensure!(values.len() >= width * height, "The text map is too small.");
            for mut area in regions(values, width, tile.width as usize, tile.height as usize) {
                area.x += tile.x;
                area.y += tile.y;
                boxes.push(area);
            }
        }
        Ok(if count > 1 { join(boxes) } else { boxes })
    })
}

/// DBNet post-processing for upright text. Dilate one pixel to the right
/// and down, find 8-connected components, then expand around the letters.
fn regions(values: &[f32], stride: usize, width: usize, height: usize) -> Vec<Rect> {
    let mut on = vec![false; width * height];
    for y in 0..height {
        for x in 0..width {
            if values[y * stride + x] > 0.3 {
                let i = y * width + x;
                on[i] = true;
                if x + 1 < width {
                    on[i + 1] = true;
                }
                if y + 1 < height {
                    on[i + width] = true;
                    if x + 1 < width {
                        on[i + width + 1] = true;
                    }
                }
            }
        }
    }
    let mut result = Vec::new();
    let mut pending = Vec::new();
    for first in 0..on.len() {
        if !std::mem::take(&mut on[first]) {
            continue;
        }
        pending.push(first);
        let mut min_x = width;
        let mut min_y = height;
        let (mut max_x, mut max_y) = (0, 0);
        let (mut sum, mut count) = (0.0_f64, 0);
        while let Some(i) = pending.pop() {
            let (x, y) = (i % width, i / width);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x + 1);
            max_y = max_y.max(y + 1);
            count += 1;
            sum += values[y * stride + x] as f64;
            for row in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for col in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let j = row * width + col;
                    if std::mem::take(&mut on[j]) {
                        pending.push(j);
                    }
                }
            }
        }
        let (w, h) = (max_x - min_x, max_y - min_y);
        if w.min(h) < 3 || !sum.is_finite() || sum / (count as f64) < 0.5 {
            continue;
        }
        let grow = ((w * h) as f32 * 1.6 / (2 * (w + h)) as f32).ceil() as u32;
        result.push(
            Rect::new(min_x as u32, min_y as u32, w as u32, h as u32)
                .pad(grow, (width as u32, height as u32)),
        );
    }
    result.sort_by_key(|rect| (rect.y, rect.x));
    result
}

fn join(mut areas: Vec<Rect>) -> Vec<Rect> {
    areas.sort_by_key(|area| area.y);
    let mut i = 0;
    while i < areas.len() {
        let mut j = i + 1;
        while j < areas.len() && areas[j].y < areas[i].bottom() {
            let (a, b) = (areas[i], areas[j]);
            let shared = a.intersect(b);
            if shared.width > 0 && shared.height * 2 >= a.height.min(b.height) {
                areas[i] = a.union(b);
                areas.remove(j);
                j = i + 1;
            } else {
                j += 1;
            }
        }
        i += 1;
    }
    areas
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(stride: usize, height: usize, blobs: &[(usize, usize, usize, usize, f32)]) -> Vec<f32> {
        let mut values = vec![0.0; stride * height];
        for &(x0, y0, w, h, probability) in blobs {
            for y in y0..y0 + h {
                values[y * stride + x0..y * stride + x0 + w].fill(probability);
            }
        }
        values
    }

    #[test]
    fn grow_confident_regions_and_ignore_faint_or_tiny_blobs() {
        let values = map(
            100,
            60,
            &[
                (20, 20, 40, 10, 0.9),
                (5, 5, 30, 8, 0.35),
                (60, 40, 1, 1, 0.99),
            ],
        );
        assert_eq!(regions(&values, 100, 100, 60), [Rect::new(13, 13, 55, 25)]);
        let values = map(100, 60, &[(10, 10, 10, 10, 0.9), (21, 21, 10, 10, 0.9)]);
        assert_eq!(regions(&values, 100, 100, 60).len(), 1);
    }

    #[test]
    fn padding_is_not_image_content() {
        let values = map(64, 32, &[(2, 2, 30, 6, 0.9), (45, 2, 15, 6, 0.9)]);
        let areas = regions(&values, 64, 40, 20);
        assert_eq!(areas.len(), 1);
        assert!(areas[0].right() <= 40 && areas[0].bottom() <= 20);
    }

    #[test]
    fn only_join_fragments_of_the_same_line() {
        let a = Rect::new(0, 100, 220, 20);
        let b = Rect::new(200, 101, 200, 20);
        let c = Rect::new(0, 117, 300, 20);
        assert_eq!(join(vec![c, b, a]), [a.union(b), c]);
    }
}
