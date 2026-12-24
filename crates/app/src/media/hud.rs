//! The recording HUD uses a 164×32 point, nonactivating transparent window.
use super::{Prefs, Region, tr};
use egui::{
    self, Align2, Color32, CursorIcon, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2,
};
use std::time::Duration;
use winshot_canvas::paint_icon;

pub(super) fn region(selection: Region, work: Region, scale: f32) -> Region {
    let px = |dip: f32| (dip * scale).round() as i32;
    let (w, h, gap, margin) = (px(164.), px(32.), px(8.), px(4.));
    let x = selection.right() - w - gap;
    let mut y = selection.y - h - gap;
    if y < work.y {
        y = selection.bottom() + gap
    }
    let x = x.clamp(
        work.x + margin,
        (work.right() - w - margin).max(work.x + margin),
    );
    let y = y.clamp(
        work.y + margin,
        (work.bottom() - h - margin).max(work.y + margin),
    );
    Region::new(x, y, w as u32, h as u32).inside(work)
}

pub(super) fn elapsed(duration: Duration) -> String {
    let t = duration.as_secs();
    format!("{:02}:{:02}", t / 60, t % 60)
}

#[derive(Clone, Copy)]
pub(super) enum Status {
    Starting,
    Live { elapsed: Duration, paused: bool },
    Saving,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Action {
    Stop,
    TogglePause,
}

pub(super) fn show(ctx: &egui::Context, prefs: &Prefs, status: Status) -> Option<Action> {
    let theme = crate::settings::theme(prefs);
    let fg = Color32::from(theme.icon);
    let bg = Color32::from(theme.background);
    let mut action = None;
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter().clone();
            painter.rect(
                rect,
                10.,
                bg.gamma_multiply(0.94),
                Stroke::new(0.5_f32, fg.gamma_multiply(0.1)),
                StrokeKind::Inside,
            );
            let hit = |x, symbol: &str, key| {
                let button = Rect::from_min_size(pos2(x, 4.), vec2(24., 24.));
                let response = ui.interact(button, ui.id().with(key), Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr(key))
                });
                if response.hovered() {
                    painter.rect_filled(button, 5., fg.gamma_multiply(0.1));
                }
                paint_icon(
                    &painter,
                    symbol,
                    Rect::from_center_size(button.center(), vec2(12., 12.)),
                    fg,
                );
                response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(tr(key))
                    .clicked()
            };
            if !matches!(status, Status::Saving) && hit(6., "stop-fill", "Stop Recording") {
                action = Some(Action::Stop);
            }
            match status {
                Status::Live {
                    elapsed: time,
                    paused,
                } => {
                    let (symbol, key, dot) = if paused {
                        ("play-fill", "Resume", Color32::from_rgb(255, 159, 10))
                    } else {
                        ("pause-fill", "Pause", Color32::from_rgb(255, 69, 58))
                    };
                    if hit(32., symbol, key) {
                        action = Some(Action::TogglePause);
                    }
                    painter.circle_filled(pos2(65.5, 17.0), 2.45, dot);
                    let text = elapsed(time);
                    let size = if text.len() > 7 { 12. } else { 14. };
                    painter.text(
                        pos2(71.5, 16.),
                        Align2::LEFT_CENTER,
                        text,
                        FontId::monospace(size),
                        fg,
                    );
                }
                Status::Starting | Status::Saving => {
                    let text = if matches!(status, Status::Starting) {
                        "Starting..."
                    } else {
                        "Saving..."
                    };
                    let label = Rect::from_min_max(pos2(32., 3.), pos2(132., 29.));
                    painter.with_clip_rect(label).text(
                        label.center(),
                        Align2::CENTER_CENTER,
                        tr(text),
                        FontId::proportional(12.),
                        fg,
                    );
                }
            };
            painter.vline(
                134.,
                6.0..=26.,
                Stroke::new(0.5_f32, fg.gamma_multiply(0.12)),
            );
            paint_icon(
                &painter,
                "list",
                Rect::from_center_size(pos2(148., 16.), vec2(10., 10.)),
                fg.gamma_multiply(0.35),
            );
            let drag = ui
                .interact(
                    Rect::from_min_size(pos2(136., 0.), vec2(28., 32.)),
                    ui.id().with("grip"),
                    Sense::drag(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if drag.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::raster::Raster;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    #[test]
    fn selected_area_and_full_display_use_the_original_margin_and_gap() {
        let work = Region::new(-1920, 0, 1920, 1040);
        assert_eq!(
            region(Region::new(-1400, 120, 800, 500), work, 1.5),
            Region::new(-858, 60, 246, 48)
        );
        assert_eq!(
            region(Region::new(-1400, 0, 800, 500), work, 1.),
            Region::new(-772, 508, 164, 32)
        );
        assert_eq!(region(work, work, 2.), Region::new(-344, 968, 328, 64));
    }

    #[test]
    fn stop_pause_and_resume_can_be_hit_without_capturing_a_screen() {
        for (paused, x, expected) in [
            (false, 18., Action::Stop),
            (true, 18., Action::Stop),
            (false, 44., Action::TogglePause),
            (true, 44., Action::TogglePause),
        ] {
            let ctx = egui::Context::default();
            let pos = pos2(x, 16.);
            let frame = |events| {
                let mut result = None;
                let _ = ctx.run(
                    RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(164., 32.))),
                        ..Default::default()
                    },
                    |ctx| {
                        result = show(
                            ctx,
                            &Prefs::default(),
                            Status::Live {
                                elapsed: Duration::from_secs(76),
                                paused,
                            },
                        );
                    },
                );
                result
            };
            frame(vec![Event::PointerMoved(pos)]);
            let click = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            assert_eq!(frame(vec![click(true)]), None);
            assert_eq!(frame(vec![click(false)]), Some(expected));
        }
    }

    #[test]
    fn transparent_hud_at_200_percent_has_a_visible_status_light() {
        for paused in [false, true] {
            let ctx = egui::Context::default();
            crate::style::apply(&ctx);
            ctx.set_pixels_per_point(2.);
            let mut raster = Raster::transparent();
            let mut image = None;
            for _ in 0..2 {
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(164., 32.))),
                        ..Default::default()
                    },
                    |ctx| {
                        show(
                            ctx,
                            &Prefs::default(),
                            Status::Live {
                                elapsed: Duration::from_secs(76),
                                paused,
                            },
                        );
                    },
                );
                image = raster.frame(&ctx, output, [328, 64], true).unwrap();
            }
            let pixels = image.unwrap();
            assert_eq!(pixels.get_pixel(0, 0)[3], 0);
            let dot = pixels.get_pixel(131, 34);
            assert!(dot[0] > 245 && (dot[1] > 120) == paused);
            if let Some(folder) = std::env::var_os("WINSHOT_RECORDING_SNAPSHOTS") {
                let file = if paused {
                    "recording-hud-paused.png"
                } else {
                    "recording-hud.png"
                };
                pixels
                    .save(std::path::Path::new(&folder).join(file))
                    .unwrap();
            }
        }
    }
}
