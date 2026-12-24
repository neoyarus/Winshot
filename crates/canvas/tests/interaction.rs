//! Drives the canvas with mouse and keyboard events, as a user would.

mod harness;

use egui::{Event, Key, Modifiers};
use harness::{Harness, difference, page};
use image::{Rgba, RgbaImage};
use winshot_canvas::*;

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
const SHIFT: Modifiers = Modifiers::SHIFT;

fn harness(tool: Tool) -> Harness {
    let mut h = Harness::new(Canvas::new(page(640, 420)));
    h.canvas.set_tool(tool);
    h
}

fn only(h: &Harness) -> Annotation {
    let list: Vec<_> = h.canvas.annotations().collect();
    assert_eq!(list.len(), 1, "one annotation");
    list[0].clone()
}

fn count(h: &Harness) -> usize {
    h.canvas.annotations().count()
}

fn close(a: Pt, b: (f64, f64)) -> bool {
    (a - pt(b.0, b.1)).len() < 1.0
}

/// Quadrants: red, green over blue, yellow.
fn quadrants() -> RgbaImage {
    RgbaImage::from_fn(400, 300, |x, y| {
        Rgba(match (x < 200, y < 150) {
            (true, true) => [255, 0, 0, 255],
            (false, true) => [0, 255, 0, 255],
            (true, false) => [0, 0, 255, 255],
            (false, false) => [255, 255, 0, 255],
        })
    })
}

#[test]
fn drawing_an_arrow_selecting_moving_and_undoing_it() {
    let mut h = harness(Tool::Arrow);
    h.draw((100.0, 100.0), (260.0, 183.0));
    let a = only(&h);
    assert!(close(a.start, (100.0, 100.0)) && close(a.end, (260.0, 183.0)), "{a:?}");
    assert!(h.canvas.selection().is_empty(), "the tool stays ready for the next arrow");

    // Any tool picks up what is under it.
    h.canvas.set_settings(Settings { snap_guides: false, ..Settings::default() });
    h.draw((180.0, 141.5), (200.0, 171.5));
    assert_eq!(h.canvas.selection(), [a.id()]);
    assert!(close(only(&h).start, (120.0, 130.0)));
    h.key(Key::ArrowRight, SHIFT);
    h.key(Key::ArrowRight, Modifiers::NONE);
    assert!(close(only(&h).start, (131.0, 130.0)));
    // Quick nudges are one step.
    h.key(Key::Z, CTRL);
    assert!(close(only(&h).start, (120.0, 130.0)));
    h.key(Key::Z, CTRL);
    assert!(close(only(&h).start, (100.0, 100.0)));
    h.key(Key::Z, CTRL);
    assert_eq!(count(&h), 0);
    h.key(Key::Y, CTRL);
    h.key(Key::Z, CTRL | SHIFT);
    assert!(close(only(&h).start, (120.0, 130.0)));
}

#[test]
fn shift_constrains_and_guides_align() {
    let mut h = harness(Tool::Rectangle);
    h.modifiers = SHIFT;
    h.draw((50.0, 50.0), (150.0, 110.0));
    h.modifiers = Modifiers::NONE;
    assert_eq!((only(&h).bounds().w, only(&h).bounds().h), (100.0, 100.0));
    // 3 pixels off the first rectangle's bottom is close enough.
    h.draw((300.0, 60.0), (400.0, 153.0));
    let second = h.canvas.annotations().last().unwrap().clone();
    assert_eq!(second.end.y, 150.0);
    h.canvas.set_tool(Tool::Line);
    h.modifiers = SHIFT;
    h.draw((200.0, 300.0), (300.0, 310.0));
    let line = h.canvas.annotations().last().unwrap().clone();
    assert!((line.end.y - 300.0).abs() < 1e-9 && line.end.x > 299.0);
}

