//! Runs a canvas in a headless egui context and rasterizes what it shows.

#![allow(dead_code)]

use std::collections::HashMap;

use egui::epaint::{ImageData, Primitive};
use egui::{
    Context, Event, FontData, FontDefinitions, FontFamily, Key, Modifiers, PointerButton, Pos2, RawInput, Rect,
    TextureId, pos2, vec2,
};
use image::{Rgba, RgbaImage};
use winshot_canvas::Canvas;

type Texture = (usize, usize, Vec<[f32; 4]>);

pub struct Harness {
    pub ctx: Context,
    pub canvas: Canvas,
    /// Where the image is shown.
    pub rect: Rect,
    pub screen: Rect,
    pub ppp: f32,
    pub modifiers: Modifiers,
    pub time: f64,
    /// Key events the canvas left to its host.
    pub left_over: Vec<Event>,
    pub toolbar: bool,
    pointer: Pos2,
    textures: HashMap<TextureId, Texture>,
    shapes: Vec<egui::epaint::ClippedShape>,
}

/// A page with text-like bars, blocks of color and a fine checkerboard.
pub fn page(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        let line = y % 24 > 6 && y % 24 < 14 && x > 20 && x < w - 20 && (x / 7 + y / 24) % 5 != 0;
        let board = x > w / 2 && y > h / 2 && (x / 6 + y / 6) % 2 == 0;
        Rgba(if board {
            [30, 110, 220, 255]
        } else if line {
            [60, 70, 80, 255]
        } else {
            [(225 + x * 25 / w) as u8, 240, (230 - y * 40 / h) as u8, 255]
        })
    })
}

