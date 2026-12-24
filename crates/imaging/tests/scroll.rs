use image::{Rgba, RgbaImage, imageops};
use winshot_imaging::scroll::{FrameView, validated_vertical_shift};
use winshot_imaging::{Axis, Outcome, ScrollStitcher};

fn content(x: u32, y: u32) -> Rgba<u8> {
    let k = (x as u64 * 32177 + y as u64 * 104729).wrapping_mul(6364136223846793005);
    Rgba([(k >> 56) as u8, (k >> 46) as u8, (k >> 36) as u8, 255])
}

#[test]
fn forward_and_reverse_motion_lock_each_axis_without_pixel_changes() {
    for axis in [Axis::Vertical, Axis::Horizontal] {
        for reverse in [false, true] {
            let document = RgbaImage::from_fn(
                if axis == Axis::Horizontal { 731 } else { 360 },
                if axis == Axis::Vertical { 731 } else { 360 },
                content,
            );
            let viewport = |offset: u32| {
                let start = if reverse { 731 - 300 - offset } else { offset };
                let bounds = if axis == Axis::Vertical {
                    (0, start, 360, 300)
                } else {
                    (start, 0, 300, 360)
                };
                imageops::crop_imm(&document, bounds.0, bounds.1, bounds.2, bounds.3).to_image()
            };
            let mut session = ScrollStitcher::new(viewport(0));
            assert_eq!(session.axis(), None);
            assert_eq!(session.push(viewport(0)), Outcome::NoMovement);
            assert_eq!(session.axis(), None);
            for step in [37, 90, 151, 230, 300, 372, 431] {
                assert_eq!(
                    session.push(viewport(step)),
                    Outcome::Appended,
                    "{axis:?} {reverse} {step}"
                );
                assert_eq!(session.axis(), Some(axis));
                let preview = session.preview(125);
                assert_eq!(preview.width().max(preview.height()), 125);
            }
            assert_eq!(session.appended_strips(), 7);
            assert_eq!(session.dimensions(), document.dimensions());
            assert_eq!(session.preview(1000).as_raw(), document.as_raw());
            let final_image = session.finish();
            assert_eq!(final_image.dimensions(), document.dimensions());
            assert!(final_image == document);
        }
    }
}

#[test]
fn pixel_budget_dimension_change_and_no_match_keep_last_complete_capture() {
    let frame = |offset| RgbaImage::from_fn(173, 160, |x, y| content(x, y + offset));
    let mut s = ScrollStitcher::new(frame(0)).with_pixel_limit(173 * 210);
    assert_eq!(s.push(frame(50)), Outcome::Appended);
    assert_eq!(s.push(RgbaImage::new(100, 170)), Outcome::NoMatch);
    assert_eq!(
        s.push(RgbaImage::from_fn(173, 160, |x, y| content(
            x + 100,
            y + 1000
        ))),
        Outcome::NoMatch
    );
    assert_eq!(s.push(frame(100)), Outcome::LimitReached);
    assert_eq!(s.push(frame(130)), Outcome::LimitReached);
    assert_eq!(s.appended_strips(), 1);
    assert!(s.finish() == RgbaImage::from_fn(173, 210, content));
}

#[test]
fn stationary_rejected_and_final_small_steps_are_safe() {
    let still = RgbaImage::from_pixel(167, 133, Rgba([87, 88, 89, 255]));
    let mut s = ScrollStitcher::new(still.clone());
    assert_eq!(s.push(still.clone()), Outcome::NoMovement);
    assert_eq!(s.push(RgbaImage::new(166, 133)), Outcome::NoMatch);
    assert_eq!(s.preview(256), still);
    assert_eq!(s.finish(), still);
    let frame = |offset| RgbaImage::from_fn(73, 380, |x, y| content(x, y + offset));
    let mut s = ScrollStitcher::new(frame(0));
    assert_eq!(s.push(frame(45)), Outcome::Appended);
    assert_eq!(s.push(frame(47)), Outcome::Pending);
    assert_eq!(s.push(frame(47)), Outcome::Pending);
    assert!(s.finish() == RgbaImage::from_fn(73, 427, content));
}

#[test]
fn no_cross_row_texture_needed_for_an_exact_overlap() {
    let frame = |offset| RgbaImage::from_fn(100, 130, |_, y| content(0, y + offset));
    let mut s = ScrollStitcher::new(frame(0));
    assert_eq!(s.push(frame(48)), Outcome::Appended);
    assert_eq!(s.push(frame(96)), Outcome::Appended);
    assert!(s.finish() == RgbaImage::from_fn(100, 226, |_, y| content(0, y)));
}

