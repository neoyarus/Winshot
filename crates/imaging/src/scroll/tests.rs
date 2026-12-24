//! Deterministic pixel fixtures matching Winshot's original test pages.
mod lists;
mod overlays;
use super::*;
use features::Samples;
use image::{Rgba, RgbaImage};
use matcher::{Registration, register};

#[test]
fn a_late_footer_cannot_overrun_the_pixel_budget() {
    let img = std::sync::Arc::new(RgbaImage::new(100, 200));
    let mut capture = assembly::Assembly::new(img.clone(), true, 100 * 215);
    let mut movement = Registration {
        shift: 5,
        ..Default::default()
    };
    assert_eq!(capture.add(&img, &img, &movement, None), Some(true));
    movement.bottom = 50;
    assert_eq!(capture.add(&img, &img, &movement, None), Some(true));
    assert_eq!(capture.add(&img, &img, &movement, None), None);
    assert_eq!(capture.finish(&img).height(), 210);
}

const W: i32 = 360;
const H: i32 = 300;
const POSITIONS: &[i32] = &[0, 37, 90, 151, 230, 300, 372];

fn rand(seed: &mut u64) -> i32 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 33) as i32
}
fn row_seed(row: i32) -> u64 {
    let mut seed = row as u64;
    rand(&mut seed);
    seed
}

struct Bitmap {
    img: RgbaImage,
    w: i32,
    h: i32,
    clip: Range<i32>,
}
impl Bitmap {
    fn new(w: i32, h: i32) -> Self {
        Self {
            img: RgbaImage::from_pixel(w as u32, h as u32, Rgba([255; 4])),
            w,
            h,
            clip: 0..h,
        }
    }
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        let row_start = x.clamp(0, self.w);
        let row_end = (x + w).clamp(0, self.w);
        if row_start >= row_end {
            return;
        }
        for j in y.max(self.clip.start)..(y + h).min(self.clip.end) {
            let base = j * self.w;
            self.img.as_mut().as_chunks_mut::<4>().0
                [(base + row_start) as usize..(base + row_end) as usize]
                .fill([color, color, color, 255]);
        }
    }
    fn navbar(&mut self, height: i32) {
        for p in self.img.as_mut().as_chunks_mut::<4>().0[..(self.w * height) as usize].iter_mut() {
            for (c, base) in p.iter_mut().zip([20, 20, 41]) {
                *c = (*c as f32 * 0.4 + base as f32 * 0.6).round() as u8;
            }
        }
    }
    fn page(&mut self, scroll: i32, area: Range<i32>) {
        for row in 0.max(scroll / 22 - 1)..=(scroll + self.h) / 22 + 1 {
            let mut seed = row_seed(row);
            let mut x = area.start + 10 + rand(&mut seed) % 18;
            while x < area.end - 24 {
                let width = 8 + rand(&mut seed) % 36;
                self.fill(
                    x,
                    row * 22 - scroll + 5,
                    width.min(area.end - 10 - x),
                    10,
                    (rand(&mut seed) % 70) as u8,
                );
                x += width + 5 + rand(&mut seed) % 9;
            }
        }
    }
    fn text(&mut self, scroll: i32, area: Range<i32>, sparse: bool, repetitive: bool) {
        for row in 0.max(scroll / 24 - 1)..=(scroll + self.h) / 24 + 1 {
            if sparse && row % 4 != 0 {
                continue;
            }
            let mut seed = row_seed(if repetitive { 7 } else { row });
            let y = row * 24 - scroll;
            let mut x = area.start + 12 + if repetitive { 0 } else { rand(&mut seed) % 20 };
            while x < area.end - 30 {
                let w = 10 + rand(&mut seed) % 40;
                self.fill(
                    x,
                    y + 6,
                    w.min(area.end - 12 - x),
                    11,
                    (rand(&mut seed) % 60) as u8,
                );
                x += w + 6 + rand(&mut seed) % 10;
            }
            if repetitive {
                self.fill(area.end - 28, y + 6, 4 + row % 16, 11, 26);
            }
        }
    }
    fn video(&mut self, top: i32, h: i32, cols: Range<i32>, moment: i32) {
        let mut seed = (moment as u64)
            .wrapping_mul(2862933555777941757)
            .wrapping_add(3037000493);
        for y in (0..h).step_by(8) {
            for x in cols.clone().step_by(8) {
                rand(&mut seed);
                self.fill(x, top + y, 8, 8, (seed >> 56) as u8);
            }
        }
    }
    fn processes(&mut self, scroll: i32, pointer: Option<i32>) {
        self.fill(0, 0, self.w, self.h, 25);
        for row in 0.max(scroll / 28 - 1)..=39.min((scroll + self.h) / 28 + 1) {
            let y = row * 28 - scroll;
            if pointer.is_some_and(|p| (y..y + 28).contains(&p)) {
                self.fill(0, y, self.w, 28, 45);
            }
            let mut seed = row_seed(if !(6..37).contains(&row) { row + 1 } else { 0 });
            self.fill(12, y + 8, 12, 12, 204);
            let mut x = 34 + rand(&mut seed) % 10;
            while x < 200 {
                self.fill(
                    x,
                    y + 9,
                    5 + rand(&mut seed) % 14,
                    10,
                    (150 + rand(&mut seed) % 100) as u8,
                );
                x += 10 + rand(&mut seed) % 24;
            }
            self.fill(250, y + 9, 10 + rand(&mut seed) % 30, 10, 217);
            self.fill(310, y + 9, 24, 10, 217);
        }
    }
}

