use image::RgbaImage;
use rayon::prelude::*;

use crate::catalog::STYLES;

#[derive(Clone, Copy)]
pub(super) enum Style {
    // Top x, left y, center x/y, right y, bottom x and row-major colors.
    Mesh([u8; 6], [u32; 9]),
    Linear(i32, &'static [(u8, u32)]),
}

/// Return a square button swatch, with Winshot's picker orientation.
pub fn style_swatch(index: usize, size: u32) -> RgbaImage {
    let size = size.clamp(1, 2048);
    background(index, size, size, -90)
}

pub(super) fn background(index: usize, w: u32, h: u32, angle_offset: i32) -> RgbaImage {
    let mut target = RgbaImage::new(w, h);
    match STYLES[index % STYLES.len()] {
        Style::Mesh(positions, colors) => mesh(&mut target, positions, colors),
        Style::Linear(angle, stops) => linear(&mut target, (angle + angle_offset) as f32, stops),
    }
    target
}

fn channels(color: u32) -> [f32; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    [r as f32, g as f32, b as f32]
}

fn linear(image: &mut RgbaImage, degrees: f32, stops: &[(u8, u32)]) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let w = image.width() as f32;
    let h = image.height() as f32;
    let scale = 100.0 / w.hypot(h);
    let x_step = cos * scale;
    let y_step = -sin * scale;
    let colors: Vec<_> = stops
        .iter()
        .map(|&(t, color)| (t as f32, channels(color)))
        .collect();
    let stride = image.width() as usize * 4;
    image
        .as_mut()
        .par_chunks_exact_mut(stride)
        .with_min_len(16)
        .enumerate()
        .for_each(|(y, row)| {
            let t0 = 50.0 + x_step * (0.5 - 0.5 * w) + y_step * (y as f32 + 0.5 - 0.5 * h);
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let t = (t0 + x_step * x as f32).clamp(0.0, 100.0);
                let i = colors.partition_point(|&(stop, _)| stop < t).max(1);
                let (lo, start) = colors[i - 1];
                let (hi, end) = colors[i];
                let fraction = (t - lo) / (hi - lo);
                for k in 0..3 {
                    pixel[k] = (start[k] + (end[k] - start[k]) * fraction + 0.5) as u8;
                }
                pixel[3] = 255;
            }
        });
}

#[derive(Clone, Copy)]
struct Vertex {
    x: f32,
    y: f32,
    color: [f32; 3],
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn bilinear(values: [f32; 4], u: f32, v: f32) -> f32 {
    let [a, b, c, d] = values;
    lerp(lerp(a, b, u), lerp(c, d, u), v)
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

// Tessellate the same warped 3×3 grid as the original. Geometry is bilinear,
// color interpolation uses smoothstep before interpolation inside each triangle.
// Forward rasterization handles even the folded cells in "Plasma".
fn mesh(image: &mut RgbaImage, positions: [u8; 6], colors: [u32; 9]) {
    const STEPS: usize = 24;
    const N: usize = STEPS * 2 + 1;
    let (w, h) = (image.width() as f32, image.height() as f32);
    let [top, left, cx, cy, right, bottom] = positions.map(|v| v as f32 * 0.01);
    let xs = [0.0, top, 1.0, 0.0, cx, 1.0, 0.0, bottom, 1.0];
    let ys = [0.0, 0.0, 0.0, left, cy, right, 1.0, 1.0, 1.0];
    let palette = colors.map(channels);
    let mut grid = Vec::with_capacity(N * N);
    for y in 0..N {
        let iy = (y / STEPS).min(1);
        let v = (y - iy * STEPS) as f32 / STEPS as f32;
        for x in 0..N {
            let ix = (x / STEPS).min(1);
            let u = (x - ix * STEPS) as f32 / STEPS as f32;
            let i = iy * 3 + ix;
            let corners = [i, i + 1, i + 3, i + 4];
            grid.push(Vertex {
                x: w * bilinear(corners.map(|k| xs[k]), u, v),
                y: h * bilinear(corners.map(|k| ys[k]), u, v),
                color: std::array::from_fn(|c| {
                    bilinear(corners.map(|k| palette[k][c]), smooth(u), smooth(v)).round_ties_even()
                }),
            });
        }
    }
    for y in 0..N - 1 {
        for x in 0..N - 1 {
            let i = y * N + x;
            triangle(image, grid[i], grid[i + 1], grid[i + N]);
            triangle(image, grid[i + 1], grid[i + N + 1], grid[i + N]);
        }
    }
}

// Half-open intervals at pixel centers give adjacent triangles the same
// raster convention. Order edges top to bottom before interpolation so shared
// vertices don't disagree by one ULP on opposite sides of a seam.
fn triangle(image: &mut RgbaImage, mut a: Vertex, mut b: Vertex, mut c: Vertex) {
    if a.y > b.y {
        std::mem::swap(&mut a, &mut b);
    }
    if b.y > c.y {
        std::mem::swap(&mut b, &mut c);
    }
    if a.y > b.y {
        std::mem::swap(&mut a, &mut b);
    }
    let first = |n: f32| (n - 0.5).ceil() as usize;
    let stride = image.width() as usize * 4;
    let bottom = first(c.y).min(image.height() as usize);
    for y in first(a.y)..bottom {
        let center = y as f32 + 0.5;
        let at = |p: Vertex, q: Vertex| {
            let t = (center - p.y) / (q.y - p.y);
            let rgb: [f32; 3] = std::array::from_fn(|k| lerp(p.color[k], q.color[k], t));
            (lerp(p.x, q.x, t), rgb)
        };
        let mut l = at(a, c);
        let mut r = if center < b.y { at(a, b) } else { at(b, c) };
        if l.0 > r.0 {
            std::mem::swap(&mut l, &mut r);
        }
        let start = first(l.0);
        let end = first(r.0).min(image.width() as usize);
        if start >= end {
            continue;
        }
        let base = y * stride;
        let row = &mut image.as_mut()[base + 4 * start..base + 4 * end];
        let step = (r.0 - l.0).recip();
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let t = ((x + start) as f32 + 0.5 - l.0) * step;
            for (i, out) in pixel[..3].iter_mut().enumerate() {
                *out = (lerp(l.1[i], r.1[i], t) + 0.5) as u8;
            }
            pixel[3] = 255;
        }
    }
}