#[test]
fn bending_anchoring_and_resizing_with_handles() {
    let mut h = harness(Tool::Line);
    h.canvas.set_settings(Settings { snap_guides: false, tool: Tool::Line, ..Settings::default() });
    h.draw((100.0, 100.0), (300.0, 100.0));
    h.click(h.at(150.0, 100.0));
    h.draw((200.0, 100.0), (200.0, 180.0));
    assert!(close(only(&h).control.unwrap(), (200.0, 180.0)));
    h.right_click(h.at(107.0, 108.0));
    let a = only(&h);
    assert_eq!((a.anchors.unwrap().len(), a.control), (3, None));
    h.save("line-handles.png");
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(count(&h), 0);

    h.canvas.set_tool(Tool::Rectangle);
    h.draw((100.0, 100.0), (200.0, 160.0));
    h.click(h.at(100.0, 130.0));
    // The handle sits 4 points outside the corner.
    h.draw((204.0, 164.0), (254.0, 204.0));
    assert_eq!(only(&h).bounds(), Rect::new(100.0, 100.0, 150.0, 100.0));
    // The rotation knob is 20 points above the frame.
    h.drag(h.at(175.0, 76.0), h.at(300.0, 150.0));
    let a = only(&h);
    assert!((a.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-6, "{}", a.rotation);
    let image = h.save("rotated.png");
    assert!(image.width() > 0);
    // Pulling the side that now points down keeps the opposite one in place.
    let center = a.bounds().center();
    h.draw((center.x as f32, center.y as f32 + 79.0), (center.x as f32, center.y as f32 + 119.0));
    let b = only(&h);
    assert_eq!((b.bounds().w.round(), b.bounds().h.round()), (190.0, 100.0));
    assert!((b.bounds().center() - center - pt(0.0, 20.0)).len() < 1.0);
}

#[test]
fn selecting_with_a_lasso_and_ctrl_then_editing_together() {
    let mut h = harness(Tool::Rectangle);
    h.draw((50.0, 50.0), (110.0, 110.0));
    h.draw((200.0, 60.0), (260.0, 120.0));
    h.draw((400.0, 250.0), (460.0, 300.0));
    h.key(Key::V, Modifiers::NONE);
    assert_eq!(h.canvas.tool(), Tool::Select);
    h.draw((20.0, 20.0), (280.0, 200.0));
    assert_eq!(h.canvas.selection().len(), 2);
    h.save("two-selected.png");
    h.modifiers = CTRL;
    h.click(h.at(400.0, 270.0));
    assert_eq!(h.canvas.selection().len(), 3);
    h.click(h.at(50.0, 80.0));
    h.modifiers = Modifiers::NONE;
    assert_eq!(h.canvas.selection().len(), 2);
    h.canvas.set_color(Color::GREEN);
    assert_eq!(h.canvas.annotations().filter(|a| a.color == Color::GREEN).count(), 2);
    h.key(Key::D, CTRL);
    assert_eq!((count(&h), h.canvas.selection().len()), (5, 2));
    h.key(Key::Backspace, Modifiers::NONE);
    assert_eq!(count(&h), 3);
    h.canvas.undo();
    h.canvas.undo();
    h.canvas.undo();
    assert_eq!(h.canvas.annotations().filter(|a| a.color == Color::RED).count(), 3);

    h.key(Key::A, CTRL);
    assert_eq!(h.canvas.selection().len(), 3);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.canvas.selection().is_empty() && h.left_over.is_empty());
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.left_over.len(), 1, "the host closes the capture on the second Escape");
}

#[test]
fn copies_can_be_pasted_into_another_canvas() {
    let mut h = harness(Tool::Number);
    h.draw((100.0, 100.0), (180.0, 160.0));
    h.click(h.at(300.0, 100.0));
    assert_eq!(h.canvas.annotations().map(|a| a.number.unwrap()).collect::<Vec<_>>(), [1, 2]);
    h.key(Key::A, CTRL);
    let copied = h.canvas.copy_selection().unwrap();
    let mut other = Canvas::new(page(300, 200));
    other.paste_annotations(&copied).unwrap();
    assert_eq!(other.annotations().count(), 2);
    assert!(close(other.annotations().next().unwrap().start, (110.0, 110.0)));
    other.undo();
    assert_eq!(other.annotations().count(), 0);
}

