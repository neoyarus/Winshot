//! Both the initial capture and the optional session delay use the same
//! click-transparent, per-pixel-alpha Windows surface as the webcam preview.
use super::*;
use egui::{Align2, Color32, FontId, Stroke};

pub(crate) fn countdown_layout(selection: Region, scale: f32, click_through: bool) -> Layout {
    let side = (140. * scale).round().max(1.) as u32;
    let (x, y) = selection.center();
    // A countdown may extend beyond a very small recording selection.
    let square = Region::new(
        x.saturating_sub_unsigned(side / 2),
        y.saturating_sub_unsigned(side / 2),
        side,
        side,
    );
    let mut view = Layout::float(Role::Countdown, "Winshot", square, true).excluded();
    view.builder = view
        .builder
        .with_transparent(true)
        .with_mouse_passthrough(click_through);
    view
}

pub(crate) fn countdown_ui(ctx: &egui::Context, until: Instant) -> bool {
    let left = until.saturating_duration_since(Instant::now());
    let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    if !left.is_zero() {
        draw(ctx, left.as_secs_f32().ceil() as u32);
        ctx.request_repaint_after(Duration::from_millis(32).min(left));
    }
    escape
}

fn draw(ctx: &egui::Context, seconds: u32) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let area = ui.max_rect();
            let center = area.center();
            let radius = area.width().min(area.height()) * 0.5;
            if radius <= 13. {
                return;
            }
            ui.painter()
                .circle_filled(center, radius - 10., Color32::from_black_alpha(179));
            ui.painter().circle_stroke(
                center,
                radius - 13.,
                Stroke::new(3_f32, Color32::from_white_alpha(153)),
            );
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                seconds.to_string(),
                FontId::monospace(52.),
                Color32::WHITE,
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_countdown_uses_physical_pixels_and_does_not_intercept_recording_clicks() {
        let rect = Region::new(-1200, -50, 400, 300);
        let layout = countdown_layout(rect, 1.5, true);
        assert_eq!(layout.placement, Some(Region::new(-1105, -5, 210, 210)));
        assert!(layout.exclude && layout.active);
        assert_eq!(layout.builder.transparent, Some(true));
        assert_eq!(layout.builder.mouse_passthrough, Some(true));
        let initial = countdown_layout(rect, 1., false);
        assert!(initial.active);
        assert_eq!(
            countdown_layout(Region::new(25, 40, 2, 4), 1., true).placement,
            Some(Region::new(-44, -28, 140, 140))
        );
        assert_eq!(initial.builder.mouse_passthrough, Some(false));
    }

    #[test]
    fn countdown_consumes_a_quick_escape_tap_from_the_focused_window() {
        let key = |pressed| egui::Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let ctx = egui::Context::default();
        let _ = ctx.run(
            egui::RawInput {
                focused: true,
                events: vec![key(true), key(false)],
                ..Default::default()
            },
            |ctx| {
                assert!(countdown_ui(ctx, Instant::now() + Duration::from_secs(1)));
                assert!(!ctx.input(|i| i.key_pressed(Key::Escape)));
            },
        );
    }

    #[test]
    fn transparent_corners_and_legible_seconds() {
        let ctx = egui::Context::default();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(140., 140.))),
                ..Default::default()
            },
            |ctx| draw(ctx, 3),
        );
        let mut raster = crate::host::raster::Raster::transparent();
        let pixels = raster
            .frame(&ctx, output, [140, 140], true)
            .unwrap()
            .unwrap();
        assert_eq!(pixels[(2, 2)].0, [0, 0, 0, 0]);
        assert_eq!(pixels[(26, 70)].0, [0, 0, 0, 179]);
        assert!(pixels.pixels().filter(|p| p[0] > 225).count() > 100);
        assert!(
            pixels
                .pixels()
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
    }
}
