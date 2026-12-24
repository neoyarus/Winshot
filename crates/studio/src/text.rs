//! Text shaping and rasterising, with the system's own fonts and fallbacks.

use crate::model::{Rect, Rgba, TextAlignment};
use crate::raster::{Image, over, premultiplied, scaled, store};
use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight,
};
use std::sync::{Arc, Mutex, Weak};

struct Engine {
    fonts: FontSystem,
    glyphs: SwashCache,
}

type EngineSlot = Mutex<Option<Engine>>;
static ENGINE: Mutex<Weak<EngineSlot>> = Mutex::new(Weak::new());

/// Keep the shared fonts and glyphs alive while Studio or a renderer needs them.
pub(crate) struct CacheLease {
    _engine: Arc<EngineSlot>,
}

impl CacheLease {
    pub(crate) fn new() -> Self {
        Self {
            _engine: engine(&ENGINE),
        }
    }
}

fn engine(shared: &Mutex<Weak<EngineSlot>>) -> Arc<EngineSlot> {
    let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
    shared.upgrade().unwrap_or_else(|| {
        let open = Arc::new(Mutex::new(None));
        *shared = Arc::downgrade(&open);
        open
    })
}

fn with_engine<T>(use_engine: impl FnOnce(&mut Engine) -> T) -> T {
    let engine = engine(&ENGINE);
    let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
    use_engine(engine.get_or_insert_with(|| Engine {
        fonts: FontSystem::new(),
        glyphs: SwashCache::new(),
    }))
}

pub const SYSTEM_FONT: &str = "System";

/// The installed font families, sorted, with the system font first.
pub fn families() -> Vec<String> {
    let mut names: Vec<String> = with_engine(|engine| {
        engine
            .fonts
            .db()
            .faces()
            .filter_map(|face| face.families.first().map(|f| f.0.clone()))
            .filter(|name| !name.starts_with('@'))
            .collect()
    });
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names.insert(0, SYSTEM_FONT.into());
    names
}

#[derive(Clone, Debug)]
pub struct Font<'a> {
    pub family: &'a str,
    pub weight: u16,
    pub italic: bool,
    pub size: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Outline {
    pub width: f64,
    pub color: Rgba,
}

struct Laid {
    buffer: Buffer,
    width: f32,
    height: f32,
}

fn lay_out(
    engine: &mut Engine,
    text: &str,
    font: &Font,
    max_width: f64,
    align: TextAlignment,
) -> Laid {
    let size = font.size.max(1.0) as f32;
    let family = if font.family == SYSTEM_FONT {
        "Segoe UI"
    } else {
        font.family
    };
    let attrs = Attrs::new()
        .family(Family::Name(family))
        .weight(Weight(font.weight))
        .style(if font.italic {
            Style::Italic
        } else {
            Style::Normal
        });
    let mut buffer = Buffer::new(&mut engine.fonts, Metrics::new(size, size * 1.33));
    buffer.set_size(&mut engine.fonts, Some(max_width.max(1.0) as f32), None);
    buffer.set_text(&mut engine.fonts, text, &attrs, Shaping::Advanced);
    let align = match align {
        TextAlignment::Left => Align::Left,
        TextAlignment::Center => Align::Center,
        TextAlignment::Right => Align::Right,
    };
    for line in &mut buffer.lines {
        line.set_align(Some(align));
    }
    buffer.shape_until_scroll(&mut engine.fonts, false);
    let (mut width, mut height) = (0f32, 0f32);
    for run in buffer.layout_runs() {
        width = width.max(run.line_w);
        height = height.max(run.line_top + run.line_height);
    }
    Laid {
        buffer,
        width,
        height,
    }
}

