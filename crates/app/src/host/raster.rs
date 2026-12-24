//! Software rendering for Winshot's windows and headless snapshots. Keep one
//! renderer per egui context to retain the font atlas and image textures.
use anyhow::{Context as _, Result, bail, ensure};
use egui::{
    Color32, ColorImage, Context, FullOutput, ImageData, Mesh, Pos2, Rect, TextureFilter,
    TextureId, TextureOptions, TextureWrapMode,
    epaint::{ImageDelta, Primitive, Vertex},
};
use image::RgbaImage;
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
pub struct Raster {
    textures: HashMap<TextureId, Texture>,
    transparent: bool,
}

struct Texture {
    image: Arc<ColorImage>,
    options: TextureOptions,
    opaque: bool,
}

impl Raster {
    /// Use premultiplied alpha for a layered Win32 surface.
    pub(crate) fn transparent() -> Self {
        Self {
            transparent: true,
            ..Default::default()
        }
    }

    /// Size is in physical pixels. Even skipped frames consume their texture
    /// changes. A texture released in this frame is valid until after paint.
    pub fn frame(
        &mut self,
        ctx: &Context,
        output: FullOutput,
        size: [u32; 2],
        paint: bool,
    ) -> Result<Option<RgbaImage>> {
        for (id, change) in output.textures_delta.set {
            self.update(id, change)?;
        }
        let result = paint
            .then(|| {
                let scale = output.pixels_per_point;
                ensure!(scale.is_finite() && scale > 0., "Invalid egui pixel scale");
                let mut dst = RgbaImage::new(size[0], size[1]);
                if !self.transparent {
                    dst.as_mut().as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
                }
                for item in ctx.tessellate(output.shapes, scale) {
                    let Primitive::Mesh(mesh) = item.primitive else {
                        bail!("A GPU paint callback cannot be drawn in a headless snapshot");
                    };
                    let texture = self.textures.get(&mesh.texture_id).with_context(|| {
                        format!("Missing snapshot texture {:?}", mesh.texture_id)
                    })?;
                    ensure!(mesh.is_valid(), "Invalid indices in egui mesh");
                    // Round the clip to a physical scissor rectangle as egui-wgpu does.
                    let mut clip = item.clip_rect;
                    clip.min = (clip.min * scale).round();
                    clip.max = (clip.max * scale).round();
                    texture.mesh(&mut dst, clip, &mesh, scale);
                }
                Ok(dst)
            })
            .transpose();
        for id in output.textures_delta.free {
            self.textures.remove(&id);
        }
        result
    }

    fn update(&mut self, id: TextureId, delta: ImageDelta) -> Result<()> {
        let ImageData::Color(image) = delta.image;
        let [w, h] = image.size;
        ensure!(
            w > 0 && h > 0 && w.checked_mul(h) == Some(image.pixels.len()),
            "Invalid texture size"
        );
        if let Some([x, y]) = delta.pos {
            let texture = self
                .textures
                .get_mut(&id)
                .with_context(|| format!("Partial update for missing texture {id:?}"))?;
            let [width, height] = texture.image.size;
            ensure!(
                x.saturating_add(w) <= width && y.saturating_add(h) <= height,
                "Texture patch exceeds atlas bounds"
            );
            let dst = &mut Arc::make_mut(&mut texture.image).pixels;
            for (row, pixels) in image.pixels.chunks_exact(w).enumerate() {
                let start = (y + row) * width + x;
                dst[start..start + w].copy_from_slice(pixels);
            }
            texture.options = delta.options;
            texture.opaque = texture.opaque && image.pixels.iter().all(|c| c.a() == 255);
        } else {
            self.textures.insert(
                id,
                Texture {
                    opaque: image.pixels.iter().all(|c| c.a() == 255),
                    image,
                    options: delta.options,
                },
            );
        }
        Ok(())
    }
}

