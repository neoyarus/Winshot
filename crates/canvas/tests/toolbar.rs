//! Clicks through the toolbar and its popovers.

mod harness;

use egui::{Key, Modifiers, Pos2, pos2};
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
fn custom_options_replace_the_tool_row_above_or_below_even_for_select() {
    let ctx = egui::Context::default();
    let mut canvas = Canvas::new(page(320, 180));
    canvas.set_tool(Tool::Select);
    for above in [true, false] {
        canvas.config.options_above = above;
        let mut strip = egui::Rect::NOTHING;
        let mut row = egui::Rect::NOTHING;
        let mut toolbar = egui::Rect::NOTHING;
        for _ in 0..3 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    toolbar = canvas
                        .toolbar_with_options(
                            ui,
                            |_, ui| {
                                strip = ui.button("More").rect;
                            },
                            718.,
                            |ui| {
                                row = ui.button("Beautify").rect;
                            },
                        )
                        .rect;
                });
            });
        }
        assert_eq!(toolbar.size(), canvas.toolbar_size());
        assert_eq!(toolbar.width(), 718.);
        assert_eq!(toolbar.height(), STRIP_HEIGHT + OPTIONS_HEIGHT + 2.);
        assert_eq!(row.left(), toolbar.left() + 8.);
        assert_eq!(row.center().y < strip.center().y, above);
        assert!(toolbar.contains_rect(row) && toolbar.contains_rect(strip));
    }
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            canvas.toolbar(ui);
        });
    });
    assert_eq!(canvas.toolbar_size().y, STRIP_HEIGHT);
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
fn hex_input_commits_on_enter_and_escape_restores_the_color() {
    let mut h = harness();
    h.canvas.set_tool(Tool::Rectangle);
    h.frames(2);
    let button = button(&h, 15);
    h.click(button);
    h.frames(3);
    let field = button - egui::vec2(0., 42.);
    h.click(field);
    h.type_text("1188EE");
    assert_eq!(h.canvas.settings().color, Color::RED);
    h.key(Key::Enter, Modifiers::NONE);
    let blue = Color::rgb(17, 136, 238);
    assert_eq!(h.canvas.settings().color, blue);
    h.click(field);
    h.type_text("#00EEAA");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.canvas.settings().color, blue);
}

#[test]
fn the_censor_row_exposes_all_four_actions_only_when_enabled() {
    let mut h = harness();
    h.canvas.set_tool(Tool::Pixelate);
    h.frames(3);
    let prepared =
        |h: &mut Harness| h.canvas.take_events().into_iter().filter(|e| *e == CanvasEvent::PrepareRedaction).count();
    assert_eq!(prepared(&mut h), 1);
    h.canvas.set_tool(Tool::Select);
    h.frames(2);
    h.canvas.set_tool(Tool::Pixelate);
    h.frames(2);
    assert_eq!(prepared(&mut h), 1);
    let row = h.rect.bottom() + 40. + STRIP_HEIGHT + 2. + OPTIONS_HEIGHT / 2.;
    for enabled in [true, false] {
        h.canvas.config.auto_redact = enabled;
        h.frames(2);
        for (x, kind) in [
            (379., RedactKind::AllText),
            (428., RedactKind::SensitiveText),
            (480., RedactKind::Faces),
            (526., RedactKind::People),
        ] {
            h.click(pos2(x, row));
            assert_eq!(h.canvas.take_events().contains(&CanvasEvent::Redact(kind)), enabled, "{kind:?}");
        }
    }
}

#[test]
fn selected_badges_and_stamps_keep_their_content_when_defaults_change() {
    let mut h = harness();
    let row = h.rect.bottom() + 40. + STRIP_HEIGHT + 2. + OPTIONS_HEIGHT / 2.;
    h.canvas.set_tool(Tool::Number);
    h.click(h.at(70., 80.));
    let id = h.canvas.annotations().next().unwrap().id();
    h.canvas.select(&[id]);
    h.frames(2);
    h.click(pos2(230., row));
    assert_eq!(h.canvas.settings().number_format, NumberFormat::Roman);
    assert_eq!(h.canvas.annotations().next().unwrap().number_format, NumberFormat::Decimal);
    h.canvas.select(&[]);
    h.canvas.set_tool(Tool::Stamp);
    h.click(h.at(255., 95.));
    let original = h.canvas.annotations().last().unwrap().clone();
    h.canvas.select(&[original.id()]);
    h.frames(3);
    h.click(pos2(312., row));
    assert_eq!(h.canvas.annotations().last().unwrap(), &original);
    h.click(h.at(385., 95.));
    assert_ne!(h.canvas.annotations().last().unwrap().stamp, original.stamp);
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
    assert_eq!(h.canvas.settings().custom_colors.len(), 7);
    assert_eq!(h.canvas.settings().custom_colors[0], color.hex_argb());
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
