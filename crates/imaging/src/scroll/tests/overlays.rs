use super::*;

#[test]
fn pointer_mark_over_new_rows_is_repaired_when_underlying_pixels_appear() {
    let frame = |s: i32, hand: bool| {
        draw(H, |b| {
            b.page(s, 0..W);
            b.fill(0, H - 70, W, 70, 38);
            b.fill(22, H - 56, 110, 9, 242);
            b.fill(22, H - 36, 40, 14, 242);
            if hand {
                b.fill(233, H - 100, 14, 26, 0);
                b.fill(236, H - 92, 8, 10, 255);
            } else {
                b.fill(230, H - 100, 20, 26, 0);
                b.fill(234, H - 95, 12, 16, 255);
            }
        })
    };
    let path = [0, 40, 84, 126, 170, 212, 256, 300, 342, 386];
    let mut st = ScrollStitcher::new(frame(0, false)).with_axis(Axis::Vertical);
    for (i, &s) in path.iter().enumerate().skip(1) {
        st.push_with(frame(s, i % 2 == 1), Some([224, H - 106, 32, 38]), false);
    }
    let result = st.finish();
    let total = H + path.last().unwrap();
    assert_eq!(result.height(), total as u32);
    compare(&result, &page(0, total), 0..total - 70 - (386 - 300), 0..W);
}

#[test]
fn a_mouse_pointer_is_not_repeated_down_the_image() {
    let mut st = ScrollStitcher::new(page(0, H)).with_axis(Axis::Vertical);
    for s in [30, 62, 95, 128, 160, 195, 230, 262, 300] {
        st.push_with(
            draw(H, |b| {
                b.page(s, 0..W);
                b.fill(170, 140, 20, 26, 0);
                b.fill(174, 145, 12, 16, 255);
            }),
            Some([164, 134, 32, 38]),
            false,
        );
    }
    identical(&st.finish(), &page(0, H + 300));
}

#[test]
fn pointer_over_sidebar_leaves_feed_untouched() {
    let frame = |s| {
        draw(H, |b| {
            b.page(s, 90..270);
            b.page(0, 0..80);
            if s > 0 {
                b.fill(30, H - 40, 20, 26, 0);
            }
        })
    };
    let mut st = ScrollStitcher::new(frame(0)).with_axis(Axis::Vertical);
    for &s in &POSITIONS[1..] {
        st.push_with(frame(s), Some([24, H - 46, 32, 38]), false);
    }
    let result = st.finish();
    let total = H + POSITIONS.last().unwrap();
    assert_eq!(result.height(), total as u32);
    compare(
        &result,
        &draw(total, |b| b.page(0, 90..270)),
        0..total,
        90..270,
    );
}

#[test]
fn sticky_contents_with_moving_highlight_appear_once() {
    fn contents(b: &mut Bitmap, s: i32) {
        let top = (50 - s).max(0);
        b.clip = top..(top + 130).min(b.h);
        b.fill(0, top + 4.min(s / 90) * 22 + 2, 90, 18, 211);
        b.page(-top, 0..90);
        b.clip = 0..b.h;
    }
    let path = [0, 30, 64, 101, 140, 182, 226, 262, 300, 341, 380, 420];
    let result = stitch(
        &path,
        |b, s| {
            b.page(s, 100..340);
            contents(b, s);
        },
        false,
    );
    let total = H + path.last().unwrap();
    let expected = draw(total, |b| {
        b.page(0, 100..340);
        contents(b, 0);
    });
    assert_eq!(result.height(), total as u32);
    compare(&result, &expected, 0..total, 100..340);
    compare(&result, &expected, 0..180, 0..90);
    compare(&result, &expected, H..total, 0..90);
}

#[test]
fn tall_pinned_panel_and_small_visible_region_do_not_invert_ranges() {
    let frame = |s| {
        draw(H, |b| {
            b.page(s, 0..W);
            b.navbar(40);
            b.fill(0, H - 196, W, 196, 38);
            b.fill(22, H - 176, 160, 10, 242);
            b.fill(22, H - 136, 90, 14, 242);
        })
    };
    let mut st = ScrollStitcher::new(frame(0));
    for s in [20, 44, 66, 90, 112, 136, 160, 182, 206, 230] {
        st.push_with(frame(s), Some([200, 60, 20, 26]), false);
    }
    assert!(st.finish().height() >= H as u32);
}

#[test]
fn raw_mode_preserves_footer_pixels_on_each_step() {
    let frame = |s| {
        draw(H, |b| {
            b.page(s, 0..W);
            b.fill(0, H - 40, W, 40, 38);
            b.fill(20, H - 26, 100, 10, 242);
        })
    };
    let mut st = ScrollStitcher::new(frame(0)).with_pinned_content(false);
    assert_eq!(st.push(frame(120)), Outcome::Appended);
    let result = st.finish();
    assert_eq!(result.height(), (H + 120) as u32);
    assert_eq!(result[(80, H as u32 - 1)], Rgba([38, 38, 38, 255]));
    assert_eq!(result[(80, H as u32 + 119)], Rgba([38, 38, 38, 255]));
}