impl Texture {
    fn mesh(&self, dst: &mut RgbaImage, clip: Rect, mesh: &Mesh, scale: f32) {
        let vertex = |i: u32| {
            let mut v = mesh.vertices[i as usize];
            v.pos *= scale;
            v
        };
        let mut triangles = mesh.triangles().peekable();
        while let Some([i, j, k]) = triangles.next() {
            let [a, b, c] = [i, j, k].map(vertex);
            if let Some(&[l, m, n]) = triangles.peek() {
                // egui uses the first index order for images and feathered
                // fills, and the second for unfeathered convex paths.
                let quad = if (l, m) == (k, j) {
                    Some([a, b, c, vertex(n)])
                } else if (l, m) == (i, k) {
                    Some([b, a, c, vertex(n)])
                } else {
                    None
                };
                if quad.is_some_and(|corners| self.blit(dst, clip, corners)) {
                    triangles.next();
                    continue;
                }
            }
            self.triangle(dst, clip, [a, b, c]);
        }
    }

    fn blit(&self, dst: &mut RgbaImage, clip: Rect, [a, b, c, d]: [Vertex; 4]) -> bool {
        // A shared edge is not necessarily the diagonal of a rectangle.
        // Solid paths may start at any corner. For images, egui starts at
        // the top left and uses the same winding as add_rect_with_uv.
        let solid = a.uv == b.uv && a.uv == c.uv && a.uv == d.uv;
        let rect = Rect::from_two_pos(a.pos, d.pos);
        let corners = (egui::pos2(d.pos.x, a.pos.y), egui::pos2(a.pos.x, d.pos.y));
        if (b.pos, c.pos) != corners && (c.pos, b.pos) != corners
            || a.color != b.color
            || a.color != c.color
            || a.color != d.color
            || !solid
                && (a.pos != rect.min
                    || b.pos != rect.right_top()
                    || a.uv.y != b.uv.y
                    || a.uv.x != c.uv.x
                    || d.uv.x != b.uv.x
                    || d.uv.y != c.uv.y
                    || self.options.wrap_mode != TextureWrapMode::ClampToEdge)
        {
            return false;
        }
        // Match the quantized triangle edges and top-left coverage convention.
        let start = (rect.min * 256.).round() / 256.;
        let end = (rect.max * 256.).round() / 256.;
        let stride = dst.width() as usize;
        let edge = |p: f32| (p - 0.5).ceil() as usize;
        let left = edge(start.x).max(clip.min.x as usize);
        let right = edge(end.x).min(clip.max.x as usize).min(stride);
        let top = edge(start.y).max(clip.min.y as usize);
        let bottom = edge(end.y)
            .min(clip.max.y as usize)
            .min(dst.height() as usize);
        if left >= right || top >= bottom {
            return true;
        }
        let filter = self.filter([a, b, c]);
        if solid {
            let color = self.sample(a.uv, filter) * a.color;
            draw_rows(dst, left..right, top..bottom, color.a() != 255, |_, row| {
                if color.a() == 255 {
                    row.fill(color.to_array());
                } else {
                    for pixel in row {
                        over(pixel, color);
                    }
                }
            });
            return true;
        }
        let [w, h] = self.image.size;
        let extent = end - start;
        let native = a.uv == Pos2::ZERO
            && d.uv == egui::pos2(1., 1.)
            && extent == egui::vec2(w as f32, h as f32)
            && start == start.round();
        if native && self.opaque && a.color == Color32::WHITE {
            let src = self.image.as_raw().as_chunks::<4>().0;
            let offset = (top as f32 - start.y) as usize * w + (left as f32 - start.x) as usize;
            draw_rows(dst, left..right, top..bottom, false, |y, row| {
                let first = offset + (y - top) * w;
                row.copy_from_slice(&src[first..first + row.len()]);
            });
            return true;
        }
        // Tiny glyphs cost less to rasterize than to build a sampling table.
        if (right - left) * (bottom - top) < 256 {
            return false;
        }
        // Match egui's two triangles even at exact texel boundaries. The
        // first triangle starts at the top left, the second at bottom left.
        let linear = !native && filter == TextureFilter::Linear;
        let axis = |uv: f32, n: usize| {
            let texel = uv * n as f32 - if linear { 0.5 } else { 0. };
            let x = texel.clamp(0., (n - 1) as f32);
            let i = x as usize;
            (i, (i + 1).min(n - 1), x - i as f32)
        };
        let (width, height) = (f64::from(extent.x), f64::from(extent.y));
        let area = width * height;
        let inv = 1. / area as f32;
        let du = d.uv.x - a.uv.x;
        let columns: Vec<_> = (left..right)
            .map(|x| {
                let column = (x as f64 + 0.5 - f64::from(start.x)) * height;
                (column, axis(a.uv.x + du * (column as f32 * inv), w))
            })
            .collect();
        draw_rows(dst, left..right, top..bottom, true, |y, row| {
            let split = (f64::from(end.y) - y as f64 - 0.5) * width;
            let v = split as f32 * inv;
            let x_start = c.uv.x + du * v;
            let upper = axis(
                a.uv.y + (c.uv.y - a.uv.y) * ((area - split) as f32 * inv),
                h,
            );
            let lower = axis(c.uv.y + (b.uv.y - c.uv.y) * v, h);
            for (pixel, &(column, x)) in row.iter_mut().zip(&columns) {
                let ((x0, x1, fx), (y0, y1, fy)) = if column < split {
                    (x, upper)
                } else {
                    (
                        axis(x_start + du * ((column - split) as f32 * inv), w),
                        lower,
                    )
                };
                let src = &self.image.pixels;
                let sample = if linear {
                    let top = src[y0 * w + x0].lerp_to_gamma(src[y0 * w + x1], fx);
                    let bottom = src[y1 * w + x0].lerp_to_gamma(src[y1 * w + x1], fx);
                    top.lerp_to_gamma(bottom, fy)
                } else {
                    src[y0 * w + x0]
                };
                over(
                    pixel,
                    if a.color == Color32::WHITE {
                        sample
                    } else {
                        sample * a.color
                    },
                );
            }
        });
        true
    }

