use super::*;

fn wrap_text() -> Vec<String> {
    let mut words = "asd asdddasdasdas dasd asf sdg asd fgdfsg dfsg dfsg dfg dergsdasd"
        .split(' ')
        .cycle()
        .peekable();
    let mut result = Vec::with_capacity(400);
    for _ in 0..400 {
        let mut line = String::from(words.next().unwrap());
        while line.len() + 1 + words.peek().unwrap().len() <= 51 {
            line.push(' ');
            line.push_str(words.next().unwrap());
        }
        result.push(line);
    }
    result
}

fn repeated_text(b: &mut Bitmap, scroll: i32, intro: i32, lines: &[String]) {
    for line in 0.max(scroll / 24 - 1)..=(scroll + b.h) / 24 + 1 {
        let y = line * 24 - scroll;
        if line < intro {
            let mut seed = row_seed(line);
            let mut x = 12 + rand(&mut seed) % 18;
            while x < W - 40 {
                b.fill(
                    x,
                    y + 6,
                    6 + rand(&mut seed) % 20,
                    12,
                    (rand(&mut seed) % 70) as u8,
                );
                x += 10 + rand(&mut seed) % 30;
            }
        } else {
            for (i, c) in lines[(line - intro) as usize].chars().enumerate() {
                let color = match c {
                    ' ' => continue,
                    'a' => 26,
                    's' => 64,
                    'd' => 13,
                    _ => 102,
                };
                let top = if c == 'd' || c == 'f' { 4 } else { 9 };
                let bottom = if c == 'g' { 22 } else { 18 };
                b.fill(12 + i as i32 * 6, y + top, 4, bottom - top, color);
            }
        }
    }
}

#[test]
fn regular_auto_scroll_keeps_seams_out_of_identical_lines() {
    let lines = wrap_text();
    for step in [170, 150, 202] {
        let path: Vec<_> = (0..12).map(|i| step * i).collect();
        let result = stitch(&path, |b, s| repeated_text(b, s, 0, &lines), true);
        assert!(result.height() > H as u32, "{step}");
        identical(
            &result,
            &draw(result.height() as i32, |b| repeated_text(b, 0, 0, &lines)),
        );
    }
}

#[test]
fn repeated_text_does_not_truncate_steps_after_known_initial_motion() {
    let lines = wrap_text();
    for step in [170, 200, 180, 230] {
        let path: Vec<_> = (0..12).map(|i| step * i).collect();
        let result = stitch(&path, |b, s| repeated_text(b, s, 24, &lines), true);
        let total = H + path.last().unwrap();
        assert_eq!(result.height(), total as u32, "{step}");
        identical(&result, &draw(total, |b| repeated_text(b, 0, 24, &lines)));
    }
}

#[test]
fn faint_dark_border_at_the_window_bottom_appears_once() {
    fn contents(b: &mut Bitmap, s: i32) {
        b.fill(0, 0, W, b.h, 25);
        for row in 0.max(s / 28 - 1)..=(s + b.h) / 28 + 1 {
            let mut seed = row_seed(row);
            let mut x = 12 + rand(&mut seed) % 18;
            while x < W - 30 {
                b.fill(
                    x,
                    row * 28 - s + 9,
                    6 + rand(&mut seed) % 20,
                    10,
                    (120 + rand(&mut seed) % 130) as u8,
                );
                x += 12 + rand(&mut seed) % 30;
            }
        }
        b.fill(0, b.h - 14, W, 14, 23);
        b.fill(0, b.h - 10, W, 2, 149);
        b.fill(0, b.h - 1, W, 1, 115);
    }
    let path: Vec<_> = (0..9).map(|i| i * 30).collect();
    let result = stitch(&path, contents, true);
    let total = H + path.last().unwrap();
    identical(&result, &draw(total, |b| contents(b, 0)));
}

#[test]
fn capture_past_window_bottom_keeps_desktop_pixels_only_at_end() {
    fn contents(b: &mut Bitmap, s: i32) {
        b.processes(s, None);
        b.fill(0, b.h - 40, W, 8, 23);
        b.fill(0, b.h - 32, W, 2, 137);
        b.fill(0, b.h - 30, W, 7, 23);
        b.fill(0, b.h - 23, W, 1, 98);
        for y in b.h - 22..b.h {
            b.fill(0, y, W, 1, (6 + (y - b.h + 22) / 7) as u8);
        }
    }
    let end = 40 * 28 - (H - 40);
    let path: Vec<_> = (0..=end / 30).map(|i| i * 30).chain([end]).collect();
    let result = stitch(&path, contents, true);
    identical(&result, &draw(H + end, |b| contents(b, 0)));
}

#[test]
fn one_changing_value_does_not_scroll_a_list() {
    let list = |busy: bool| {
        sample(0, |b, _| {
            b.fill(0, 0, 400, 320, 25);
            b.fill(10, 14, 120, 12, 204);
            b.fill(300, 14, 60, 12, 153);
            for row in 0..8 {
                let y = 50 + row * 28;
                let last = row == 7;
                b.fill(12, y + 8, 12, 12, 204);
                b.fill(34, y + 9, if last { 150 } else { 110 }, 10, 191);
                b.fill(250, y + 9, 6, 10, 217);
                b.fill(258, y + 9, 8, 10, 217);
                if row == 6 && busy {
                    b.fill(240, y + 9, 26, 10, 153);
                }
                b.fill(300, y + 9, if last { 40 } else { 24 }, 10, 217);
            }
            b.fill(10, 320 - 34, 380, 2, 140);
        })
    };
    let reg = register(&list(true), &list(false), 0, 0, true).unwrap();
    assert_eq!(reg.shift, 0);
}

#[test]
fn known_auto_scroll_prevents_reversal_on_periodic_rows() {
    fn repeating(b: &mut Bitmap, s: i32) {
        for line in s / 24 - 1..=(s + 320) / 24 + 1 {
            let mut seed = row_seed(line.rem_euclid(4) + 11);
            let mut x = 12 + rand(&mut seed) % 20;
            while x < 370 {
                b.fill(
                    x,
                    line * 24 - s + 6,
                    10 + rand(&mut seed) % 30,
                    11,
                    (rand(&mut seed) % 60) as u8,
                );
                x += 16 + rand(&mut seed) % 30;
            }
        }
    }
    let r = register(
        &sample(1000, repeating),
        &sample(1170, repeating),
        0,
        0,
        true,
    )
    .unwrap();
    assert!(r.shift > 0);
    assert_eq!((r.shift - 170).rem_euclid(96), 0);
    let almost = |b: &mut Bitmap, s| b.text(s, 0..400, false, true);
    let r = register(&sample(240, almost), &sample(285, almost), 40, 0, false).unwrap();
    assert_eq!(r.shift, 45);
}