#[test]
fn zero_small_and_invalid_pointer_bounds_do_not_corrupt_scroll_state() {
    for (w, h) in [
        (0, 0),
        (1, 1),
        (1, 9),
        (9, 1),
        (5, 5),
        (7, 15),
        (15, 7),
        (16, 16),
        (33, 23),
    ] {
        let first = RgbaImage::from_fn(w, h, content);
        let mut st = ScrollStitcher::new(first);
        for bounds in [
            [-30, -2, 8, 4],
            [i32::MAX, i32::MIN, i32::MAX, 12],
            [0, 0, -7, -1],
            [0, 0, 30, 30],
        ] {
            let frame = RgbaImage::from_fn(w, h, |x, y| content(x, y + 1));
            st.push_with(frame, Some(bounds), false);
            let _ = st.preview(0);
        }
        let output = st.finish();
        assert!(output.width() >= w && output.height() >= h);
    }
}

#[test]
fn raw_frames_check_stride_offsets_and_finite_overlap() {
    let bytes = vec![0; 80 * 4 * 60];
    assert!(FrameView::new(&bytes, 80, 60, 319).is_none());
    assert!(FrameView::new(&bytes, 80, 60, 321).is_none());
    assert!(FrameView::new(&bytes, 80, 60, usize::MAX).is_none());
    assert!(FrameView::new(&bytes, 0, 60, 0).is_none());
    let view = FrameView::new(&bytes, 80, 60, 320).unwrap();
    assert_eq!(view.offset(79, 59), Some(bytes.len() - 4));
    assert_eq!(view.offset(80, 0), None);
    assert_eq!(view.offset(0, 60), None);
    assert_eq!(view.offset(usize::MAX, 0), None);
    let small = FrameView::new(&bytes, 10, 12, 40).unwrap();
    assert_eq!(view.frozen_top_rows(&small, 0), None);
    assert_eq!(view.scrollbar_width(&small), None);
    for v in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        800.0,
        -800.0,
        1e18,
    ] {
        assert_eq!(validated_vertical_shift(v, 800), None);
    }
    for v in [-120.5, 0.0, 120.5] {
        assert_eq!(validated_vertical_shift(v, 800), Some(v));
    }
    assert_eq!(validated_vertical_shift(0.0, 0), None);
}

#[test]
fn header_and_scrollbar_work_with_padded_scanlines_and_noise() {
    for pad in [0, 12, 44] {
        let stride = 320 + pad;
        let page = |s: usize| {
            let mut bytes = vec![s as u8; stride * 60];
            for y in 0..60 {
                for x in 0..80 {
                    let i = y * stride + x * 4;
                    let color = if x >= 72 {
                        if (10 + s..25 + s).contains(&y) {
                            [40; 3]
                        } else {
                            [230; 3]
                        }
                    } else if y < 18 {
                        [10, 20 + u8::from(s != 0), 30]
                    } else {
                        [((y + s) * 37) as u8, ((y + s) * 11) as u8, (x * 5) as u8]
                    };
                    bytes[i..i + 3].copy_from_slice(&color);
                }
            }
            bytes
        };
        let a = page(0);
        let b = page(20);
        let a = FrameView::new(&a, 80, 60, stride).unwrap();
        let b = FrameView::new(&b, 80, 60, stride).unwrap();
        assert_eq!(a.stride(), stride);
        assert_eq!(a.frozen_top_rows(&a, 0), Some(60));
        assert_eq!(b.frozen_top_rows(&a, 10), Some(18));
        assert_eq!(b.frozen_top_rows(&a, 999), Some(18));
        assert!((6..=10).contains(&b.scrollbar_width(&a).unwrap()));
    }
}

#[test]
fn every_color_channel_counts_and_alpha_is_ignored() {
    for channel in 0..4 {
        let a = RgbaImage::from_pixel(80, 40, Rgba([40, 80, 120, 0]));
        let b = RgbaImage::from_fn(80, 40, |x, y| {
            let mut p = a[(x, y)];
            if x >= 74 || y >= 12 {
                p[channel] = 240;
            }
            p
        });
        let c = RgbaImage::from_fn(80, 40, |x, y| {
            let mut p = a[(x, y)];
            if x >= 74 {
                p[channel] = 240;
            }
            p
        });
        let a = FrameView::from_image(&a).unwrap();
        let b = FrameView::from_image(&b).unwrap();
        let c = FrameView::from_image(&c).unwrap();
        assert_eq!(
            b.frozen_top_rows(&a, 6),
            Some(if channel == 3 { 40 } else { 12 })
        );
        assert_eq!(
            c.scrollbar_width(&a),
            Some(if channel == 3 { 0 } else { 6 })
        );
    }
    let a = FrameView::new(&[0; 4], 1, 1, 4).unwrap();
    let b = FrameView::new(&[255; 4], 1, 1, 4).unwrap();
    assert_eq!(a.scrollbar_width(&b), Some(0));
    assert_eq!(a.frozen_top_rows(&b, 0), Some(0));
}
