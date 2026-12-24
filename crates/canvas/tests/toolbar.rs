//! Clicks through the toolbar and its popovers.

mod harness;

use egui::{Pos2, pos2};
use harness::{Harness, page};
use winshot_canvas::*;

fn harness() -> Harness {
    let mut h = Harness::new(Canvas::with_scale(page(1320, 660), 1.5));
    h.screen.max.y = h.rect.bottom() + 130.0;
    h.frames(3);
    h
}

/// The middle of strip button `i`.
fn button(h: &Harness, i: usize) -> Pos2 {
    let size = h.canvas.toolbar_size();
    let strip = 18.0 * BUTTON_SIZE + 17.0 * 2.0 + 8.0;
    let left = 8.0 + (size.x - strip) / 2.0 + 4.0;
    pos2(left + i as f32 * (BUTTON_SIZE + 2.0) + 16.0, h.rect.bottom() + 40.0 + 20.0)
}

/// The part of the screen with the toolbar.
fn bar(h: &Harness) -> egui::Rect {
    egui::Rect::from_min_max(pos2(0.0, h.rect.bottom() + 30.0), h.screen.max)
}

#[test]
fn every_tool_has_its_options() {
    let mut h = harness();
    let mut rows = Vec::new();
    for (i, tool) in Config::default().tools.into_iter().enumerate() {
        h.click(button(&h, i));
        assert_eq!(h.canvas.tool(), tool);
        h.move_to(pos2(5.0, 5.0));
        h.frames(2);
        rows.push(h.screenshot_of(bar(&h)));
    }
    // One picture of all of them, to look at.
    let (w, step) = (rows[0].width(), rows[0].height());
    let mut sheet = image::RgbaImage::new(w, step * rows.len() as u32);
    for (i, row) in rows.iter().enumerate() {
        image::imageops::replace(&mut sheet, row, 0, i as i64 * step as i64);
    }
    harness::save(&sheet, "toolbars.png");
    assert!(h.canvas.take_events().contains(&CanvasEvent::SettingsChanged));
}

#[test]
fn the_color_popover_colors_the_selection_as_one_step() {
    let mut h = harness();
    h.canvas.set_tool(Tool::Rectangle);
    h.draw((90.0, 90.0), (300.0, 250.0));
    h.click(h.at(90.0, 150.0));
    h.click(button(&h, 15));
    h.frames(3);
    let picker = h.save("color-popover.png");
    assert!(picker.width() > 0);
    // The hue field is above the strip; drag through it.
    let at = button(&h, 15);
    h.drag(at - egui::vec2(60.0, 150.0), at - egui::vec2(-60.0, 110.0));
    let color = h.canvas.annotations().next().unwrap().color;
    assert_ne!(color, Color::RED);
    assert_eq!(h.canvas.settings().custom_colors.len(), 1);
    h.canvas.undo();
    assert_eq!(h.canvas.annotations().next().unwrap().color, Color::RED);
}

#[test]
fn sliders_change_the_selected_annotation_and_the_next_one() {
    let mut h = harness();
    h.canvas.set_tool(Tool::Arrow);
    h.draw((90.0, 90.0), (400.0, 250.0));
    h.click(h.at(245.0, 170.0));
    let before = h.canvas.annotations().next().unwrap().stroke_width;
    let row = h.rect.bottom() + 40.0 + STRIP_HEIGHT + 2.0 + OPTIONS_HEIGHT / 2.0;
    h.drag(pos2(70.0, row), pos2(110.0, row));
    let after = h.canvas.annotations().next().unwrap().stroke_width;
    assert!(after > before, "{before} → {after}");
    assert_eq!(h.canvas.settings().stroke_width, after);
    h.save("slider.png");
    h.canvas.undo();
    assert_eq!(h.canvas.annotations().next().unwrap().stroke_width, before);
}

#[test]
fn popovers_open_and_the_light_theme_is_readable() {
    let mut h = harness();
    h.canvas.config.theme = Theme::LIGHT;
    h.canvas.set_tool(Tool::Text);
    h.frames(3);
    let row = h.rect.bottom() + 40.0 + STRIP_HEIGHT + 2.0 + OPTIONS_HEIGHT / 2.0;
    h.click(pos2(40.0, row));
    h.frames(3);
    h.save("font-popover.png");
    h.click(h.at(300.0, 300.0));
    h.canvas.cancel_text();
    h.canvas.config.theme = Theme::DARK;
    h.canvas.set_tool(Tool::Measure);
    h.draw((90.0, 90.0), (400.0, 90.0));
    h.click(h.at(245.0, 90.0));
    h.click(pos2(130.0, row));
    h.frames(3);
    h.save("scale-popover.png");
}