fn draw(h: i32, paint: impl FnOnce(&mut Bitmap)) -> RgbaImage {
    let mut b = Bitmap::new(W, h);
    paint(&mut b);
    b.img
}

fn page(scroll: i32, h: i32) -> RgbaImage {
    draw(h, |b| b.page(scroll, 0..W))
}

fn stitch(path: &[i32], paint: impl Fn(&mut Bitmap, i32), forward: bool) -> RgbaImage {
    let frame = |s| draw(H, |b| paint(b, s));
    let mut st = ScrollStitcher::new(frame(path[0])).with_axis(Axis::Vertical);
    for &s in &path[1..] {
        st.push_with(frame(s), None, forward);
    }
    st.finish()
}

fn compare(actual: &RgbaImage, expected: &RgbaImage, rows: Range<i32>, cols: Range<i32>) {
    assert_eq!(actual.width(), expected.width());
    let width = actual.width() as i32;
    let mut bad = vec![];
    for y in rows {
        let range = 4 * ((y * width + cols.start) as usize)..4 * ((y * width + cols.end) as usize);
        if actual.as_raw()[range.clone()] != expected.as_raw()[range] {
            bad.push(y);
        }
    }
    assert!(
        bad.is_empty(),
        "{} rows differ, first {:?}, last {:?}",
        bad.len(),
        bad.first(),
        bad.last()
    );
}

fn identical(actual: &RgbaImage, expected: &RgbaImage) {
    assert_eq!(actual.dimensions(), expected.dimensions());
    compare(
        actual,
        expected,
        0..actual.height() as i32,
        0..actual.width() as i32,
    );
}

fn sample(scroll: i32, draw: impl Fn(&mut Bitmap, i32)) -> Samples {
    let mut b = Bitmap::new(400, 320);
    draw(&mut b, scroll);
    Samples::new(&b.img, Axis::Vertical, None)
}

fn measure(from: i32, to: i32, draw: impl Fn(&mut Bitmap, i32)) -> Registration {
    register(&sample(from, &draw), &sample(to, &draw), 0, 0, false).expect("match")
}

fn full(b: &mut Bitmap, s: i32) {
    b.text(s, 0..400, false, false);
}

