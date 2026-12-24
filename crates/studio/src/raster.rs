//! Pixel buffers and the few drawing operations the renderer needs. Shapes are distance
//! functions, so every edge is antialiased at any size.

use crate::gradients::{LINES, MESHES};
use crate::media::Matrix;
use crate::model::{Rect, Rgba};
use rayon::prelude::*;

/// RGBA8 pixels with premultiplied alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

pub type Pixel = [f32; 4];

pub fn premultiplied(c: Rgba, opacity: f64) -> Pixel {
    let a = (c.a * opacity).clamp(0.0, 1.0) as f32;
    [
        c.r as f32 * a * 255.0,
        c.g as f32 * a * 255.0,
        c.b as f32 * a * 255.0,
        a * 255.0,
    ]
}

pub fn mix(a: Pixel, b: Pixel, w: f32) -> Pixel {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * w)
}

pub fn scaled(p: Pixel, by: f32) -> Pixel {
    p.map(|v| v * by)
}

/// `top` over `bottom`.
pub fn over(top: Pixel, bottom: Pixel) -> Pixel {
    let keep = 1.0 - top[3] / 255.0;
    std::array::from_fn(|i| top[i] + bottom[i] * keep)
}

/// The share of a pixel inside a shape whose edge is `distance` pixels away.
pub fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

pub fn store(out: &mut [u8], p: Pixel) {
    for (o, v) in out.iter_mut().zip(p) {
        *o = (v + 0.5) as u8;
    }
}

fn load(p: &[u8]) -> Pixel {
    [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]
}

/// Bilinear interpolation. Pixel centres sit at half coordinates and edges repeat.
fn bilinear(w: usize, h: usize, x: f32, y: f32, at: impl Fn(usize) -> Pixel) -> Pixel {
    let x = (x - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (y - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (a, b) = (at(y0 * w + x0), at(y0 * w + x1));
    let (c, d) = (at(y1 * w + x0), at(y1 * w + x1));
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bottom = c[i] + (d[i] - c[i]) * fx;
        top + (bottom - top) * fy
    })
}

/// The rows and columns of an image that a rectangle touches.
pub(crate) fn bounds(r: Rect, w: usize, h: usize) -> (usize, usize, usize, usize) {
    let clip = |v: f64, max: usize| v.clamp(0.0, max as f64) as usize;
    (
        clip(r.x.floor(), w),
        clip(r.y.floor(), h),
        clip(r.right().ceil(), w),
        clip(r.bottom().ceil(), h),
    )
}