fn draw(
    engine: &mut Engine,
    laid: &Laid,
    image: &mut Image,
    x: f32,
    y: f32,
    color: Rgba,
    outline: Option<Outline>,
) {
    let mut ink = Image::new(image.w, image.h);
    let byte = |v: f64| (v * 255.0).round() as u8;
    let paint = Color::rgba(byte(color.r), byte(color.g), byte(color.b), 255);
    let (ox, oy) = (x.round() as i32, y.round() as i32);
    let (w, h) = (image.w as i32, image.h as i32);
    laid.buffer.draw(
        &mut engine.fonts,
        &mut engine.glyphs,
        paint,
        |gx, gy, gw, gh, c| {
            let a = c.a() as f64 / 255.0;
            let color = premultiplied(
                Rgba::new(
                    c.r() as f64 / 255.0,
                    c.g() as f64 / 255.0,
                    c.b() as f64 / 255.0,
                    a,
                ),
                1.0,
            );
            for y in (gy + oy).max(0)..(gy + oy + gh as i32).min(h) {
                for x in (gx + ox).max(0)..(gx + ox + gw as i32).min(w) {
                    let i = (y * w + x) as usize * 4;
                    let out = &mut ink.px[i..i + 4];
                    let under = std::array::from_fn(|k| out[k] as f32);
                    store(out, over(color, under));
                }
            }
        },
    );
    if let Some(outline) = outline.filter(|o| o.width > 0.0) {
        let distance = distance_to_ink(&ink);
        let color = premultiplied(outline.color, 1.0);
        for (out, d) in image.px.chunks_exact_mut(4).zip(distance) {
            let c = (outline.width as f32 + 0.5 - d).clamp(0.0, 1.0);
            if c > 0.0 {
                let under = std::array::from_fn(|k| out[k] as f32);
                store(out, over(scaled(color, c), under));
            }
        }
    }
    for (out, ink) in image
        .px
        .chunks_exact_mut(4)
        .zip(ink.px.chunks_exact(4))
        .filter(|(_, ink)| ink[3] > 0)
    {
        let top = scaled(std::array::from_fn(|k| ink[k] as f32), color.a as f32);
        let under = std::array::from_fn(|k| out[k] as f32);
        store(out, over(top, under));
    }
}

/// The distance from every pixel to the nearest glyph pixel.
fn distance_to_ink(ink: &Image) -> Vec<f32> {
    let far = 1e10f32;
    let mut grid: Vec<f32> = ink
        .px
        .chunks_exact(4)
        .map(|p| if p[3] > 127 { 0.0 } else { far })
        .collect();
    let mut line = vec![];
    for x in 0..ink.w {
        line.clear();
        line.extend((0..ink.h).map(|y| grid[y * ink.w + x]));
        for (y, d) in lower_envelope(&line).into_iter().enumerate() {
            grid[y * ink.w + x] = d;
        }
    }
    for row in grid.chunks_exact_mut(ink.w) {
        let d = lower_envelope(row);
        row.copy_from_slice(&d);
    }
    grid.iter().map(|d| d.sqrt()).collect()
}

/// One dimension of the squared Euclidean distance transform (Felzenszwalb and Huttenlocher).
fn lower_envelope(f: &[f32]) -> Vec<f32> {
    let mut parabolas = vec![0usize];
    let mut edges = vec![f32::NEG_INFINITY];
    let square = |i: usize| (i * i) as f32;
    for q in 1..f.len() {
        loop {
            let p = *parabolas.last().unwrap();
            let s = ((f[q] + square(q)) - (f[p] + square(p))) / (2 * (q - p)) as f32;
            if s <= *edges.last().unwrap() && parabolas.len() > 1 {
                parabolas.pop();
                edges.pop();
                continue;
            }
            parabolas.push(q);
            edges.push(s);
            break;
        }
    }
    let mut k = 0;
    (0..f.len())
        .map(|q| {
            while k + 1 < edges.len() && edges[k + 1] < q as f32 {
                k += 1;
            }
            let p = parabolas[k];
            (q as f32 - p as f32).powi(2) + f[p]
        })
        .collect()
}

/// Everything about a label that sizes itself to its text.
#[derive(Clone, Debug)]
pub struct Label<'a> {
    pub text: &'a str,
    pub size: f64,
    pub max_width: f64,
    pub padding: (f64, f64),
    pub radius: f64,
    pub color: Rgba,
    pub background: Option<Rgba>,
    pub outline: Option<Outline>,
}

pub fn label(spec: &Label) -> Image {
    with_engine(|engine| render_label(engine, spec))
}