#[test]
fn typing_text_in_place() {
    let mut h = harness(Tool::Text);
    h.click(h.at(100.0, 80.0));
    assert!(h.canvas.is_editing_text());
    h.type_text("Hello rtv");
    assert!(h.left_over.is_empty(), "letters are not shortcuts: {:?}", h.left_over);
    h.key(Key::Enter, SHIFT);
    h.type_text("two");
    // Bold for the selected word only.
    h.key(Key::ArrowLeft, CTRL | SHIFT);
    h.key(Key::B, CTRL);
    h.save("typing.png");
    h.key(Key::Enter, Modifiers::NONE);
    assert!(!h.canvas.is_editing_text());
    let a = only(&h);
    assert_eq!(a.text.as_deref(), Some("Hello rtv\ntwo"));
    let runs = a.rich_text.as_ref().unwrap().runs.clone();
    assert_eq!(runs.iter().map(|r| r.style.bold).collect::<Vec<_>>(), [false, true]);
    let r = a.text_rect.unwrap();
    assert!((r.x, r.y) == (100.0, 80.0) && r.w < 120.0 && r.h > 50.0, "{r:?}");
    let shown = h.save("typed.png");
    // The export has the same letters in the same place as the screen.
    let export = h.canvas.render();
    let mut worst = 0;
    for y in 84..130 {
        for x in 104..190 {
            worst = worst.max(difference(shown.get_pixel(x + 40, y + 40), export.get_pixel(x, y)));
        }
    }
    assert!(worst <= 3, "screen and export differ by {worst}");

    // A double click edits it, and Escape leaves it as it was.
    h.canvas.set_tool(Tool::Select);
    h.double_click(h.at(120.0, 95.0));
    assert!(h.canvas.is_editing_text());
    h.key(Key::A, CTRL);
    h.type_text("x");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(only(&h), a);
    h.double_click(h.at(120.0, 95.0));
    h.key(Key::End, CTRL);
    h.type_text("!");
    // Clicking elsewhere keeps the change, as one step.
    h.click(h.at(500.0, 300.0));
    assert_eq!(only(&h).text.as_deref(), Some("Hello rtv\ntwo!"));
    h.canvas.undo();
    assert_eq!(only(&h), a);
    // Emptying a text removes it.
    h.double_click(h.at(120.0, 95.0));
    h.key(Key::A, CTRL);
    h.key(Key::Delete, Modifiers::NONE);
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(count(&h), 0);
}

#[test]
fn a_moved_or_resized_censor_covers_its_new_place() {
    let mut h = Harness::new(Canvas::new(quadrants()));
    h.canvas.set_settings(Settings { snap_guides: false, tool: Tool::Pixelate, ..Settings::default() });
    h.draw((40.0, 40.0), (120.0, 100.0));
    let pixel = |h: &Harness, x, y| *h.canvas.render().get_pixel(x, y);
    let (red, green) = (Rgba([255, 0, 0, 255]), Rgba([0, 255, 0, 255]));
    assert_eq!(pixel(&h, 80, 70), red);
    h.draw((80.0, 70.0), (280.0, 70.0));
    assert_eq!(pixel(&h, 280, 70), green);
    h.canvas.undo();
    assert_eq!(pixel(&h, 80, 70), red);
    h.click(h.at(80.0, 70.0));
    h.draw((124.0, 104.0), (304.0, 104.0));
    let a = only(&h);
    assert_eq!(a.bounds(), Rect::new(40.0, 40.0, 260.0, 60.0));
    assert_eq!((pixel(&h, 60, 70), pixel(&h, 280, 70)), (red, green));
    for _ in 0..200 {
        h.canvas.undo();
    }
    assert_eq!(h.canvas.render(), quadrants());
}

