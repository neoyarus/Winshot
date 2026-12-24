//! Times the canvas on a 4K capture: `cargo test --release -p winshot-canvas --test speed -- --ignored --nocapture`

mod harness;

use std::time::Instant;

use harness::{Harness, page};
use winshot_canvas::*;

#[test]
#[ignore = "a measurement, not a check"]
fn a_4k_capture() {
    let mut canvas = Canvas::with_scale(page(3840, 2160), 1.5);
    for i in 0..30 {
        let (x, y) = ((i % 6) as f64 * 400.0 + 60.0, (i / 6) as f64 * 260.0 + 60.0);
        let tool = [Tool::Arrow, Tool::Rectangle, Tool::Ellipse, Tool::Pixelate, Tool::Number][i % 5];
        let mut a = Annotation::new(tool, pt(x, y), pt(x + 300.0, y + 180.0), Color::RED, 4.0);
        a.number = Some(i as i32);
        canvas.add(a);
    }
    let time = |name: &str, count: u32, mut f: Box<dyn FnMut() + '_>| {
        let start = Instant::now();
        (0..count).for_each(|_| f());
        println!("{name}: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / count as f64);
    };
    time("export", 5, Box::new(|| drop(canvas.render())));
    time(
        "full-size blur",
        5,
        Box::new(|| {
            let mut c = Canvas::with_scale(canvas.base().clone(), 1.5);
            c.set_settings(Settings { censor_mode: CensorMode::Blur, ..Settings::default() });
            c.redact(0, 0, 3840, 2160);
        }),
    );
    let mut h = Harness::new(canvas);
    h.toolbar = false;
    h.canvas.set_tool(Tool::Rectangle);
    time("idle frame", 50, Box::new(|| h.frame(Vec::new())));
    time(
        "redrawing all annotations",
        10,
        Box::new(|| {
            h.canvas.undo();
            h.canvas.redo();
            let n = h.canvas.annotations().count();
            h.canvas.set_color(if n.is_multiple_of(2) { Color::BLUE } else { Color::RED });
            h.canvas.redact(5, 5, 9, 9);
            h.frame(Vec::new());
        }),
    );
    h.canvas.set_tool(Tool::Pencil);
    h.press(h.at(20.0, 2100.0));
    let mut i = 0.0;
    time(
        "a frame of a long pencil stroke",
        400,
        Box::new(|| {
            i += 1.0;
            h.move_to(h.at(20.0 + i * 9.0, 2100.0 - (i * 0.05).sin() * 300.0 - 300.0));
        }),
    );
    h.release();
}