impl Image {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![0; w * h * 4],
        }
    }

    /// Converts yuv420p planes as the shader does, for the frames a lost graphics card leaves behind.
    pub fn from_yuv(planes: &Self, [rv, gu, gv, bu]: Matrix) -> Self {
        let (w, h) = (planes.w, planes.h);
        let (luma, chroma) = planes.px.split_at(w * h);
        let (us, vs) = chroma.split_at(w * h / 4);
        let mut image = Self::new(w, h);
        image.paint(Rect::new(0.0, 0.0, w as f64, h as f64), |x, y, _| {
            let l = (luma[y as usize * w + x as usize] as f32 - 16.0) * 255.0 / 219.0;
            let [u, v, ..] = bilinear(w / 2, h / 2, x / 2.0, y / 2.0, |i| {
                [us[i] as f32 - 128.0, vs[i] as f32 - 128.0, 0.0, 0.0]
            });
            [l + rv * v, l - gu * u - gv * v, l + bu * u, 255.0]
        });
        image
    }

    /// The colors without the alpha.
    pub fn to_rgb(&self) -> Vec<u8> {
        let mut rgb = vec![0; self.w * self.h * 3];
        for (to, from) in rgb.chunks_exact_mut(3).zip(self.px.chunks_exact(4)) {
            to.copy_from_slice(&from[..3]);
        }
        rgb
    }

    pub fn sample(&self, x: f32, y: f32) -> Pixel {
        bilinear(self.w, self.h, x, y, |i| load(&self.px[i * 4..i * 4 + 4]))
    }

    /// Replaces every pixel under `area`. The closure gets pixel centres and the current color.
    pub fn paint(&mut self, area: Rect, shade: impl Fn(f32, f32, Pixel) -> Pixel + Sync) {
        let (x0, y0, x1, y1) = bounds(area, self.w, self.h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let row = |(i, line): (usize, &mut [u8])| {
            let y = (y0 + i) as f32 + 0.5;
            for (j, out) in line[x0 * 4..x1 * 4].chunks_exact_mut(4).enumerate() {
                store(out, shade((x0 + j) as f32 + 0.5, y, load(out)));
            }
        };
        let stride = self.w * 4;
        let rows = &mut self.px[y0 * stride..y1 * stride];
        if (x1 - x0) * (y1 - y0) > 16_384 {
            rows.par_chunks_exact_mut(stride).enumerate().for_each(row);
        } else {
            rows.chunks_exact_mut(stride).enumerate().for_each(row);
        }
    }

    /// Fills the shape described by a signed distance function.
    pub fn fill(&mut self, area: Rect, color: Pixel, distance: impl Fn(f32, f32) -> f32 + Sync) {
        self.paint(grown(area, 1.0), |x, y, under| {
            let c = coverage(distance(x, y));
            if c > 0.0 {
                over(scaled(color, c), under)
            } else {
                under
            }
        });
    }

    pub fn fill_round(&mut self, r: Rect, radius: f64, color: Pixel) {
        self.fill(r, color, round_rect(r, radius));
    }

    /// Draws part of another image into `to`, optionally mirrored and clipped to round corners.
    pub fn draw(
        &mut self,
        image: &Image,
        from: Rect,
        to: Rect,
        opacity: f64,
        mirror: bool,
        radius: f64,
    ) {
        let clip = round_rect(to, radius);
        let (sx, sy) = ((from.w / to.w) as f32, (from.h / to.h) as f32);
        let opacity = opacity as f32;
        self.paint(to, |x, y, under| {
            let c = coverage(clip(x, y)) * opacity;
            if c <= 0.0 {
                return under;
            }
            let u = (x - to.x as f32) * sx;
            let u = if mirror { from.w as f32 - u } else { u };
            let color = image.sample(from.x as f32 + u, from.y as f32 + (y - to.y as f32) * sy);
            over(scaled(color, c), under)
        });
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.w as f64, self.h as f64)
    }

    #[cfg(test)]
    pub fn from_rgb(w: usize, h: usize, rgb: &[u8]) -> Self {
        assert_eq!(rgb.len(), w * h * 3);
        let px = rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]);
        let px = px.collect();
        Self { w, h, px }
    }

    /// For opaque images, since PNG files do not store premultiplied alpha.
    #[cfg(test)]
    pub fn save(&self, path: &std::path::Path) {
        image::save_buffer(
            path,
            &self.px,
            self.w as u32,
            self.h as u32,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

pub fn grown(r: Rect, by: f64) -> Rect {
    Rect::new(r.x - by, r.y - by, r.w + 2.0 * by, r.h + 2.0 * by)
}

/// The part of a `w` by `h` image that fills `to` without distortion.
pub fn aspect_fill(w: f64, h: f64, to: Rect) -> Rect {
    let factor = (to.w / w).max(to.h / h);
    let (cw, ch) = (to.w / factor, to.h / factor);
    Rect::new((w - cw) / 2.0, (h - ch) / 2.0, cw, ch)
}

pub fn round_rect(r: Rect, radius: f64) -> impl Fn(f32, f32) -> f32 + Sync + Copy {
    let ([cx, cy, hw, hh], radius) = round_box(r, radius);
    move |x, y| {
        let (qx, qy) = ((x - cx).abs() - hw + radius, (y - cy).abs() - hh + radius);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
    }
}

/// The centre, half the size and the radius of a rounded rectangle.
pub fn round_box(r: Rect, radius: f64) -> ([f32; 4], f32) {
    let (hw, hh) = ((r.w / 2.0) as f32, (r.h / 2.0) as f32);
    let (cx, cy) = (r.x as f32 + hw, r.y as f32 + hh);
    let radius = (radius as f32).clamp(0.0, hw.min(hh).max(0.0));
    ([cx, cy, hw, hh], radius)
}

/// The signed distance to a closed polygon.
pub fn polygon(points: &[[f32; 2]], x: f32, y: f32) -> f32 {
    let mut nearest = f32::MAX;
    let mut inside = false;
    let mut previous = points[points.len() - 1];
    for &point in points {
        let (ex, ey) = (previous[0] - point[0], previous[1] - point[1]);
        let (wx, wy) = (x - point[0], y - point[1]);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        nearest = nearest.min((wx - ex * t).hypot(wy - ey * t));
        if (point[1] > y) != (previous[1] > y) && x < ex * (y - point[1]) / ey + point[0] {
            inside = !inside;
        }
        previous = point;
    }
    if inside { -nearest } else { nearest }
}

/// A blurred copy at reduced resolution. A blur has no fine detail, so interpolating it back
/// up looks the same and costs far less.
pub struct Blurred {
    w: usize,
    h: usize,
    px: Vec<Pixel>,
    factor: usize,
}

impl Blurred {
    /// Blurs `area` of the image. Nothing outside the area leaks in: its edges repeat.
    pub fn new(image: &Image, area: Rect, sigma: f64) -> Self {
        let (x0, y0, x1, y1) = bounds(area, image.w, image.h);
        let (width, height) = ((x1 - x0).max(1), (y1 - y0).max(1));
        let (x0, y0) = (x0.min(image.w - 1), y0.min(image.h - 1));
        let factor = blur_factor(sigma);
        let (w, h) = (width.div_ceil(factor), height.div_ceil(factor));
        let mut px = vec![[0f32; 4]; w * h];
        px.par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(cy, row)| {
                for (cx, out) in row.iter_mut().enumerate() {
                    let mut count = 0.0;
                    for y in cy * factor..((cy + 1) * factor).min(height) {
                        for x in cx * factor..((cx + 1) * factor).min(width) {
                            let i = ((y0 + y) * image.w + x0 + x) * 4;
                            let p = load(&image.px[i..i + 4]);
                            (0..4).for_each(|k| out[k] += p[k]);
                            count += 1.0;
                        }
                    }
                    *out = scaled(*out, 1.0 / count);
                }
            });
        let sigma = sigma / factor as f64;
        if sigma > 0.3 {
            for radius in box_radii(sigma) {
                px = blur_rows(&px, w, radius);
                px = blur_rows(&px, h, radius);
            }
        }
        Self { w, h, px, factor }
    }

    /// Samples at a position relative to the top left of the blurred area.
    pub fn sample(&self, x: f32, y: f32) -> Pixel {
        let f = self.factor as f32;
        bilinear(self.w, self.h, x / f, y / f, |i| self.px[i])
    }
}

/// How much smaller the copy is.
pub(crate) fn blur_factor(sigma: f64) -> usize {
    ((sigma / 2.0) as usize).clamp(1, 8)
}

/// Three box blurs that together approximate a Gaussian.
pub(crate) fn box_radii(sigma: f64) -> [usize; 3] {
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let mut low = ideal.floor() as i64;
    low -= (low % 2 == 0) as i64;
    let l = low as f64;
    let small = ((12.0 * sigma * sigma - 3.0 * l * l - 12.0 * l - 9.0) / (-4.0 * l - 4.0)).round();
    std::array::from_fn(|i| ((if (i as f64) < small { low } else { low + 2 }) / 2) as usize)
}

/// Box-blurs each row and returns the result transposed, so a second call does the columns.
fn blur_rows(px: &[Pixel], w: usize, radius: usize) -> Vec<Pixel> {
    let h = px.len() / w;
    let mut lines = vec![[0f32; 4]; px.len()];
    let scale = 1.0 / (2 * radius + 1) as f32;
    lines
        .par_chunks_exact_mut(w)
        .zip(px.par_chunks_exact(w))
        .for_each(|(out, row)| {
            let at = |i: isize| row[i.clamp(0, w as isize - 1) as usize];
            let r = radius as isize;
            let mut sum = [0f64; 4];
            for i in -r..=r {
                (0..4).for_each(|k| sum[k] += at(i)[k] as f64);
            }
            for (x, out) in out.iter_mut().enumerate() {
                *out = std::array::from_fn(|k| sum[k] as f32 * scale);
                let (enter, leave) = (at(x as isize + r + 1), at(x as isize - r));
                (0..4).for_each(|k| sum[k] += (enter[k] - leave[k]) as f64);
            }
        });
    let mut turned = vec![[0f32; 4]; px.len()];
    turned
        .par_chunks_exact_mut(h)
        .enumerate()
        .for_each(|(x, column)| {
            for (y, out) in column.iter_mut().enumerate() {
                *out = lines[y * w + x];
            }
        });
    turned
}

/// Fills an image with one of the catalogue's gradients. An unknown ID gets the first linear one.
pub fn gradient(image: &mut Image, id: &str) {
    let (kind, index) = id.split_once('-').unwrap_or(("linear", "0"));
    let index = index.parse::<usize>().unwrap_or(0);
    let (w, h) = (image.w as f32, image.h as f32);
    let area = image.bounds();
    if kind == "mesh"
        && let Some((positions, colors)) = MESHES.get(index)
    {
        image.paint(area, |x, y, _| {
            dithered(mesh(positions, colors, x / w, y / h), x, y)
        });
        return;
    }
    let (angle, stops) = LINES[if kind == "linear" && index < LINES.len() {
        index
    } else {
        0
    }];
    let (sin, cos) = angle.to_radians().sin_cos();
    let length = (w / 2.0).hypot(h / 2.0);
    image.paint(area, |x, y, _| {
        let along = ((x - w / 2.0) * cos - (y - h / 2.0) * sin) / length;
        let t = (along + 1.0) / 2.0;
        let next = stops.iter().position(|s| s[0] > t).unwrap_or(stops.len());
        let (a, b) = (stops[next.max(1) - 1], stops[next.min(stops.len() - 1)]);
        let f = if b[0] > a[0] {
            ((t - a[0]) / (b[0] - a[0])).clamp(0.0, 1.0)
        } else {
            0.0
        };
        dithered([1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * f), x, y)
    });
}

/// Hides the banding of an 8 bit gradient behind half a level of ordered noise.
fn dithered(c: [f32; 3], x: f32, y: f32) -> Pixel {
    const BAYER: [f32; 16] = [
        0., 8., 2., 10., 12., 4., 14., 6., 3., 11., 1., 9., 15., 7., 13., 5.,
    ];
    let noise = BAYER[(y as usize % 4) * 4 + x as usize % 4] / 16.0 - 0.47;
    let v = |c: f32| (c * 255.0 + noise).clamp(0.0, 255.0);
    [v(c[0]), v(c[1]), v(c[2]), 255.0]
}

fn mesh(positions: &[[f32; 2]; 9], colors: &[[f32; 3]; 9], x: f32, y: f32) -> [f32; 3] {
    // The cells cover the whole canvas, so the nearest outline is the one around the point.
    let ring = |cell: usize| [cell, cell + 1, cell + 4, cell + 3];
    let cell = [0, 1, 3, 4]
        .into_iter()
        .map(|cell| (polygon(&ring(cell).map(|i| positions[i]), x, y), cell))
        .fold(
            (f32::MAX, 0),
            |best, next| if next.0 < best.0 { next } else { best },
        )
        .1;
    let ring = ring(cell);
    let [a, b, d, c] = ring.map(|i| positions[i]);
    // Twice the area of a triangle, negative when its corners run the other way round.
    let area = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let corner = |k: usize| ring[k % 4];
    let inward = (0..4).find(|&k| {
        area(
            positions[corner(k + 3)],
            positions[corner(k)],
            positions[corner(k + 1)],
        ) < 0.0
    });
    if let Some(k) = inward {
        // Blending such a cell bilinearly would fold it over itself. Two triangles do not fold.
        let weights = |triangle: [usize; 3]| {
            let [p, q, r] = triangle.map(|i| positions[i]);
            let whole = area(p, q, r);
            [
                area([x, y], q, r) / whole,
                area(p, [x, y], r) / whole,
                area(p, q, [x, y]) / whole,
            ]
        };
        let (triangle, w) = [[0, 1, 2], [0, 2, 3]]
            .map(|t| t.map(|i| corner(k + i)))
            .map(|t| (t, weights(t)))
            .into_iter()
            .max_by(|a, b| {
                a.1.into_iter()
                    .fold(1.0, f32::min)
                    .total_cmp(&b.1.into_iter().fold(1.0, f32::min))
            })
            .expect("there are two triangles");
        return std::array::from_fn(|c| {
            (0..3)
                .map(|i| colors[triangle[i]][c] * w[i].clamp(0.0, 1.0))
                .sum()
        });
    }
    let (u, v) = inverse_bilinear([x, y], a, b, c, d);
    let (u, v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let [a, b, d, c] = ring.map(|i| colors[i]);
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * u;
        top + (c[i] + (d[i] - c[i]) * u - top) * v
    })
}

