//! COCO person boxes, multi-scale RetinaFace and small-face proposals from
//! YuNet. Detector coordinates stay fractional and may extend beyond a tile
//! until the final projection onto the source image.
use crate::{
    Rect,
    geometry::rectangular_tiles,
    inference::{
        GPU_LARGE, Model, Sessions, bgr_tile, gpu_size, model_available, run, with_model,
        with_models,
    },
    ocr, on_white, resize_visible,
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use ort::session::{Session, SessionOutputs};

const FACE_MEAN: [f32; 3] = [104., 117., 123.];
pub(crate) const CROP_SIZE: usize = 144;
/// A GPU always gets this many crops, the last ones empty.
pub(crate) const GPU_CROPS: usize = 16;
const SMALL_FACE: f32 = 32.;
const SMALL_CONFIDENCE: f32 = 0.9;
pub(crate) const PEOPLE_SIDE: usize = 640;

#[derive(Clone, Copy, Debug)]
struct Candidate {
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    score: f32,
}

impl Candidate {
    fn valid(self) -> bool {
        [self.cx, self.cy, self.w, self.h, self.score]
            .into_iter()
            .all(f32::is_finite)
            && self.w >= 1.
            && self.h >= 1.
    }

    fn map(self, x: f32, y: f32, scale: f32) -> Self {
        Self {
            cx: x + self.cx * scale,
            cy: y + self.cy * scale,
            w: self.w * scale,
            h: self.h * scale,
            ..self
        }
    }

    fn rect(self, (width, height): (u32, u32)) -> Rect {
        Rect::enclosing(
            self.cx - self.w * 0.5,
            self.cy - self.h * 0.5,
            self.cx + self.w * 0.5,
            self.cy + self.h * 0.5,
        )
        .intersect(Rect::new(0, 0, width, height))
    }

    fn overlaps(self, b: Self, face: bool) -> bool {
        fn span(center_a: f32, center_b: f32, size_a: f32, size_b: f32) -> f32 {
            ((size_a + size_b) * 0.5 - (center_a - center_b).abs()).clamp(0., size_a.min(size_b))
        }
        let shared = span(self.cx, b.cx, self.w, b.w) * span(self.cy, b.cy, self.h, b.h);
        let (a1, a2) = (self.w * self.h, b.w * b.h);
        let iou = shared / (a1 + a2 - shared);
        if face {
            iou > 0.4 || shared > 0.6 * a1.min(a2)
        } else {
            iou > 0.45
        }
    }
}

fn suppress(mut candidates: Vec<Candidate>, face: bool) -> Vec<Candidate> {
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut result: Vec<Candidate> = Vec::new();
    for proposal in candidates {
        if proposal.valid() && !result.iter().any(|r| r.overlaps(proposal, face)) {
            result.push(proposal);
        }
    }
    result
}

fn boxes(candidates: Vec<Candidate>, dims: (u32, u32), face: bool) -> Vec<Rect> {
    suppress(candidates, face)
        .into_iter()
        .map(|p| p.rect(dims))
        .filter(|r| r.valid())
        .collect()
}

fn data<'a>(output: &'a SessionOutputs<'_>, name: &str) -> Result<&'a [f32]> {
    let tensor = output
        .get(name)
        .with_context(|| format!("Missing model output {name}."))?;
    Ok(tensor.try_extract_tensor::<f32>()?.1)
}

fn retina_output(
    width: usize,
    height: usize,
    offsets: &[f32],
    scores: &[f32],
    threshold: f32,
) -> Result<Vec<Candidate>> {
    let mut faces = Vec::new();
    let mut i = 0;
    for (stride, sizes) in [(8usize, [16., 32.]), (16, [64., 128.]), (32, [256., 512.])] {
        let (cols, rows) = (width.div_ceil(stride), height.div_ceil(stride));
        let end = i + rows * cols * 2;
        ensure!(
            offsets.len() >= end * 4 && scores.len() >= end * 2,
            "Incomplete RetinaFace output."
        );
        let step = stride as f32;
        for y in 0..rows {
            for x in 0..cols {
                for size in sizes {
                    let score = scores[i * 2 + 1];
                    let raw = &offsets[i * 4..i * 4 + 4];
                    i += 1;
                    if score < threshold {
                        continue;
                    }
                    let face = Candidate {
                        cx: (x as f32 + 0.5) * step + raw[0] * 0.1 * size,
                        cy: (y as f32 + 0.5) * step + raw[1] * 0.1 * size,
                        w: (raw[2] * 0.2).exp() * size,
                        h: (raw[3] * 0.2).exp() * size,
                        score,
                    };
                    if face.valid() {
                        faces.push(face);
                    }
                }
            }
        }
    }
    ensure!(
        offsets.len() == i * 4 && scores.len() == i * 2,
        "Invalid RetinaFace output size."
    );
    Ok(faces)
}

fn grid_box(index: usize, columns: usize, stride: usize, raw: &[f32], score: f32) -> Candidate {
    let step = stride as f32;
    Candidate {
        cx: ((index % columns) as f32 + raw[0]) * step,
        cy: ((index / columns) as f32 + raw[1]) * step,
        w: raw[2].exp() * step,
        h: raw[3].exp() * step,
        score,
    }
}

fn yunet_output(
    stride: usize,
    cols: usize,
    rows: usize,
    classes: &[f32],
    objectness: &[f32],
    raw: &[f32],
) -> Result<Vec<Candidate>> {
    let len = rows * cols;
    ensure!(
        classes.len() >= len && objectness.len() >= len && raw.len() >= len * 4,
        "Incomplete YuNet output."
    );
    let mut found = Vec::new();
    for i in 0..len {
        let score = (classes[i].clamp(0., 1.) * objectness[i].clamp(0., 1.)).sqrt();
        if score < 0.2 {
            continue;
        }
        let face = grid_box(i, cols, stride, &raw[i * 4..], score);
        if face.valid() {
            found.push(face);
        }
    }
    Ok(found)
}

/// Bilinear input at potentially fractional source coordinates. Uncovered
/// samples have zero activation after subtracting the model's BGR means.
fn sample(
    image: &RgbaImage,
    origin: (f32, f32),
    scale: f32,
    output: (usize, usize),
    padded: (usize, usize),
    mean: [f32; 3],
    tensor: &mut [f32],
) {
    let (width, height) = padded;
    let area = width * height;
    let taps = |base: f32, length: usize| -> Vec<_> {
        (0..length)
            .map(|i| {
                let pos = base + (i as f32 + 0.5) / scale - 0.5;
                let x = pos.floor() as i64;
                let weight = pos - x as f32;
                [(x, 1. - weight), (x + 1, weight)]
            })
            .collect()
    };
    let xx = taps(origin.0, output.0);
    let yy = taps(origin.1, output.1);
    for (v, rows) in yy.into_iter().enumerate() {
        for (u, &columns) in xx.iter().enumerate() {
            let i = v * width + u;
            for (y, dy) in rows {
                if y < 0 || y >= image.height() as i64 {
                    continue;
                }
                for (x, dx) in columns {
                    if x < 0 || x >= image.width() as i64 {
                        continue;
                    }
                    let [r, g, b] = on_white(image[(x as u32, y as u32)].0);
                    for (c, value) in [b, g, r].into_iter().enumerate() {
                        tensor[c * area + i] += (value as f32 - mean[c]) * dx * dy;
                    }
                }
            }
        }
    }
}

fn double_tile(image: &RgbaImage, tile: Rect, (width, height): (usize, usize)) -> Vec<f32> {
    let mut input = vec![0.; 3 * width * height];
    let (b, rest) = input.split_at_mut(width * height);
    let (g, r) = rest.split_at_mut(width * height);
    let source_width = image.width() as usize;
    let pixels = image.as_raw().as_chunks::<4>().0;
    let mut rows: [_; 3] = std::array::from_fn(|_| vec![[0_u16; 3]; tile.width as usize * 2]);

    // At 2× the taps are always 1/4 and 3/4. Reuse the horizontal interpolation
    // for both vertical taps and divide by 16 only when writing the tensor.
    let horizontal = |y: u32, row: &mut [[u16; 3]]| {
        if y >= image.height() {
            row.fill([0; 3]);
            return;
        }
        let start = y as usize * source_width;
        let pixels = &pixels[start..start + source_width];
        let read = |x: usize| {
            pixels
                .get(x)
                .map_or([0; 3], |&p| on_white(p).map(u16::from))
        };
        let start = tile.x as usize;
        let (mut left, mut center) = (read(start.wrapping_sub(1)), read(start));
        for (x, pair) in (start + 1..).zip(row.as_chunks_mut::<2>().0) {
            let right = read(x);
            for c in 0..3 {
                pair[0][c] = left[c] + 3 * center[c];
                pair[1][c] = right[c] + 3 * center[c];
            }
            (left, center) = (center, right);
        }
    };
    horizontal(tile.y.wrapping_sub(1), &mut rows[0]);
    horizontal(tile.y, &mut rows[1]);
    for y in 0..tile.height as usize {
        horizontal(tile.y + y as u32 + 1, &mut rows[2]);
        for (offset, neighbor) in [(0, &rows[0]), (1, &rows[2])] {
            let start = (2 * y + offset) * width;
            let span = start..start + neighbor.len();
            let output = b[span.clone()]
                .iter_mut()
                .zip(&mut g[span.clone()])
                .zip(&mut r[span]);
            for (((b, g), r), (&[rr, gg, bb], &[rn, gn, bn])) in
                output.zip(rows[1].iter().zip(neighbor))
            {
                *b = f32::from(3 * bb + bn) * (1. / 16.);
                *g = f32::from(3 * gg + gn) * (1. / 16.);
                *r = f32::from(3 * rr + rn) * (1. / 16.);
            }
        }
        rows.rotate_left(1);
    }
    input
}

fn propose(image: &RgbaImage, session: &mut Session, gpu: bool) -> Result<Vec<Candidate>> {
    let mut proposals = Vec::new();
    let size = if gpu { GPU_LARGE } else { (960, 960) };
    for tile in rectangular_tiles(image.width(), image.height(), size, 64) {
        let output = (tile.width as usize * 2, tile.height as usize * 2);
        let (w, h) = if gpu {
            let (w, h) = gpu_size(tile.width, tile.height);
            (w as usize * 2, h as usize * 2)
        } else {
            (output.0.next_multiple_of(32), output.1.next_multiple_of(32))
        };
        let input = double_tile(image, tile, (w, h));
        let output = run(session, input, 1, w, h)?;
        for stride in [8, 16, 32] {
            let candidates = yunet_output(
                stride,
                w / stride,
                h / stride,
                data(&output, &format!("cls_{stride}"))?,
                data(&output, &format!("obj_{stride}"))?,
                data(&output, &format!("bbox_{stride}"))?,
            )?;
            for face in candidates {
                if face.w.max(face.h) < SMALL_FACE * 2.
                    && (!gpu || face.rect((tile.width * 2, tile.height * 2)).valid())
                {
                    proposals.push(face.map(tile.x as f32, tile.y as f32, 0.5));
                }
            }
        }
    }
    let mut selected = suppress(proposals, true);
    selected.truncate(300);
    Ok(selected)
}

fn confirm(
    image: &RgbaImage,
    session: &mut Session,
    chosen: &[Candidate],
    gpu: bool,
) -> Result<Vec<Candidate>> {
    const INPUT: usize = 3 * CROP_SIZE * CROP_SIZE;
    let mut confirmed = Vec::new();
    for batch in chosen.chunks(if gpu { GPU_CROPS } else { 64 }) {
        let count = if gpu { GPU_CROPS } else { batch.len() };
        let mut inputs = vec![0.0; count * INPUT];
        let mut frames = Vec::new();
        for (&face, tensor) in batch.iter().zip(inputs.as_chunks_mut::<INPUT>().0) {
            let side = 3.0 * face.w.max(face.h).max(4.);
            let (x, y) = (face.cx - side * 0.5, face.cy - side * 0.5);
            let scale = CROP_SIZE as f32 / side;
            let dims = (CROP_SIZE, CROP_SIZE);
            sample(image, (x, y), scale, dims, dims, FACE_MEAN, tensor);
            frames.push((x, y, scale));
        }
        let output = run(session, inputs, count, CROP_SIZE, CROP_SIZE)?;
        let (offsets, scores) = (data(&output, "loc")?, data(&output, "conf")?);
        let (m, n) = (offsets.len() / count, scores.len() / count);
        for (i, (&proposal, (x, y, scale))) in batch.iter().zip(frames).enumerate() {
            let found = retina_output(
                CROP_SIZE,
                CROP_SIZE,
                &offsets[i * m..(i + 1) * m],
                &scores[i * n..(i + 1) * n],
                SMALL_CONFIDENCE,
            )?;
            let best = found
                .into_iter()
                .map(|b| b.map(x, y, scale.recip()))
                .filter(|b| {
                    (b.cx - proposal.cx).abs() * 2. <= proposal.w
                        && (b.cy - proposal.cy).abs() * 2. <= proposal.h
                })
                .max_by(|a, b| a.score.total_cmp(&b.score));
            confirmed.extend(best);
        }
    }
    Ok(confirmed)
}

fn find(
    image: &RgbaImage,
    session: &mut Session,
    candidates: &[Candidate],
    gpu: bool,
) -> Result<Vec<Rect>> {
    let mut results = Vec::new();
    let mut ratio = 1_f32;
    loop {
        let w = (image.width() as f32 / ratio).round().max(1.) as u32;
        let h = (image.height() as f32 / ratio).round().max(1.) as u32;
        let resized;
        let level = if ratio == 1. {
            image
        } else {
            resized = resize_visible(image, w, h);
            &resized
        };
        let size = if gpu { GPU_LARGE } else { (1920, 1920) };
        for tile in rectangular_tiles(w, h, size, 400) {
            let (width, height) = if gpu {
                gpu_size(tile.width, tile.height)
            } else {
                (tile.width.max(32), tile.height.max(32))
            };
            let (width, height) = (width as usize, height as usize);
            let input = bgr_tile(level, tile, (width, height), FACE_MEAN, 1.);
            let output = run(session, input, 1, width, height)?;
            let faces = retina_output(
                width,
                height,
                data(&output, "loc")?,
                data(&output, "conf")?,
                0.85,
            )?;
            results.extend(
                faces
                    .into_iter()
                    .filter(|b| !gpu || b.rect((tile.width, tile.height)).valid())
                    .map(|b| b.map(tile.x as f32 * ratio, tile.y as f32 * ratio, ratio))
                    .filter(|b| b.w.max(b.h) >= SMALL_FACE || b.score >= SMALL_CONFIDENCE),
            );
        }
        if w.max(h) <= 640 {
            break;
        }
        ratio *= 2.;
    }
    results.extend(confirm(image, session, candidates, gpu)?);
    Ok(boxes(results, image.dimensions(), true))
}

pub(crate) fn detect(image: &RgbaImage) -> Result<Vec<Rect>> {
    if !model_available(Model::Faces) {
        return ocr::windows_faces(image);
    }
    with_models(Model::Faces, |sessions, gpu| search(image, sessions, gpu))
        .or_else(|error| ocr::windows_faces(image).context(error))
}

pub(crate) fn search(image: &RgbaImage, sessions: &mut Sessions, gpu: bool) -> Result<Vec<Rect>> {
    let small = match sessions
        .small_faces
        .as_mut()
        .map(|s| propose(image, s, gpu))
    {
        Some(Ok(proposals)) => proposals,
        Some(Err(error)) if gpu => return Err(error),
        _ => Vec::new(),
    };
    find(image, &mut sessions.main, &small, gpu)
}

fn person_boxes(prediction: &[f32], scale: f32, dims: (u32, u32)) -> Result<Vec<Rect>> {
    const COLUMNS: usize = 85; // center offsets, log sizes, objectness, 80 class scores
    ensure!(
        prediction.len() == 8400 * COLUMNS,
        "Invalid YOLOX output size."
    );
    let mut proposals = Vec::new();
    let mut row = 0;
    for stride in [8, 16, 32] {
        let cols = 640 / stride;
        for index in 0..cols * cols {
            let raw = &prediction[row * COLUMNS..];
            row += 1;
            let score = raw[4] * raw[5];
            if score >= 0.2 {
                let p = grid_box(index, cols, stride, raw, score).map(0., 0., scale.recip());
                if p.valid() && p.rect(dims).valid() {
                    proposals.push(p);
                }
            }
        }
    }
    Ok(boxes(proposals, dims, false))
}

fn add_faces(people: &mut Vec<Rect>, faces: Vec<Rect>, dims: (u32, u32)) {
    let count = people.len();
    for face in faces {
        if !face.valid()
            || people[..count]
                .iter()
                .any(|&p| p.intersect(face).area() as f64 >= face.area() as f64 * 0.6)
        {
            continue;
        }
        let shoulders = Rect::edges(
            face.x.saturating_sub(face.width),
            face.y.saturating_sub(face.height.div_ceil(2)),
            face.right().saturating_add(face.width).min(dims.0),
            face.bottom()
                .saturating_add(face.height.saturating_mul(2))
                .min(dims.1),
        );
        if shoulders.valid() {
            people.push(shoulders);
        }
    }
}

pub(crate) fn people(image: &RgbaImage) -> Result<Vec<Rect>> {
    const SIDE: usize = PEOPLE_SIDE;
    let mut people = with_model(Model::People, |session, _| {
        let scale = SIDE as f32 / image.width().max(image.height()) as f32;
        let dim = |v| ((v as f32 * scale) as u32).clamp(1, SIDE as u32);
        let (width, height) = (dim(image.width()), dim(image.height()));
        let resized = resize_visible(image, width, height);
        let mut input = vec![114.; 3 * SIDE * SIDE];
        for (x, y, pixel) in resized.enumerate_pixels() {
            let [r, g, b] = on_white(pixel.0);
            for (c, v) in [b, g, r].into_iter().enumerate() {
                input[c * SIDE * SIDE + y as usize * SIDE + x as usize] = v as f32;
            }
        }
        let output = run(session, input, 1, SIDE, SIDE)?;
        person_boxes(
            output[0].try_extract_tensor::<f32>()?.1,
            scale,
            image.dimensions(),
        )
    })?;
    if let Ok(faces) = detect(image) {
        add_faces(&mut people, faces, image.dimensions());
    }
    Ok(people)
}

#[cfg(test)]
mod tests;
