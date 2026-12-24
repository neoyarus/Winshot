use super::*;
use image::Rgba;

fn line(value: &str, words: &[(&str, Rect)]) -> Line {
    let mut offset = 0;
    let mut bounds = Rect::default();
    let words = words
        .iter()
        .map(|&(part, b)| {
            let start = offset + value[offset..].find(part).unwrap();
            offset = start + part.len();
            bounds = bounds.union(b);
            Word {
                text: part.into(),
                bounds: b,
                start,
            }
        })
        .collect();
    Line {
        text: value.into(),
        words,
        bounds,
    }
}

fn single(word: &str, rect: Rect) -> Line {
    line(word, &[(word, rect)])
}

fn fixture(blobs: &[Rect]) -> RgbaImage {
    RgbaImage::from_fn(280, 120, |x, y| {
        let ink = blobs.iter().any(|area| {
            (area.x..area.right()).contains(&x) && (area.y..area.bottom()).contains(&y)
        });
        if ink {
            Rgba([20, 30, 40, 255])
        } else {
            Rgba([255; 4])
        }
    })
}

#[test]
fn joined_first_letter_extends_sensitive_words() {
    let given = Rect::new(66, 22, 54, 14);
    let actual = Rect::new(58, 22, 7, 14);
    let image = fixture(&[given, actual]);
    let original = single("8.19k", given);
    let region = Rect::new(50, 16, 80, 26);
    let first = combine(
        &image,
        std::slice::from_ref(&original),
        &[region],
        false,
        |_, _| panic!("no crop needed"),
    );
    assert_eq!(first[0].bounds.x, 58);
    assert_eq!(first[0].words[0].bounds.x, 58);
    let complete = combine(&image, &[original], &[region], true, |area, side| {
        assert_eq!(side, Margin::Tight);
        vec![single("48.19k", area)]
    });
    assert_eq!(complete[0].text, "48.19k");
}

#[test]
fn a_gap_requires_its_own_read_and_keeps_intervening_symbols() {
    let lcp = Rect::new(65, 16, 28, 10);
    let dash = Rect::new(98, 16, 8, 10);
    let p50 = Rect::new(112, 16, 29, 10);
    let original = line("LCP -", &[("LCP", lcp), ("-", dash)]);
    let image = fixture(&[lcp, Rect::new(99, 20, 7, 2), p50]);
    let result = combine(
        &image,
        &[original],
        &[Rect::new(50, 10, 100, 22)],
        false,
        |area, side| {
            assert_eq!(side, Margin::NoLeft);
            assert_eq!(area.x, 93);
            vec![single("P50", p50)]
        },
    );
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].bounds.right(), 141);
    assert_eq!(result[0].text, "LCP - P50");
    assert_eq!(result[0].words[2].start, 6);
}

#[test]
fn detached_icon_is_not_redacted_with_a_label() {
    let label = Rect::new(75, 74, 43, 12);
    let icon = Rect::new(50, 70, 17, 21);
    let image = fixture(&[label, icon]);
    let result = combine(
        &image,
        &[single("Media", label)],
        &[Rect::new(44, 68, 80, 24)],
        false,
        |_, side| {
            assert_eq!(side, Margin::NoRight);
            vec![single("OO", icon)]
        },
    );
    assert_eq!(result, [single("Media", label)]);
}

#[test]
fn crop_reads_must_be_inside_the_requested_band() {
    let label = Rect::new(13, 69, 25, 9);
    let image = fixture(&[label]);
    let result = combine(
        &image,
        &[],
        &[Rect::new(11, 66, 29, 15)],
        false,
        |_, side| {
            assert_eq!(side, Margin::Wide);
            vec![
                single("other", Rect::new(12, 58, 28, 8)),
                single("Zurich", label),
            ]
        },
    );
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].text, "Zurich");
}

#[test]
fn tall_letters_join_but_adjacent_rows_do_not() {
    let image = fixture(&[Rect::new(90, 34, 72, 17), Rect::new(90, 55, 72, 16)]);
    let words = single("Overview", Rect::new(90, 38, 72, 10));
    let result = combine(
        &image,
        &[words],
        &[Rect::new(72, 25, 110, 50)],
        false,
        |_, _| vec![],
    );
    assert_eq!(result[0].bounds, Rect::new(90, 34, 72, 17));
}

#[test]
fn symbols_require_word_context_but_digits_are_evidence() {
    for value in ["Media", "EN", "4", "10%"] {
        assert!(is_text(value));
    }
    for value in ["O", "D", "@", "•"] {
        assert!(!is_text(value));
    }
    for value in ["00", "OO", "QD"] {
        assert!(!read_text(value));
    }
    for value in ["100", "80", "0ms", "P50"] {
        assert!(read_text(value));
    }
}

#[test]
fn fit_uses_neighbouring_edges_and_limits_height() {
    let mut source = line(
        "Products page",
        &[
            ("Products", Rect::new(40, 12, 20, 10)),
            ("page", Rect::new(70, 12, 30, 10)),
        ],
    );
    source.bounds = Rect::new(10, 8, 100, 18);
    fit_words(&mut source);
    assert_eq!(source.words[0].bounds, Rect::new(10, 8, 60, 18));
    assert_eq!(source.words[1].bounds, Rect::new(60, 8, 50, 18));
    assert_eq!(source.bounds_for(0..8), Some(source.words[0].bounds));
    let mut tall = single("Total", Rect::new(20, 50, 40, 10));
    tall.bounds = Rect::new(10, 20, 80, 70);
    fit_words(&mut tall);
    assert_eq!(tall.words[0].bounds, Rect::new(10, 50, 80, 10));
}

#[test]
fn reading_order_groups_rows_and_keeps_uncovered_text() {
    let at = |text, x, y| single(text, Rect::new(x, y, 60, 16));
    let lines = vec![
        at("security", 176, 16),
        at("overview", 20, 18),
        at("visits", 10, 62),
        at("traffic", 94, 15),
        at("10%", 108, 61),
    ];
    let result = combine(&fixture(&[]), &lines, &[], true, |_, _| {
        panic!("no detector boxes")
    });
    let text: Vec<_> = result.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(text, ["overview", "traffic", "security", "visits", "10%"]);
}

#[test]
fn ink_walk_stops_at_first_full_gap() {
    assert_eq!(
        walk(
            &[false, false, true, true, false, true, true, true],
            7,
            -1,
            2
        ),
        (2, None)
    );
    assert_eq!(
        walk(
            &[true, true, false, false, false, true, true, true],
            7,
            -1,
            3
        ),
        (5, Some(0))
    );
    assert_eq!(
        walk(
            &[
                true, true, true, false, false, false, true, false, true, true
            ],
            0,
            1,
            3
        ),
        (2, Some(9))
    );
}