    fn sample(&self, uv: Pos2, filter: TextureFilter) -> Color32 {
        let [w, h] = self.image.size;
        let wrap = |i: i64, n: i64| {
            (match self.options.wrap_mode {
                TextureWrapMode::ClampToEdge => i.clamp(0, n - 1),
                TextureWrapMode::Repeat => i.rem_euclid(n),
                TextureWrapMode::MirroredRepeat => {
                    let j = i.rem_euclid(2 * n);
                    j.min(2 * n - 1 - j)
                }
            }) as usize
        };
        let at = |x, y| self.image.pixels[wrap(y, h as i64) * w + wrap(x, w as i64)];
        let (x, y) = (uv.x * w as f32, uv.y * h as f32);
        if filter == TextureFilter::Nearest {
            return at(x.floor() as i64, y.floor() as i64);
        }
        let (x, y) = (x - 0.5, y - 0.5);
        let (ix, iy) = (x.floor() as i64, y.floor() as i64);
        let row = |j| at(ix, j).lerp_to_gamma(at(ix + 1, j), x - x.floor());
        row(iy).lerp_to_gamma(row(iy + 1), y - y.floor())
    }

    fn filter(&self, [a, b, c]: [Vertex; 3]) -> TextureFilter {
        let options = self.options;
        if options.minification != options.magnification {
            // A pixel spanning more than one texel in either direction minifies.
            let [w, h] = self.image.size;
            let size = egui::vec2(w as f32, h as f32);
            let (p, q) = (b.pos - a.pos, c.pos - a.pos);
            let (s, t) = ((b.uv - a.uv) * size, (c.uv - a.uv) * size);
            let det = p.x * q.y - p.y * q.x;
            if (s * q.y - t * p.y)
                .length_sq()
                .max((t * p.x - s * q.x).length_sq())
                > det * det
            {
                return options.minification;
            }
        }
        options.magnification
    }