#[test]
fn cropping_flipping_and_adding_pictures_undo_with_their_annotations() {
    let mut h = Harness::new(Canvas::new(quadrants()));
    h.canvas.set_tool(Tool::Arrow);
    h.draw((60.0, 60.0), (150.0, 100.0));
    let drawn = only(&h);
    h.canvas.flip_horizontal();
    assert_eq!(h.canvas.base().get_pixel(10, 10), &Rgba([0, 255, 0, 255]));
    assert!(close(only(&h).start, (340.0, 60.0)));
    h.canvas.crop(200, 0, 200, 150);
    assert_eq!(h.canvas.size(), [200, 150]);
    assert!(close(only(&h).start, (140.0, 60.0)));
    h.canvas.undo();
    h.canvas.undo();
    assert_eq!((only(&h), h.canvas.size()), (drawn, [400, 300]));

    h.canvas.config.grow_to_fit = true;
    h.canvas.add_image(RgbaImage::from_pixel(500, 100, Rgba([9, 9, 9, 255])));
    assert_eq!((h.canvas.size(), h.canvas.tool()), ([500, 300], Tool::Select));
    assert_eq!(h.canvas.selection().len(), 1);
    let image = h.canvas.render();
    assert_eq!((image.get_pixel(3, 150)[0], image.get_pixel(3, 5)[3]), (9, 0));
    h.canvas.undo();
    assert_eq!((h.canvas.size(), count(&h)), ([400, 300], 1));
}

#[test]
fn a_censor_covers_an_added_picture_too() {
    let mut c = Canvas::new(quadrants());
    let picture =
        RgbaImage::from_fn(100, 100, |x, _| Rgba(if x % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }));
    c.redact(180, 130, 40, 40);
    c.add_image(picture);
    let image = c.render();
    let p = image.get_pixel(200, 150);
    assert!((100..=155).contains(&p[0]) && p[0] == p[1], "{p:?}");
    assert_eq!(image.get_pixel(160, 110), &Rgba([255, 255, 255, 255]));
}

#[test]
fn the_text_only_censor_and_the_smart_marker_wait_for_recognized_lines() {
    let mut h = harness(Tool::Pixelate);
    let settings =
        Settings { censor_text_only: true, smart_marker_enabled: true, tool: Tool::Pixelate, ..Settings::default() };
    h.canvas.set_settings(settings);
    h.draw((50.0, 50.0), (300.0, 200.0));
    assert_eq!((count(&h), h.canvas.take_events()), (0, vec![CanvasEvent::RecognizeText]));
    h.canvas.set_tool(Tool::Marker);
    h.draw((60.0, 103.0), (200.0, 109.0));
    assert!(!h.canvas.take_events().contains(&CanvasEvent::RecognizeText), "asked once");
    h.canvas.set_text_lines(&[[40.0, 60.0, 200.0, 16.0], [40.0, 100.0, 300.0, 20.0], [40.0, 390.0, 9.0, 9.0]]);
    let list: Vec<_> = h.canvas.annotations().cloned().collect();
    assert_eq!(list.len(), 3);
    assert_eq!((list[0].start, list[0].end), (pt(60.0, 109.0), pt(200.0, 109.0)));
    assert_eq!(list[0].stroke_width, 4.0);
    assert_eq!(list[1].bounds(), Rect::new(48.0, 58.0, 194.0, 20.0));
    h.canvas.undo();
    assert_eq!(count(&h), 1, "all boxes of one censor are one step");
}

