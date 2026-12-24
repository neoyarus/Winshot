//! Every kind of annotation on one page, checked pixel by pixel where it matters and saved to look at.

mod harness;

use harness::{difference, page, save};
use image::{Rgba, RgbaImage};
use winshot_canvas::*;

fn add(
    canvas: &mut Canvas,
    tool: Tool,
    from: (f64, f64),
    to: (f64, f64),
    color: Color,
    change: impl FnOnce(&mut Annotation),
) {
    let mut a = Annotation::new(tool, pt(from.0, from.1), pt(to.0, to.1), color, 4.0);
    change(&mut a);
    canvas.add(a);
}

fn sheet() -> Canvas {
    let mut c = Canvas::with_scale(page(1410, 1020), 1.5);
    let c1 = &mut c;
    let (blue, purple) = (Color::rgb(27, 95, 186), Color::rgb(111, 55, 174));
    for style in ArrowStyle::ALL {
        let x = 29.0 + *style as i32 as f64 * 150.0;
        add(c1, Tool::Arrow, (x, 62.0), (x + 112.0, 38.0), Color::RED.with_alpha(0.8), |a| {
            a.arrow_style = *style;
            a.arrow_reversed = *style == ArrowStyle::Tail;
            a.random_seed = 73;
            if *style == ArrowStyle::Open {
                a.line_style = LineStyle::Dashed;
            }
            if matches!(style, ArrowStyle::Double | ArrowStyle::Sketchy) {
                a.outline_color = Some(Color::WHITE);
            }
            if matches!(style, ArrowStyle::Thick | ArrowStyle::Double) {
                a.anchors = Some(vec![a.start, pt(x + 47.0, 87.0), a.end]);
            }
            if *style == ArrowStyle::Sketchy {
                a.control = Some(pt(x + 46.0, 85.0));
            }
        });
    }
    for style in LineStyle::ALL {
        let x = 31.0 + *style as i32 as f64 * 160.0;
        add(c1, Tool::Line, (x, 133.0), (x + 120.0, 123.0), blue, |a| {
            a.line_style = *style;
            a.control = Some(pt(x + 43.0, 165.0));
        });
    }
    add(c1, Tool::Pencil, (525.0, 136.0), (690.0, 139.0), purple.with_alpha(0.82), |a| {
        a.stroke_width = 9.0;
        let xs = [525.0, 545.0, 565.0, 580.0, 600.0, 625.0, 650.0, 690.0];
        let ys = [136.0, 122.0, 130.0, 155.0, 156.0, 130.0, 121.0, 139.0];
        a.points = Some(xs.iter().zip(ys).map(|(x, y)| pt(*x, y)).collect());
        a.pressures = Some(vec![0.1, 0.2, 0.4, 1.0, 0.8, 0.7, 0.4, 0.2]);
    });
    add(c1, Tool::Marker, (732.0, 143.0), (897.0, 138.0), Color::YELLOW, |a| {
        a.points = Some(vec![pt(732.0, 143.0), pt(767.0, 133.0), pt(828.0, 142.0), pt(897.0, 138.0)]);
    });
    for fill in RectFill::ALL {
        let x = 35.0 + *fill as i32 as f64 * 142.0;
        let outline = *fill == RectFill::Stroke;
        add(c1, Tool::Rectangle, (x, 190.0), (x + 104.0, 243.0), purple, |a| {
            a.fill = *fill;
            a.corner_radius = if outline { 0.0 } else { 12.0 };
            a.rotation = if *fill == RectFill::StrokeAndFill { -0.21 } else { 0.0 };
            a.line_style = if outline { LineStyle::Dotted } else { LineStyle::Solid };
        });
        add(c1, Tool::Ellipse, (x + 450.0, 190.0), (x + 554.0, 243.0), blue, |a| {
            a.fill = *fill;
            a.rotation = if *fill == RectFill::StrokeAndFill { 0.31 } else { 0.0 };
            a.line_style = if outline { LineStyle::Dashed } else { LineStyle::Solid };
        });
    }
    add(c1, Tool::Text, (48.0, 282.0), (267.0, 331.0), Color::WHITE, |a| {
        let run = |text: &str, size, bold, italic, color| TextRun {
            text: text.into(),
            style: TextStyle {
                font_size: Some(size),
                bold,
                italic,
                underline: italic,
                color: Some(color),
                ..Default::default()
            },
        };
        a.rich_text = Some(RichText {
            runs: vec![
                run("Rich", 26.0, true, false, Color::WHITE),
                run(" text 🎯 שלום", 23.0, false, true, Color::YELLOW),
            ],
            align: TextAlign::Left,
        });
        a.text_rect = Some(Rect::new(48.0, 282.0, 219.0, 49.0));
        a.rotation = -0.08;
        a.font_size = 23.0;
        a.text_background = Some(purple.with_alpha(0.7));
        a.text_outline = Some(Color::WHITE);
        a.text_stroke = Some(Color::BLACK);
    });
    add(c1, Tool::Number, (326.0, 306.0), (401.0, 286.0), Color::RED, |a| {
        (a.number, a.number_format, a.outline_color) = (Some(14), NumberFormat::Roman, Some(Color::WHITE));
    });
    add(c1, Tool::Stamp, (449.0, 260.0), (529.0, 340.0), Color::WHITE, |a| {
        a.stamp = Some(emoji_image("👉", 256).into());
    });
    add(c1, Tool::TranslateOverlay, (563.0, 282.0), (686.0, 326.0), Color::WHITE, |a| {
        (a.text, a.font_size) = (Some("Translated text".into()), 16.0);
    });
    add(c1, Tool::Measure, (707.0, 356.0), (889.0, 343.0), purple, |a| {
        a.calibration = Some(MeasureCalibration { points_per_unit: 25.0, unit: MeasureUnit::Centimeters });
    });
    add(c1, Tool::Measure, (920.0, 200.0), (920.0, 300.0), Color::GREEN, |_| {});
    for mode in CensorMode::ALL {
        let x = 48.0 + 150.0 * *mode as i32 as f64;
        add(c1, Tool::Pixelate, (x, 416.0), (x + 92.0, 466.0), Color::rgb(47, 79, 79), |a| a.censor_mode = *mode);
    }
    add(c1, Tool::Loupe, (726.0, 449.0), (840.0, 563.0), Color::RED, |a| {
        a.loupe_source = Some(Rect::new(651.0, 397.0, 57.0, 57.0));
        (a.loupe_outline, a.outline_color) = (true, Some(Color::RED));
    });
    add(c1, Tool::Loupe, (560.0, 520.0), (680.0, 640.0), Color::RED, |_| {});
    for (from, to) in [((70.0, 563.0), (205.0, 618.0)), ((166.0, 585.0), (259.0, 631.0))] {
        add(c1, Tool::Highlight, from, to, Color::BLACK, |a| a.line_style = LineStyle::Dashed);
    }
    c
}