    fn triangle(&self, dst: &mut RgbaImage, clip: Rect, [a, mut b, mut c]: [Vertex; 3]) {
        let bounds = Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(clip);
        if !bounds.is_positive() {
            return;
        }
        // 8 bits of subpixel precision and a top-left fill rule give shared
        // edges exactly one owner, including translucent quads and text.
        type Point = [i64; 2];
        let fixed =
            |p: Pos2| [p.x, p.y].map(|n| ((n * 256.).round() as i64).clamp(-(1 << 29), 1 << 29));
        let edge = |u: Point, v: Point, p: Point| {
            (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])
        };
        let limit = |u: Point, v: Point| i64::from(u[1] < v[1] || (u[1] == v[1] && u[0] > v[0]));
        let (p, mut q, mut r) = (fixed(a.pos), fixed(b.pos), fixed(c.pos));
        let area = edge(p, q, r);
        if area == 0 {
            return;
        }
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
            std::mem::swap(&mut q, &mut r);
        }
        let (u_min, v_min, w_min) = (limit(q, r), limit(r, p), limit(p, q));
        let filter = self.filter([a, b, c]);
        let texel = (a.uv == b.uv && b.uv == c.uv).then(|| self.sample(a.uv, filter));
        let solid = a.color == b.color && b.color == c.color;
        let inverse = 1. / area.abs() as f32;
        let right = (bounds.max.x.ceil() as u32).min(dst.width());
        let bottom = (bounds.max.y.ceil() as u32).min(dst.height());
        for y in bounds.min.y.floor() as u32..bottom {
            for x in bounds.min.x.floor() as u32..right {
                let center = [i64::from(x) * 256 + 128, i64::from(y) * 256 + 128];
                let (u, v, w) = (edge(q, r, center), edge(r, p, center), edge(p, q, center));
                if u < u_min || v < v_min || w < w_min {
                    continue;
                }
                let (v, w) = (v as f32 * inverse, w as f32 * inverse);
                let color = if solid {
                    a.color
                } else {
                    let [red, green, blue, alpha] = std::array::from_fn(|i| {
                        let base = f32::from(a.color[i]);
                        (base
                            + v * (f32::from(b.color[i]) - base)
                            + w * (f32::from(c.color[i]) - base))
                            .round() as u8
                    });
                    Color32::from_rgba_premultiplied(red, green, blue, alpha)
                };
                let sample = texel.unwrap_or_else(|| {
                    self.sample(a.uv + (b.uv - a.uv) * v + (c.uv - a.uv) * w, filter)
                });
                over(&mut dst[(x, y)].0, color * sample);
            }
        }
    }
}

/// Split only large sampled images and translucent fills. Mesh order stays
/// serial, and each worker writes independent whole rows.
fn draw_rows(
    dst: &mut RgbaImage,
    x: std::ops::Range<usize>,
    y: std::ops::Range<usize>,
    parallel: bool,
    paint: impl Fn(usize, &mut [[u8; 4]]) + Sync,
) {
    let stride = dst.width() as usize;
    let pixels = &mut dst.as_mut().as_chunks_mut::<4>().0[y.start * stride..y.end * stride];
    let draw = |first: usize, band: &mut [[u8; 4]]| {
        for (row, line) in (first..).zip(band.chunks_exact_mut(stride)) {
            paint(row, &mut line[x.clone()]);
        }
    };
    let jobs = (x.len() * y.len() / 150_000).min(8);
    if !parallel || jobs < 2 {
        return draw(y.start, pixels);
    }
    let workers = jobs.min(std::thread::available_parallelism().map_or(1, usize::from));
    let height = y.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let mut bands = pixels.chunks_mut(height * stride);
        let first = bands.next().unwrap();
        for (i, band) in bands.enumerate() {
            let draw = &draw;
            let top = y.start + (i + 1) * height;
            scope.spawn(move || draw(top, band));
        }
        draw(y.start, first);
    });
}