#[test]
fn freehand_stamps_loupes_rulers_and_the_eyedropper() {
    let mut h = harness(Tool::Pencil);
    let points = [(60.0, 60.0), (120.0, 90.0), (170.0, 50.0)].map(|(x, y)| h.at(x, y));
    h.drag_through(&points);
    assert!(only(&h).points.unwrap().len() > 40, "smoothed");
    // Holding still on the stroke picks it up.
    h.press(h.at(120.0, 88.0));
    h.wait(0.6);
    assert_eq!(h.canvas.selection().len(), 1);
    h.release();
    assert_eq!(count(&h), 1);

    h.canvas.set_tool(Tool::Stamp);
    h.click(h.at(300.0, 80.0));
    assert_eq!(h.canvas.annotations().last().unwrap().bounds(), Rect::new(268.0, 48.0, 64.0, 64.0));
    h.canvas.set_tool(Tool::Loupe);
    h.draw((500.0, 100.0), (560.0, 300.0));
    let loupe = h.canvas.annotations().last().unwrap().clone();
    assert!((loupe.loupe_source.unwrap().center() - pt(500.0, 100.0)).len() < 1e-9);
    assert_eq!(loupe.loupe_source.unwrap().w, 60.0);
    h.click(h.at(560.0, 300.0));
    h.save("loupe-selected.png");

    h.canvas.set_tool(Tool::ColorSampler);
    h.canvas.take_events();
    h.click(h.at(4.0, 4.0));
    let [r, g, b, _] = h.canvas.base().get_pixel(4, 4).0;
    assert_eq!(h.canvas.take_events(), [CanvasEvent::ColorPicked(Color::rgb(r, g, b))]);
    h.save("eyedropper.png");

    let mut h = Harness::new(Canvas::new(quadrants()));
    h.canvas.set_tool(Tool::Measure);
    h.move_to(h.at(50.0, 40.0));
    h.modifiers = Modifiers::NONE;
    let key =
        Event::Key { key: Key::Num2, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    h.frame(vec![key]);
    h.click(h.at(50.0, 40.0));
    let ruler = only(&h);
    assert_eq!((ruler.start, ruler.end), (pt(0.0, 40.5), pt(200.0, 40.5)));
}

#[test]
fn space_carries_what_is_being_drawn_and_escape_drops_it() {
    let mut h = harness(Tool::Ellipse);
    h.canvas.set_settings(Settings { snap_guides: false, tool: Tool::Ellipse, ..Settings::default() });
    let space = |pressed| Event::Key {
        key: Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.press(h.at(100.0, 100.0));
    h.move_to(h.at(150.0, 140.0));
    h.frame(vec![space(true)]);
    h.move_to(h.at(180.0, 190.0));
    h.frame(vec![space(false)]);
    h.move_to(h.at(200.0, 200.0));
    h.release();
    assert_eq!(only(&h).bounds(), Rect::new(130.0, 150.0, 70.0, 50.0));
    h.press(h.at(300.0, 300.0));
    h.move_to(h.at(350.0, 340.0));
    h.key(Key::Escape, Modifiers::NONE);
    h.release();
    assert_eq!(count(&h), 1);
}

#[test]
fn the_color_wheel_picks_a_color() {
    let mut h = harness(Tool::Pencil);
    h.right_click(h.at(300.0, 200.0));
    h.move_to(h.at(300.0, 130.0));
    h.save("wheel.png");
    h.click(h.at(300.0, 130.0));
    assert_ne!(h.canvas.settings().color, Color::RED);
    assert_eq!(count(&h), 0);
}

#[test]
fn an_adjusted_image_is_shown_exported_and_censored() {
    let mut c = Canvas::new(quadrants());
    c.redact(20, 20, 60, 60);
    let grey = RgbaImage::from_pixel(400, 300, Rgba([128, 128, 128, 255]));
    c.set_display_base(Some(grey)).unwrap();
    assert!(c.render().pixels().all(|p| p[0] == 128));
    assert!(c.set_display_base(Some(RgbaImage::new(3, 3))).is_err());
    assert_eq!(c.base(), &quadrants());
    c.set_display_base(None).unwrap();
    assert_eq!(c.render(), quadrants());
}

#[test]
fn a_damaged_list_changes_nothing() {
    let mut c = Canvas::new(page(100, 100));
    c.redact(10, 10, 30, 30);
    let mut json = c.annotations_json().unwrap();
    json.as_array_mut().unwrap().push(serde_json::json!({"tool": 9, "bakedBlurPNG": "AAAA"}));
    let revision = c.revision();
    assert!(c.load_annotations(json).is_err());
    assert_eq!((c.annotations().count(), c.revision()), (1, revision));
}