/// Finds (u, v) such that blending corners a, b (top) and c, d (bottom) gives `p`. Eliminating u
/// leaves a quadratic in v. Of its two roots, the answer is the one that is not mirrored.
fn inverse_bilinear(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> (f32, f32) {
    type V = [f64; 2];
    let minus =
        |a: [f32; 2], b: [f32; 2]| -> V { [a[0] as f64 - b[0] as f64, a[1] as f64 - b[1] as f64] };
    let cross = |a: V, b: V| a[0] * b[1] - a[1] * b[0];
    let (e, f, h) = (minus(b, a), minus(c, a), minus(p, a));
    let g = [minus(d, c)[0] - e[0], minus(d, c)[1] - e[1]];
    let (k2, k1, k0) = (cross(g, f), cross(e, f) + cross(h, g), cross(h, e));
    let solve = |v: f64| {
        let x = [e[0] + g[0] * v, e[1] + g[1] * v];
        let axis = (x[1].abs() > x[0].abs()) as usize;
        (((h[axis] - f[axis] * v) / x[axis]) as f32, v as f32)
    };
    if k2.abs() < 1e-9 {
        return solve(-k0 / k1);
    }
    let root = (k1 * k1 - 4.0 * k2 * k0).max(0.0).sqrt();
    // Dividing by the larger sum avoids losing digits when the cell is almost a parallelogram.
    let q = -0.5 * (k1 + root.copysign(k1));
    let candidates = [
        solve(q / k2),
        if q != 0.0 { solve(k0 / q) } else { solve(0.0) },
    ];
    let area = |(u, v): (f32, f32)| {
        let (u, v) = (u as f64, v as f64);
        cross(
            [e[0] + g[0] * v, e[1] + g[1] * v],
            [f[0] + g[0] * u, f[1] + g[1] * u],
        )
    };
    if area(candidates[0]) > area(candidates[1]) {
        candidates[0]
    } else {
        candidates[1]
    }
}

pub fn gradient_ids() -> impl Iterator<Item = String> {
    let meshes = (0..MESHES.len()).map(|i| format!("mesh-{i}"));
    meshes.chain((0..LINES.len()).map(|i| format!("linear-{i}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_have_soft_edges_and_solid_centres() {
        let mut image = Image::new(20, 20);
        image.fill_round(
            Rect::new(2.5, 2.0, 15.0, 16.0),
            4.0,
            premultiplied(Rgba::WHITE, 1.0),
        );
        let alpha = |x: usize, y: usize| image.px[(y * 20 + x) * 4 + 3];
        assert_eq!((alpha(10, 10), alpha(0, 0), alpha(2, 2)), (255, 0, 0));
        assert!(
            (120..=136).contains(&alpha(2, 10)),
            "a half covered pixel is half opaque"
        );
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        assert_eq!(polygon(&square, 2.0, 1.0), -1.0);
        assert_eq!(polygon(&square, 6.0, 2.0), 2.0);
    }

    #[test]
    fn a_blur_keeps_the_average_and_stays_inside_its_area() {
        let mut image = Image::new(64, 64);
        let white = premultiplied(Rgba::WHITE, 1.0);
        image.fill_round(
            Rect::new(0.0, 0.0, 64.0, 64.0),
            0.0,
            premultiplied(Rgba::BLACK, 1.0),
        );
        image.fill_round(Rect::new(32.0, 0.0, 32.0, 64.0), 0.0, white);
        let blurred = Blurred::new(&image, image.bounds(), 6.0);
        assert!((blurred.sample(32.0, 32.0)[0] - 127.5).abs() < 8.0);
        assert!(blurred.sample(2.0, 32.0)[0] < 2.0 && blurred.sample(62.0, 32.0)[0] > 253.0);
        let left = Blurred::new(&image, Rect::new(0.0, 0.0, 32.0, 64.0), 20.0);
        assert!(
            left.sample(31.0, 32.0)[0] < 0.5,
            "the white half must not leak in"
        );
    }

    #[test]
    fn every_gradient_fills_the_canvas() {
        for id in crate::raster::gradient_ids() {
            let mut image = Image::new(24, 16);
            gradient(&mut image, &id);
            assert!(image.px.chunks(4).all(|p| p[3] == 255), "{id}");
        }
        let mut image = Image::new(8, 8);
        gradient(&mut image, "nonsense");
        assert_eq!(image.px[3], 255);
        let mut image = Image::new(100, 100);
        gradient(&mut image, "mesh-0");
        assert!(
            (image.px[0] as i32 - 140).abs() < 6,
            "the corner has the corner's color"
        );
    }

    /// Moving closer to any point must make the difference in color disappear.
    #[test]
    fn mesh_gradients_have_no_hard_edges() {
        for (i, (positions, colors)) in MESHES.iter().enumerate() {
            let at = |x: f32, y: f32| mesh(positions, colors, x, y);
            let difference =
                |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max);
            for (x, y) in
                (1..60).flat_map(|x| (1..60).map(move |y| (x as f32 / 60.3, y as f32 / 60.3)))
            {
                let (mut low, mut high) = (x, x + 1.0 / 60.3);
                for _ in 0..10 {
                    let middle = (low + high) / 2.0;
                    if difference(at(low, y), at(middle, y))
                        > difference(at(middle, y), at(high, y))
                    {
                        high = middle;
                    } else {
                        low = middle;
                    }
                }
                let step = difference(at(low, y), at(high, y));
                assert!(step < 0.02, "mesh-{i} jumps by {step} at {low}, {y}");
            }
        }
    }
}