fn render_label(engine: &mut Engine, spec: &Label) -> Image {
    let font = Font {
        family: SYSTEM_FONT,
        weight: 600,
        italic: false,
        size: spec.size,
    };
    let wide = lay_out(
        engine,
        spec.text,
        &font,
        spec.max_width,
        TextAlignment::Left,
    );
    // Centres the lines of a wrapped label within the widest one.
    let laid = lay_out(
        engine,
        spec.text,
        &font,
        wide.width as f64 + 1.0,
        TextAlignment::Center,
    );
    let w = (wide.width as f64 + 1.0 + spec.padding.0 * 2.0)
        .ceil()
        .max(2.0);
    let h = (laid.height as f64 + spec.padding.1 * 2.0)
        .ceil()
        .clamp(2.0, 4096.0);
    let mut image = Image::new(w as usize, h as usize);
    if let Some(background) = spec.background {
        image.fill_round(
            Rect::new(0.0, 0.0, w, h),
            spec.radius,
            premultiplied(background, 1.0),
        );
    }
    let (x, y) = (spec.padding.0 as f32, spec.padding.1 as f32);
    draw(engine, &laid, &mut image, x, y, spec.color, spec.outline);
    image
}

/// Text centred vertically in a box of a fixed size.
#[derive(Clone, Debug)]
pub struct TextBox<'a> {
    pub text: &'a str,
    pub width: usize,
    pub height: usize,
    pub font: Font<'a>,
    pub align: TextAlignment,
    pub color: Rgba,
    pub background: Option<(Rgba, f64)>,
    pub outline: Option<Outline>,
}

pub fn text_box(spec: &TextBox) -> Image {
    let mut image = Image::new(spec.width, spec.height);
    let area = image.bounds();
    if let Some((color, radius)) = spec.background {
        image.fill_round(area, radius, premultiplied(color, 1.0));
    }
    let pad = spec.font.size * 0.18;
    with_engine(|engine| {
        let laid = lay_out(
            engine,
            spec.text,
            &spec.font,
            area.w - 2.0 * pad,
            spec.align,
        );
        let y = (spec.height as f32 - laid.height) / 2.0;
        draw(
            engine,
            &laid,
            &mut image,
            pad as f32,
            y,
            spec.color,
            spec.outline,
        );
    });
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_is_released_after_the_last_lease() {
        let shared = Mutex::new(Weak::new());
        let editor = engine(&shared);
        let export = engine(&shared);
        assert!(Arc::ptr_eq(&editor, &export));
        drop(editor);
        let old = Arc::downgrade(&export);
        assert!(old.upgrade().is_some());
        drop(export);
        assert!(old.upgrade().is_none());
        let reopened = engine(&shared);
        assert!(!old.ptr_eq(&Arc::downgrade(&reopened)));
        assert!(reopened.lock().unwrap().is_none());
    }

    fn ink(image: &Image) -> usize {
        image.px.chunks(4).filter(|p| p[3] > 0).count()
    }

    #[test]
    fn labels_grow_with_their_text_and_wrap() {
        let spec = Label {
            text: "Ctrl Shift S",
            size: 30.0,
            max_width: 1000.0,
            padding: (10.0, 5.0),
            radius: 8.0,
            color: Rgba::WHITE,
            background: Some(Rgba::BLACK),
            outline: None,
        };
        let one = label(&spec);
        assert!(one.w > 100 && one.h > 35, "{}x{}", one.w, one.h);
        let two = label(&Label {
            max_width: 90.0,
            ..spec.clone()
        });
        assert!(two.w < one.w && two.h > one.h);
        assert!(
            ink(&label(&Label {
                background: None,
                text: "こんにちは",
                ..spec
            })) > 100,
            "other scripts fall back"
        );
    }

    #[test]
    fn an_outline_adds_ink_around_the_text() {
        let spec = TextBox {
            text: "Title",
            width: 300,
            height: 100,
            font: Font {
                family: SYSTEM_FONT,
                weight: 700,
                italic: false,
                size: 48.0,
            },
            align: TextAlignment::Center,
            color: Rgba::WHITE,
            background: None,
            outline: None,
        };
        let plain = text_box(&spec);
        let outlined = text_box(&TextBox {
            outline: Some(Outline {
                width: 3.0,
                color: Rgba::BLACK,
            }),
            ..spec
        });
        assert!(ink(&plain) > 500);
        assert!(ink(&outlined) > ink(&plain) * 3 / 2);
        assert!(families().len() > 10);
    }

    #[test]
    fn distances_are_euclidean() {
        let mut ink = Image::new(9, 9);
        ink.px[(4 * 9 + 4) * 4 + 3] = 255;
        let d = distance_to_ink(&ink);
        assert_eq!(d[4 * 9 + 4], 0.0);
        assert!((d[9] - 5.0).abs() < 1e-4);
    }
}