#[test]
fn everything_draws_and_survives_saving() {
    let c = sheet();
    let image = c.render();
    save(&image, "sheet.png");
    save(c.base(), "sheet-base.png");
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("canvas-tests");
    std::fs::write(folder.join("sheet.json"), c.annotations_json().unwrap().to_string()).unwrap();
    let mut restored = Canvas::with_scale(page(1410, 1020), 1.5);
    restored.load_annotations(c.annotations_json().unwrap()).unwrap();
    let again = restored.render();
    let worst = image.pixels().zip(again.pixels()).map(|(a, b)| difference(a, b)).max().unwrap();
    assert!(worst <= 1, "a saved sheet looks the same, but differs by {worst}");
    // Dimmed outside the spotlights, bright inside both and where they overlap.
    let (base, at) = (c.base().clone(), |x: f64, y: f64| ((x * 1.5) as u32, (y * 1.5) as u32));
    let plain = |i: &RgbaImage, (x, y): (u32, u32)| *i.get_pixel(x, y);
    for p in [at(100.0, 580.0), at(180.0, 600.0), at(240.0, 610.0)] {
        assert_eq!(plain(&image, p), plain(&base, p));
    }
    let p = at(300.0, 660.0);
    assert!((plain(&image, p)[1] as f64 - plain(&base, p)[1] as f64 * 0.45).abs() < 3.0);
}

#[test]
fn censors_hide_every_pixel_under_them() {
    // Left half white, right half black, and a secret in the censored part.
    let secret = RgbaImage::from_fn(200, 120, |x, y| {
        let inside = (60..140).contains(&x) && (40..80).contains(&y);
        Rgba(if inside && (x * 7 + y * 13) % 3 == 0 { [255, 0, 0, 255] } else { [240, 240, 240, 255] })
    });
    for mode in CensorMode::ALL {
        let mut c = Canvas::new(secret.clone());
        c.set_settings(Settings { censor_mode: *mode, color: Color::BLUE, ..Settings::default() });
        c.redact(60, 40, 80, 40);
        let image = c.render();
        for y in 41..79 {
            for x in 61..139 {
                let p = image.get_pixel(x, y);
                assert!(difference(p, &Rgba([255, 0, 0, 255])) > 60, "{mode:?} shows the secret at {x},{y}");
            }
        }
        assert_eq!(image.get_pixel(58, 60), secret.get_pixel(58, 60), "{mode:?} spills over");
        if *mode == CensorMode::Erase {
            assert!(difference(image.get_pixel(100, 60), &Rgba([240, 240, 240, 255])) <= 2);
        }
        c.undo();
        assert_eq!(c.render(), secret);
    }
}