#[test]
fn plain_shift_and_no_movement() {
    for shift in [0, 7, 40, 121, 200, -60] {
        let r = measure(300, 300 + shift, full);
        assert_eq!(r.shift, shift);
        assert!(r.fixed.is_empty() && r.dynamic.is_empty());
        assert_eq!(r.bottom, 0);
    }
}
#[test]
fn unrelated_frames_rejected() {
    let prev = sample(100, full);
    let other = sample(0, |b, s| b.text(s, 0..400, false, true));
    assert!(register(&prev, &other, 0, 0, false).is_none());
}
#[test]
fn stationary_and_slower_panels_are_detected() {
    let r = measure(200, 290, |b, s| {
        b.text(s, 100..300, false, false);
        b.text(0, 0..90, false, false);
        b.text(1000, 310..400, false, false);
    });
    assert_eq!(r.shift, 90);
    assert_eq!(r.fixed.len(), 2, "{r:?}");
    assert!(r.fixed[0].start <= 14 && (70..=112).contains(&r.fixed[0].end));
    assert!((300..=330).contains(&r.fixed[1].start) && r.fixed[1].end >= 386);
    let r = measure(300, 360, |b, s| {
        b.text(s, 0..280, false, false);
        b.text(1000 + s / 3, 290..400, false, false);
    });
    assert_eq!(r.shift, 60);
    assert!(
        r.fixed.iter().any(|r| r.start <= 305 && r.end >= 380),
        "{r:?}"
    );
    assert!(r.fixed.iter().all(|r| r.start >= 250));
    let r = measure(100, 244, |b, s| {
        b.text(s, 170..400, false, false);
        b.text(500 + s / 6, 0..160, false, false);
    });
    assert_eq!(r.shift, 144);
    assert!(r.fixed.iter().any(|r| r.start <= 20) && r.fixed.iter().any(|r| r.end >= 140));
    assert!(r.fixed.iter().all(|r| r.end <= 185));
}
#[test]
fn changing_video_is_located_and_does_not_pull_registration() {
    let r = measure(300, 352, |b, s| {
        full(b, s);
        b.video(400 - s, 160, 60..340, s);
    });
    assert_eq!(r.shift, 52);
    assert_eq!(r.dynamic.len(), 1);
    let rect = r.dynamic[0];
    assert!(
        rect.x0 <= 110 && rect.x1 >= 290 && rect.y0 <= 56 && rect.y1 >= 196,
        "{r:?}"
    );
}
#[test]
fn fixed_gradient_behind_sparse_text_cancels() {
    let r = measure(600, 680, |b, s| {
        for (x, y, p) in b.img.enumerate_pixels_mut() {
            let t = (y as f32 + 0.5) / 320.0;
            let _ = x;
            *p = Rgba([
                ((0.12 + 0.57 * t) * 255.0).round() as u8,
                ((0.24 + 0.18 * t) * 255.0).round() as u8,
                ((0.45 + 0.25 * t) * 255.0).round() as u8,
                255,
            ]);
        }
        b.text(s, 0..400, true, false);
    });
    assert_eq!(r.shift, 80);
}
#[test]
fn flat_graphics_and_repeated_letters_are_not_pinned() {
    let graphic = measure(300, 312, |b, s| {
        full(b, s);
        b.fill(20, 500 - s, 360, 300, 114);
        for (i, x) in [40, 120, 200, 280].into_iter().enumerate() {
            b.fill(x, 530 - s + 50 * i as i32, 60, 70, 200);
        }
    });
    assert_eq!(graphic.shift, 12);
    assert!(graphic.bottom <= 32, "{graphic:?}");
    let letters = measure(240, 408, |b, s| {
        full(b, s);
        for line in s / 24 - 1..=(s + 320) / 24 + 1 {
            for x in [60, 140, 260] {
                b.fill(x, line * 24 - s + 18, 6, 4, 51);
            }
        }
    });
    assert_eq!(letters.shift, 168);
    assert!(letters.bottom <= 16);
}
#[test]
fn pinned_panels_are_distinct_from_sidebars() {
    let r = measure(300, 370, |b, s| {
        full(b, s);
        b.fill(10, 250, 180, 60, 38);
        b.fill(24, 262, 120, 10, 242);
        b.fill(24, 284, 40, 14, 242);
    });
    assert_eq!(r.shift, 70);
    assert!((70..=208).contains(&r.bottom), "{r:?}");
    let r = measure(300, 350, |b, s| {
        full(b, s);
        b.fill(0, 250, 400, 70, 33);
        b.fill(30, 290, 200, 10, 255);
    });
    assert_eq!(r.shift, 50);
    assert!(r.bottom >= 70);
    let r = measure(300, 370, |b, s| {
        b.text(s, 0..300, false, false);
        b.text(0, 310..400, false, false);
    });
    assert_eq!(r.shift, 70);
    assert_eq!(r.bottom, 0);
}
#[test]
fn plain_translucent_header_and_backtracking() {
    for path in [
        POSITIONS,
        &[0, 80, 160, 100, 40, 120, 200, 280],
        &[0, 90, 180, 188, 188, 188],
    ] {
        let total = H + path.last().unwrap();
        let stitched = stitch(path, |b, s| b.page(s, 0..W), false);
        identical(&stitched, &page(0, total));
    }
    let total = H + POSITIONS.last().unwrap();
    let result = stitch(
        POSITIONS,
        |b, s| {
            b.page(s, 0..W);
            b.navbar(40);
        },
        false,
    );
    assert_eq!(result.height(), total as u32);
    compare(&result, &page(0, total), 40..total, 0..W);
}
#[test]
fn border_and_floating_box_appear_once() {
    let total = H + POSITIONS.last().unwrap();
    fn paint(b: &mut Bitmap, s: i32, box_only: bool) {
        b.page(s, 0..W);
        if box_only {
            b.fill(10, b.h - 70, 170, 56, 38);
            b.fill(22, b.h - 58, 110, 9, 242);
            b.fill(22, b.h - 38, 40, 14, 242);
        } else {
            b.fill(0, b.h - 2, W, 2, 161);
        }
    }
    for flag in [true, false] {
        let output = stitch(POSITIONS, |b, s| paint(b, s, flag), !flag);
        identical(&output, &draw(total, |b| paint(b, 0, flag)));
    }
}
#[test]
fn long_capture_through_hovered_identical_process_rows() {
    let end = 40 * 28 - H;
    let path: Vec<_> = (0..=end / 30).map(|i| i * 30).chain([end; 4]).collect();
    for hover in [None, Some(H / 2)] {
        let frame = |s| draw(H, |b| b.processes(s, hover));
        let mut st = ScrollStitcher::new(frame(0)).with_axis(Axis::Vertical);
        for &p in &path[1..] {
            st.push_with(frame(p), hover.map(|y| [0, y - 28, W, 56]), true);
        }
        let result = st.finish();
        let expected = draw(40 * 28, |b| b.processes(0, None));
        assert_eq!(result.height(), expected.height(), "{hover:?}");
        compare(
            &result,
            &expected,
            if hover.is_some() { H } else { 0 }..40 * 28,
            0..W,
        );
    }
}
#[test]
fn original_scroll_selftest_preserves_both_frozen_bands_and_all_content() {
    // The WPF ScrollCapturePreviewPanel.CheckStitch fixture, including the
    // sidebar's solid continuation below the first 300-pixel viewport.
    let total = H + POSITIONS.last().unwrap();
    let mut expected = draw(total, |bitmap| {
        bitmap.page(0, 90..350);
        bitmap.clip.end = H - 21;
        bitmap.page(0, 0..80);
    });
    for (x, y, p) in expected.enumerate_pixels_mut() {
        let tint = |rgb: [u8; 3]| {
            let [r, g, b] = rgb.map(|c| c + p[0]);
            [r, g, b, 255]
        };
        p.0 = match (x, y) {
            (16..84, 11..23) => [185, 215, 254, 255],
            (225..268 | 282..337, 13..21) => [255; 4],
            (_, 0..34) => [32, 40, 58, 255],
            (0..90, _) if p[0] == 255 => [241, 243, 247, 255],
            (0..90, _) => tint([39, 55, 85]),
            _ if p[0] == 255 => [255; 4],
            _ => tint([22, 28, 39]),
        };
    }
    let frame = |offset: i32| {
        RgbaImage::from_fn(W as u32, H as u32, |x, y| {
            expected[(
                x,
                if x < 90 || y < 34 {
                    y
                } else {
                    y + offset as u32
                },
            )]
        })
    };
    let mut session = ScrollStitcher::new(frame(0));
    for &offset in &POSITIONS[1..] {
        assert_eq!(session.push(frame(offset)), Outcome::Appended);
    }
    identical(&session.finish(), &expected);
}

