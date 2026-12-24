use super::*;
use crate::host::raster::Raster;
use image::{Rgba, RgbaImage};
use winshot_canvas::Theme;

fn draw(size: [u32; 2], mut show: impl FnMut(&egui::Context)) -> RgbaImage {
    let ctx = egui::Context::default();
    style::apply(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(size[0] as f32, size[1] as f32));
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| show(ctx),
    );
    Raster::transparent()
        .frame(&ctx, output, size, true)
        .unwrap()
        .unwrap()
}

#[test]
fn measurement_uses_the_display_scale_and_buttons_follow_the_scroll_state() {
    let render = |size, scale, auto, theme| {
        let mut width = 0.;
        let pixels = draw([319, 36], |ctx| {
            width = draw_hud(ctx, size, scale, auto, true, theme).0;
        });
        (width, pixels)
    };
    let (width, dark) = render((360, 672), 1., false, Theme::DARK);
    let (scaled, light) = render((540, 1008), 1.5, false, Theme::LIGHT);
    let (active, orange) = render((360, 672), 1., true, Theme::DARK);
    assert_eq!(width, scaled);
    assert_eq!(active - width, 4.);
    assert!(width > render((0, 0), 1., false, Theme::DARK).0);
    assert_eq!(dark[(0, 0)][3], 0);
    assert_eq!(dark[(99, 3)], Rgba([31, 31, 31, 255]));
    assert!(light[(99, 3)][0] > 220);
    assert!(dark[(178, 9)][2] > 200);
    assert!(orange[(178, 9)][0] > 200);
    assert!(dark[(274, 9)][0] > 200);
}

#[test]
fn preview_fits_at_the_top_with_rounded_corners_and_a_translucent_shadow() {
    let pixels = draw([224, 391], |ctx| {
        let image = RgbaImage::from_pixel(360, 672, Rgba([230, 241, 252, 255]));
        let tex = style::texture(ctx, "synthetic preview", &image);
        draw_preview(ctx, &tex, image.dimensions());
    });
    assert_eq!(pixels[(0, 0)][3], 0);
    assert!(pixels[(14, 12)][3] < 150);
    assert_eq!(pixels[(114, 12)][3], 255);
    assert_eq!(pixels[(114, 377)][3], 255);
    assert!((1..120).contains(&pixels[(114, 381)][3]));
}

#[test]
fn stop_and_auto_have_independent_click_targets_when_active() {
    let click = |x, enabled| {
        let ctx = egui::Context::default();
        let mut command = None;
        let pos = egui::pos2(x, 18.);
        for state in [None, Some(true), Some(false)] {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = state {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(319., 36.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    command = draw_hud(ctx, (360, 672), 1., false, enabled, Theme::DARK)
                        .1
                        .or(command)
                },
            );
        }
        command
    };
    assert_eq!(click(211., true), Some(Command::Toggle));
    assert_eq!(click(280., true), Some(Command::Stop { copy: false }));
    assert_eq!(click(280., false), None);
    assert_eq!(click(50., true), None);
}