#[test]
fn a_censor_over_the_edge_and_over_transparency_stays_closed() {
    let half = RgbaImage::from_fn(100, 100, |x, _| if x < 50 { Rgba([9, 9, 9, 255]) } else { Rgba([200, 0, 0, 120]) });
    for mode in [CensorMode::Pixelate, CensorMode::Blur, CensorMode::Erase] {
        let mut c = Canvas::new(half.clone());
        let mut a = Annotation::new(Tool::Pixelate, pt(-20.0, 30.0), pt(130.0, 70.0), Color::RED, 1.0);
        a.censor_mode = mode;
        c.add(a);
        let image = c.render();
        assert_eq!(image.get_pixel(2, 50)[3], 255, "{mode:?}");
        assert!(image.get_pixel(97, 50)[3] < 200, "{mode:?} keeps the image's transparency");
    }
}

#[test]
fn loupes_magnify_the_place_they_were_dragged_from() {
    let split =
        RgbaImage::from_fn(300, 200, |x, _| if x < 150 { Rgba([0, 200, 0, 255]) } else { Rgba([0, 0, 220, 255]) });
    let mut c = Canvas::new(split);
    let mut a = Annotation::new(Tool::Loupe, pt(200.0, 60.0), pt(280.0, 140.0), Color::WHITE, 80.0);
    a.loupe_source = Some(Rect::new(40.0, 80.0, 40.0, 40.0));
    c.add(a);
    assert_eq!(c.render().get_pixel(240, 100), &Rgba([0, 200, 0, 255]));
}

#[test]
fn a_loupe_does_not_uncover_a_censor() {
    let image =
        RgbaImage::from_fn(300, 200, |x, _| if x < 100 { Rgba([250, 0, 0, 255]) } else { Rgba([0, 0, 250, 255]) });
    let mut c = Canvas::new(image);
    c.set_settings(Settings { censor_mode: CensorMode::Solid, color: Color::GREEN, ..Settings::default() });
    c.redact(20, 60, 60, 60);
    let mut a = Annotation::new(Tool::Loupe, pt(200.0, 60.0), pt(280.0, 140.0), Color::WHITE, 80.0);
    a.loupe_source = Some(Rect::new(30.0, 70.0, 40.0, 40.0));
    c.add(a);
    let Color { r, g, b, .. } = Color::GREEN;
    assert_eq!(c.render().get_pixel(240, 100), &Rgba([r, g, b, 255]));
}

/// The original Windows writer round-tripped the synthetic sheet of 31 annotations.
/// Keep its output in the repo so this still runs without installing the older app.
#[test]
fn the_wpf_sheet_still_renders_the_same() {
    let json = include_bytes!("fixtures/wpf-annotations.json");
    let mut c = Canvas::with_scale(page(1410, 1020), 1.5);
    let source: serde_json::Value = serde_json::from_slice(json).unwrap();
    c.load_annotations(source.clone()).unwrap();
    // The WPF writer preserved the original low-resolution Rust masks here.
    // New masks use WPF's larger sampling grid. Check that the old bytes survive
    // and compare both documents with the same saved masks at the same places.
    let saved = c.annotations_json().unwrap();
    let mut expected = sheet();
    let mut rows = expected.annotations_json().unwrap();
    assert_eq!(source.as_array().unwrap().len(), rows.as_array().unwrap().len());
    let mut masks = 0;
    for (i, row) in rows.as_array_mut().unwrap().iter_mut().enumerate() {
        if let Some(png) = source[i].get("bakedBlurPNG") {
            assert_eq!(&saved[i]["bakedBlurPNG"], png);
            for field in ["tool", "startX", "startY", "endX", "endY", "censorMode"] {
                assert_eq!(row[field].as_f64(), source[i][field].as_f64());
            }
            row["bakedBlurPNG"] = png.clone();
            masks += 1;
        }
    }
    assert_eq!(masks, 4);
    expected.load_annotations(rows).unwrap();
    let (image, expected) = (c.render(), expected.render());
    save(&image, "sheet-loaded.png");
    let different = image.pixels().zip(expected.pixels()).filter(|(a, b)| difference(a, b) > 8).count();
    assert!(different < 200, "{different} pixels differ");
}