#[test]
fn sidebar_fills_below_but_feed_keeps_all_its_pixels() {
    let result = stitch(
        POSITIONS,
        |b, s| {
            b.page(s, 90..270);
            b.page(0, 0..80);
            b.page(0, 280..360);
        },
        false,
    );
    let total = H + POSITIONS.last().unwrap();
    assert_eq!(result.height(), total as u32);
    let expected = draw(total, |b| b.page(0, 90..270));
    compare(&result, &expected, 0..total, 90..270);
    compare(&result, &expected, H..total, 0..60);
}
#[test]
fn moving_video_is_repaired_from_one_frame() {
    let path = &[0, 40, 85, 130, 170, 215, 260, 300];
    let result = stitch(
        path,
        |b, s| {
            b.page(s, 0..W);
            b.video(330 - s, 120, 60..300, s);
        },
        false,
    );
    let total = H + path.last().unwrap();
    assert_eq!(result.height(), total as u32);
    let moments = path
        .iter()
        .filter(|&&s| {
            let expected = draw(total, |b| b.video(330, 120, 60..300, s));
            (338..442).all(|y| (68..292).all(|x| expected[(x, y)] == result[(x, y)]))
        })
        .count();
    assert_eq!(moments, 1);
    compare(&result, &page(0, total), 0..310, 0..W);
    compare(&result, &page(0, total), 470..total, 0..W);
}
#[test]
fn sliding_box_only_at_end() {
    let mut st = ScrollStitcher::new(page(0, H)).with_axis(Axis::Vertical);
    let path = [0, 30, 62, 95, 128, 160, 195, 230, 262, 300, 333, 370];
    for (position, rise) in path
        .iter()
        .zip([0, 25, 50, 75, 100, 100, 100, 100, 100, 100, 100, 100])
        .skip(1)
    {
        st.push(draw(H, |b| {
            b.page(*position, 0..W);
            let top = H - rise;
            b.fill(160, top, 190, 90, 31);
            b.fill(172, top + 14, 150, 9, 242);
            b.fill(172, top + 34, 120, 9, 242);
            b.fill(172, top + 60, 60, 16, 242);
        }));
    }
    let result = st.finish();
    let total = H + path.last().unwrap();
    assert_eq!(result.height(), total as u32);
    compare(&result, &page(0, total), 0..total - 100, 150..W);
}