impl Harness {
    pub fn new(canvas: Canvas) -> Harness {
        let ctx = Context::default();
        if let Ok(font) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
            let mut fonts = FontDefinitions::default();
            fonts.font_data.insert("ui".into(), FontData::from_owned(font).into());
            fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "ui".into());
            ctx.set_fonts(fonts);
        }
        let [w, h] = canvas.size();
        let scale = canvas.scale() as f32;
        let rect = Rect::from_min_size(pos2(40.0, 40.0), vec2(w as f32, h as f32) / scale);
        let mut harness = Harness {
            ctx,
            canvas,
            rect,
            screen: Rect::from_min_size(Pos2::ZERO, vec2(rect.width() + 80.0, rect.height() + 180.0)),
            ppp: scale,
            modifiers: Modifiers::NONE,
            time: 0.0,
            left_over: Vec::new(),
            toolbar: true,
            pointer: Pos2::ZERO,
            textures: HashMap::new(),
            shapes: Vec::new(),
        };
        harness.frames(2);
        harness
    }

    pub fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let mut input = RawInput {
            screen_rect: Some(self.screen),
            time: Some(self.time),
            modifiers: self.modifiers,
            events,
            max_texture_side: Some(8192),
            ..RawInput::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.ppp);
        let (canvas, rect, toolbar) = (&mut self.canvas, self.rect, self.toolbar);
        let mut left_over = Vec::new();
        let output = self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::from_gray(70))).show(ctx, |ui| {
                canvas.show(ui, rect);
            });
            left_over = ctx.input(|i| i.events.clone());
            if toolbar {
                let at = pos2(8.0, rect.bottom() + 40.0);
                egui::Area::new("bar".into()).fixed_pos(at).show(ctx, |ui| canvas.toolbar(ui));
            }
        });
        self.left_over = left_over;
        self.left_over.retain(|e| matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_)));
        for (id, delta) in &output.textures_delta.set {
            let ImageData::Color(image) = &delta.image;
            let texels = image.pixels.iter().map(|c| c.to_array().map(|v| v as f32 / 255.0));
            let [w, h] = image.size;
            match delta.pos {
                Some([x, y]) => {
                    let (width, _, data) = self.textures.get_mut(id).unwrap();
                    for (i, texel) in texels.enumerate() {
                        data[(y + i / w) * *width + x + i % w] = texel;
                    }
                }
                None => {
                    self.textures.insert(*id, (w, h, texels.collect()));
                }
            }
        }
        for id in &output.textures_delta.free {
            self.textures.remove(id);
        }
        self.shapes = output.shapes;
    }

    pub fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    pub fn wait(&mut self, seconds: f64) {
        self.time += seconds;
        self.frames(2);
    }

    /// The screen position of an image pixel.
    pub fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + vec2(x, y) * (self.rect.width() / self.canvas.size()[0] as f32)
    }

    pub fn move_to(&mut self, p: Pos2) {
        self.pointer = p;
        self.frame(vec![Event::PointerMoved(p)]);
    }

    fn button(&mut self, button: PointerButton, pressed: bool) {
        let (pos, modifiers) = (self.pointer, self.modifiers);
        self.frame(vec![Event::PointerButton { pos, button, pressed, modifiers }]);
    }

    pub fn press(&mut self, p: Pos2) {
        self.move_to(p);
        self.frames(1);
        self.button(PointerButton::Primary, true);
    }

    pub fn release(&mut self) {
        self.button(PointerButton::Primary, false);
        self.frames(1);
    }

    /// A click, separate from the one before.
    pub fn click(&mut self, p: Pos2) {
        self.time += 1.0;
        self.press(p);
        self.release();
    }

    pub fn double_click(&mut self, p: Pos2) {
        self.click(p);
        self.press(p);
        self.release();
    }

    pub fn right_click(&mut self, p: Pos2) {
        self.move_to(p);
        self.frames(1);
        self.button(PointerButton::Secondary, true);
        self.button(PointerButton::Secondary, false);
    }

    pub fn drag(&mut self, from: Pos2, to: Pos2) {
        self.drag_through(&[from, to]);
    }

    /// Drags in small steps, as a hand does.
    pub fn drag_through(&mut self, points: &[Pos2]) {
        self.time += 1.0;
        self.press(points[0]);
        for w in points.windows(2) {
            for i in 1..=8 {
                self.move_to(w[0].lerp(w[1], i as f32 / 8.0));
            }
        }
        self.release();
    }

    /// Drags between image pixels.
    pub fn draw(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.drag(self.at(from.0, from.1), self.at(to.0, to.1));
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.modifiers = modifiers;
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.frame(vec![event(true)]);
        let left = std::mem::take(&mut self.left_over);
        self.frame(vec![event(false)]);
        self.left_over = left;
        self.modifiers = Modifiers::NONE;
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.frame(vec![Event::Text(c.to_string())]);
        }
    }

    /// What the screen shows, painted in software.
    pub fn screenshot(&mut self) -> RgbaImage {
        self.screenshot_of(self.screen)
    }

    pub fn screenshot_of(&mut self, area: Rect) -> RgbaImage {
        let (w, h) = ((area.width() * self.ppp) as usize, (area.height() * self.ppp) as usize);
        let origin = area.min.to_vec2();
        let mut out = vec![[0.0f32; 4]; w * h];
        for clipped in self.ctx.tessellate(self.shapes.clone(), self.ppp) {
            let Primitive::Mesh(mesh) = clipped.primitive else { continue };
            let Some((tw, th, texels)) = self.textures.get(&mesh.texture_id) else { continue };
            let clip = clipped.clip_rect.translate(-origin);
            let sample = |u: f32, v: f32| {
                let (x, y) = (u * *tw as f32 - 0.5, v * *th as f32 - 0.5);
                let get = |x: f32, y: f32| {
                    let (x, y) = (x.clamp(0.0, *tw as f32 - 1.0) as usize, y.clamp(0.0, *th as f32 - 1.0) as usize);
                    texels[y * tw + x]
                };
                let (fx, fy) = (x - x.floor(), y - y.floor());
                let (a, b) = (get(x.floor(), y.floor()), get(x.floor() + 1.0, y.floor()));
                let (c, d) = (get(x.floor(), y.floor() + 1.0), get(x.floor() + 1.0, y.floor() + 1.0));
                std::array::from_fn::<f32, 4, _>(|i| {
                    (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy
                })
            };
            for t in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| mesh.vertices[i as usize]);
                let [pa, pb, pc] = [a, b, c].map(|v| (v.pos.to_vec2() - origin) * self.ppp);
                let area = (pb.x - pa.x) * (pc.y - pa.y) - (pb.y - pa.y) * (pc.x - pa.x);
                if area.abs() < 1e-6 {
                    continue;
                }
                let low =
                    |v: [f32; 3], edge: f32| (v[0].min(v[1]).min(v[2])).max(edge * self.ppp).floor().max(0.0) as usize;
                let high = |v: [f32; 3], edge: f32, limit: usize| {
                    (v[0].max(v[1]).max(v[2]).min(edge * self.ppp).ceil().max(0.0) as usize).min(limit)
                };
                let (xs, ys) = ([pa.x, pb.x, pc.x], [pa.y, pb.y, pc.y]);
                for y in low(ys, clip.top())..high(ys, clip.bottom(), h) {
                    for x in low(xs, clip.left())..high(xs, clip.right(), w) {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let edge =
                            |p: egui::Vec2, q: egui::Vec2| ((q.x - p.x) * (py - p.y) - (q.y - p.y) * (px - p.x)) / area;
                        let (wa, wb, wc) = (edge(pb, pc), edge(pc, pa), edge(pa, pb));
                        // Pixel centers exactly on a shared edge are rare enough to ignore.
                        if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                            continue;
                        }
                        let mix = |f: fn(&egui::epaint::Vertex) -> f32| f(&a) * wa + f(&b) * wb + f(&c) * wc;
                        let texel = sample(mix(|v| v.uv.x), mix(|v| v.uv.y));
                        let tint: [f32; 4] = std::array::from_fn(|i| {
                            [a, b, c]
                                .iter()
                                .zip([wa, wb, wc])
                                .map(|(v, w)| v.color.to_array()[i] as f32 / 255.0 * w)
                                .sum()
                        });
                        let pixel = &mut out[y * w + x];
                        let alpha = texel[3] * tint[3];
                        for i in 0..4 {
                            pixel[i] = texel[i] * tint[i] + pixel[i] * (1.0 - alpha);
                        }
                    }
                }
            }
        }
        RgbaImage::from_fn(w as u32, h as u32, |x, y| {
            Rgba(out[y as usize * w + x as usize].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
        })
    }

    /// Writes a screenshot to `target/canvas-tests`, to look at.
    pub fn save(&mut self, name: &str) -> RgbaImage {
        let image = self.screenshot();
        save(&image, name);
        image
    }
}

pub fn save(image: &RgbaImage, name: &str) {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("canvas-tests");
    std::fs::create_dir_all(&folder).unwrap();
    image.save(folder.join(name)).unwrap();
}

/// The largest difference between two pixels in any channel.
pub fn difference(a: &Rgba<u8>, b: &Rgba<u8>) -> u8 {
    a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b)).max().unwrap()
}