/// Premultiplied gamma-space source over a premultiplied destination. Saturate
/// additive colors just like Color32::blend.
#[inline]
fn over(pixel: &mut [u8; 4], color: Color32) {
    if color.a() == 255 {
        *pixel = color.to_array();
    } else {
        let keep = u16::from(255 - color.a());
        for i in 0..4 {
            let background = (u16::from(pixel[i]) * keep + 127) / 255;
            pixel[i] = color[i].saturating_add(background as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Align2, FontId, RawInput, pos2, vec2};

    fn patterned(size: [usize; 2], options: TextureOptions) -> Texture {
        let pixels = (0..size[0] * size[1])
            .map(|i| Color32::from_rgb((i * 57) as u8, (i * 31) as u8, (i * 7) as u8))
            .collect();
        Texture {
            image: Arc::new(ColorImage::new(size, pixels)),
            options,
            opaque: true,
        }
    }

    #[test]
    #[ignore = "manual throughput check, run in release mode with --ignored --nocapture"]
    fn benchmark_1080p() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1920., 1080.));
        let unit = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let mut target = RgbaImage::from_pixel(1920, 1080, image::Rgba([0, 0, 0, 255]));
        for (label, size, filter, uv, tint) in [
            (
                "solid",
                [1, 1],
                TextureOptions::LINEAR,
                Rect::ZERO,
                Color32::WHITE,
            ),
            (
                "shade",
                [1, 1],
                TextureOptions::LINEAR,
                Rect::ZERO,
                Color32::from_black_alpha(120),
            ),
            (
                "native",
                [1920, 1080],
                TextureOptions::NEAREST,
                unit,
                Color32::WHITE,
            ),
            (
                "nearest",
                [1280, 720],
                TextureOptions::NEAREST,
                unit,
                Color32::WHITE,
            ),
            (
                "bilinear",
                [1280, 720],
                TextureOptions::LINEAR,
                unit,
                Color32::WHITE,
            ),
        ] {
            let texture = patterned(size, filter);
            let mut mesh = Mesh::default();
            mesh.add_rect_with_uv(screen, uv, tint);
            for fast in [false, true] {
                let mut runs = [std::time::Duration::ZERO; 5];
                for elapsed in &mut runs {
                    let start = std::time::Instant::now();
                    if fast {
                        texture.mesh(&mut target, screen, &mesh, 1.);
                    } else {
                        for tri in mesh.triangles() {
                            texture.triangle(
                                &mut target,
                                screen,
                                tri.map(|i| mesh.vertices[i as usize]),
                            );
                        }
                    }
                    *elapsed = start.elapsed();
                    std::hint::black_box(&target);
                }
                runs.sort();
                eprintln!(
                    "{label} {} median {:?}",
                    if fast { "blit" } else { "triangles" },
                    runs[2]
                );
            }
        }
    }

    #[test]
    fn rectangle_fast_path_matches_both_triangles() {
        let unit = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let clip = Rect::from_min_max(pos2(2., 3.), pos2(61., 42.));
        let tint = Color32::from_rgba_premultiplied(85, 17, 11, 120);
        for (size, filter, color, uv) in [
            ([64, 32], TextureOptions::NEAREST, Color32::WHITE, unit),
            ([16, 8], TextureOptions::NEAREST, Color32::WHITE, unit),
            ([42, 21], TextureOptions::NEAREST, Color32::WHITE, unit),
            ([42, 21], TextureOptions::LINEAR, tint, unit),
            ([16, 8], TextureOptions::LINEAR, tint, unit),
            (
                [32, 16],
                TextureOptions::LINEAR,
                Color32::WHITE,
                Rect::from_min_max(pos2(0.75, 0.25), pos2(0.25, 0.75)),
            ),
            (
                [2, 2],
                TextureOptions::NEAREST,
                tint,
                Rect::from_min_max(Pos2::ZERO, Pos2::ZERO),
            ),
        ] {
            let tex = patterned(size, filter);
            for origin in [pos2(-2., 5.), pos2(3.5, 1.25)] {
                let mut mesh = Mesh::default();
                let output_size = if size == [42, 21] {
                    vec2(63., 31.)
                } else {
                    vec2(64., 32.)
                };
                mesh.add_rect_with_uv(Rect::from_min_size(origin, output_size), uv, color);
                let mut expected = RgbaImage::from_pixel(72, 48, image::Rgba([17, 53, 99, 255]));
                let mut actual = expected.clone();
                let quad: [Vertex; 4] = mesh.vertices.as_slice().try_into().unwrap();
                assert!(tex.blit(&mut actual, clip, quad));
                for tri in mesh.triangles() {
                    tex.triangle(&mut expected, clip, tri.map(|i| quad[i as usize]));
                }
                for (x, y, pixel) in expected.enumerate_pixels() {
                    assert_eq!(
                        actual[(x, y)],
                        *pixel,
                        "{size:?} {filter:?} {origin:?} at ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn transparent_patches_disable_opaque_copy() -> Result<()> {
        let mut renderer = Raster::default();
        let id = TextureId::Managed(7);
        let options = TextureOptions::NEAREST;
        renderer.update(
            id,
            ImageDelta::full(ColorImage::filled([16, 16], Color32::WHITE), options),
        )?;
        renderer.update(
            id,
            ImageDelta::partial(
                [3, 5],
                ColorImage::filled([1, 1], Color32::TRANSPARENT),
                options,
            ),
        )?;
        let mut mesh = Mesh::with_texture(id);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(16., 16.));
        mesh.add_rect_with_uv(
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        let mut target = RgbaImage::from_pixel(16, 16, image::Rgba(Color32::BLUE.to_array()));
        renderer.textures[&id].mesh(&mut target, rect, &mesh, 1.);
        assert_eq!(target[(3, 5)].0, Color32::BLUE.to_array());
        assert_eq!(target[(4, 5)].0, Color32::WHITE.to_array());
        Ok(())
    }

    #[test]
    fn hidpi_clipping_and_translucent_quad_have_no_diagonal_seam() -> Result<()> {
        let ctx = Context::default();
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(6., 6.));
        let mut input = RawInput {
            screen_rect: Some(bounds),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.);
        let output = ctx.run(input, |ctx| {
            let painter = ctx.debug_painter();
            let mut background = Mesh::default();
            background.add_colored_rect(bounds, Color32::BLUE);
            painter.add(background);
            let mut overlay = Mesh::default();
            overlay.add_colored_rect(bounds, Color32::from_rgba_premultiplied(128, 0, 0, 128));
            painter.with_clip_rect(bounds.shrink(1.)).add(overlay);
        });
        let image = Raster::default()
            .frame(&ctx, output, [12, 12], true)?
            .unwrap();
        for (x, y, pixel) in image.enumerate_pixels() {
            let expected = if (2..10).contains(&x) && (2..10).contains(&y) {
                [128, 0, 127, 255]
            } else {
                [0, 0, 255, 255]
            };
            assert_eq!(pixel.0, expected, "at {x},{y}");
        }
        Ok(())
    }

    #[test]
    fn skipped_frames_update_textures_and_frees_follow_painting() -> Result<()> {
        let ctx = Context::default();
        let mut renderer = Raster::default();
        let mut texture = ctx.load_texture(
            "test",
            ColorImage::filled([2, 1], Color32::RED),
            TextureOptions::NEAREST,
        );
        let id = texture.id();
        let first = ctx.run(RawInput::default(), |_| {});
        assert!(renderer.frame(&ctx, first, [4, 2], false)?.is_none());
        texture.set_partial(
            [1, 0],
            ColorImage::filled([1, 1], Color32::BLUE),
            TextureOptions::NEAREST,
        );
        drop(texture);
        let output = ctx.run(RawInput::default(), |ctx| {
            ctx.debug_painter().image(
                id,
                Rect::from_min_size(Pos2::ZERO, vec2(4., 2.)),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        });
        let image = renderer.frame(&ctx, output, [4, 2], true)?.unwrap();
        assert_eq!(image[(1, 1)].0, Color32::RED.to_array());
        assert_eq!(image[(2, 1)].0, Color32::BLUE.to_array());
        assert!(!renderer.textures.contains_key(&id));
        Ok(())
    }

    #[test]
    fn font_atlas_survives_a_warmup_frame() -> Result<()> {
        let ctx = Context::default();
        let mut renderer = Raster::default();
        let draw = |ctx: &Context| {
            ctx.debug_painter().text(
                pos2(4., 4.),
                Align2::LEFT_TOP,
                "Winshot 42",
                FontId::proportional(20.),
                Color32::WHITE,
            );
        };
        renderer.frame(&ctx, ctx.run(RawInput::default(), draw), [128, 48], false)?;
        let image = renderer
            .frame(&ctx, ctx.run(RawInput::default(), draw), [128, 48], true)?
            .unwrap();
        assert!(image.pixels().all(|p| p[3] == 255));
        assert!(image.pixels().any(|p| p[0] > 200));
        assert!(image.pixels().any(|p| (10..200).contains(&p[0])));
        Ok(())
    }

    #[test]
    fn bilinear_sampling_and_patch_validation() -> Result<()> {
        let mut renderer = Raster::default();
        let id = TextureId::Managed(12);
        let image = ColorImage::new([2, 1], vec![Color32::BLACK, Color32::WHITE]);
        renderer.update(id, ImageDelta::full(image.clone(), TextureOptions::LINEAR))?;
        let center = renderer.textures[&id].sample(pos2(0.5, 0.5), TextureFilter::Linear);
        assert!(center.r().abs_diff(128) <= 1);
        assert!(
            renderer
                .update(
                    id,
                    ImageDelta::partial([1, 0], image, TextureOptions::LINEAR)
                )
                .is_err()
        );
        Ok(())
    }
}
