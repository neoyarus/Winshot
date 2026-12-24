//! The vertical recording strip uses the same nine actions and 32-point
//! buttons as the WPF capture overlay.
use super::{Prefs, RecordAction, RecordPanel, tr};
use egui::{self, Color32, CursorIcon, Rect, Response, Sense, Ui, pos2, vec2};
use std::time::Duration;
use winshot_canvas::{Theme, paint_icon};
use winshot_recording::EndpointMeter;

#[derive(Default)]
pub(super) struct Meter {
    device: Option<String>,
    meter: Option<EndpointMeter>,
}
impl Meter {
    pub fn read(&mut self, ctx: &egui::Context, prefs: &Prefs, allow_live: bool) -> f32 {
        if cfg!(test) || !allow_live || !prefs.flag("recordMicAudio", false) {
            *self = Self::default();
            return 0.;
        }
        let id = prefs.text("selectedMicDeviceUID", "");
        if self.device.as_deref() != Some(id) {
            self.meter = EndpointMeter::start((!id.is_empty()).then(|| id.to_owned())).ok();
            self.device = Some(id.to_owned());
        }
        if let Some(meter) = &self.meter {
            ctx.request_repaint_after(Duration::from_millis(100));
            meter.level()
        } else {
            0.
        }
    }
}

const WIDTH: f32 = 40.;
const HEIGHT: f32 = 312.;

fn placement(area: Rect, screen: Rect) -> egui::Pos2 {
    let right = area.right() < screen.right() - 50.;
    let left = area.left() > screen.left() + 50.;
    let narrow = !right && !left && area.width() < screen.width() * 0.5;
    let x = if narrow {
        area.right() - WIDTH
    } else if right {
        area.right() + 6.
    } else if left {
        area.left() - WIDTH - 6.
    } else {
        area.right() - WIDTH - 6.
    };
    let y = if narrow {
        area.bottom() + 6.
    } else {
        area.top()
    };
    pos2(
        x.clamp(
            screen.left() + 4.,
            (screen.right() - WIDTH - 4.).max(screen.left() + 4.),
        ),
        y.clamp(
            screen.top() + 4.,
            (screen.bottom() - HEIGHT - 4.).max(screen.top() + 4.),
        ),
    )
}

struct Strip<'a> {
    ui: &'a mut Ui,
    theme: Theme,
    button: usize,
}

impl Strip<'_> {
    fn button(
        &mut self,
        symbol: &str,
        label: &str,
        selected: bool,
        menu: bool,
        level: f32,
    ) -> Response {
        let origin = self.ui.min_rect().min + vec2(4., 4. + self.button as f32 * 34.);
        let rect = Rect::from_min_size(origin, vec2(32., 32.));
        self.button += 1;
        let moving = symbol == "arrows-out-cardinal";
        let response = self.ui.interact(
            rect,
            self.ui.id().with(self.button),
            if moving {
                Sense::drag()
            } else {
                Sense::click()
            },
        );
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr(label)));
        let fg = Color32::from(self.theme.icon);
        let accent = Color32::from(self.theme.accent);
        let background = if response.is_pointer_button_down_on() {
            accent.gamma_multiply(0.6)
        } else if selected {
            accent
        } else if response.hovered() {
            fg.gamma_multiply(0.12)
        } else {
            Color32::TRANSPARENT
        };
        let painter = self.ui.painter();
        painter.rect_filled(rect, 6., background);
        if level > 0.001 {
            let mut fill = rect;
            fill.min.y = rect.bottom() - level * rect.height();
            painter.with_clip_rect(fill).rect_filled(
                rect,
                6.,
                Color32::from_rgba_unmultiplied(48, 209, 88, 115),
            );
        }
        let tint = if symbol == "record" {
            Color32::from_rgb(255, 69, 58)
        } else {
            fg
        };
        paint_icon(painter, symbol, rect.shrink(9.), tint);
        if menu {
            let point = rect.right_bottom() - vec2(3., 3.);
            painter.add(egui::Shape::convex_polygon(
                vec![point - vec2(4., 0.), point, point - vec2(0., 4.)],
                fg.gamma_multiply(0.4),
                egui::Stroke::NONE,
            ));
        }
        response
            .on_hover_text(tr(label))
            .on_hover_cursor(if moving {
                CursorIcon::Move
            } else {
                CursorIcon::PointingHand
            })
    }
}

impl RecordPanel {
    pub(super) fn toolbar(
        &mut self,
        ctx: &egui::Context,
        prefs: &mut Prefs,
        area: Rect,
        screen: Rect,
        allow_live: bool,
        level: f32,
    ) -> RecordAction {
        let theme = crate::settings::theme(prefs);
        let mut action = RecordAction::Wait;
        egui::Area::new(egui::Id::new(("record-panel", ctx.viewport_id())))
            .movable(false)
            .fade_in(false)
            .fixed_pos(placement(area, screen))
            .show(ctx, |ui| {
                ui.set_min_size(vec2(WIDTH, HEIGHT));
                let bounds = Rect::from_min_size(ui.min_rect().min, vec2(WIDTH, HEIGHT));
                ui.painter()
                    .rect_filled(bounds, 6., Color32::from(theme.background));
                let mut strip = Strip {
                    ui,
                    theme,
                    button: 0,
                };
                if strip
                    .button("record", "Start Recording", false, false, 0.)
                    .clicked()
                {
                    action = RecordAction::Start(self.gif);
                }
                if strip
                    .button("x", "Cancel Recording", false, false, 0.)
                    .clicked()
                {
                    action = RecordAction::Cancel;
                }
                for (key, off, active, label, menu) in [
                    (
                        "recordMouseHighlight",
                        "cursor-click",
                        "cursor-click",
                        "Highlight Mouse Clicks",
                        false,
                    ),
                    (
                        "recordKeystroke",
                        "keyboard",
                        "keyboard",
                        "Show Keystrokes",
                        true,
                    ),
                    (
                        "recordSystemAudio",
                        "speaker-slash",
                        "speaker-high-fill",
                        "Record System Audio",
                        false,
                    ),
                    (
                        "recordMicAudio",
                        "microphone-slash",
                        "microphone-fill",
                        "Record Microphone",
                        true,
                    ),
                    (
                        "recordWebcam",
                        "webcam",
                        "webcam-fill",
                        "Webcam Overlay",
                        true,
                    ),
                ] {
                    let on = prefs.flag(key, false);
                    let mic = if key == "recordMicAudio" { level } else { 0. };
                    let response =
                        strip.button(if on { active } else { off }, label, on, menu, mic);
                    if key == "recordKeystroke" {
                        // Keystrokes are limited to completed shortcuts and navigation.
                        // Never offer to intercept ordinary text or passwords.
                        response.context_menu(|ui| {
                            for (enabled, name) in [(false, "None"), (true, "Shortcuts Only")] {
                                if ui.selectable_label(enabled == on, tr(name)).clicked() {
                                    prefs.set(key, enabled);
                                    ui.close();
                                }
                            }
                        });
                    } else {
                        self.devices
                            .menu(&response, key, prefs, allow_live, &mut self.camera);
                    }
                    if response.clicked() {
                        prefs.set(key, !on);
                        if key == "recordWebcam" && !on {
                            self.camera.request();
                        }
                    }
                }
                let settings = strip.button("gear-six", "Recording Settings", false, false, 0.);
                self.options.menu(&settings, prefs, &mut self.gif);
                let movement =
                    strip.button("arrows-out-cardinal", "Move Selection", false, false, 0.);
                if movement.dragged() {
                    action = RecordAction::Move(movement.drag_delta());
                }
            });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::raster::Raster;
    use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput};

    fn bounds() -> (Rect, Rect) {
        (
            Rect::from_min_size(pos2(120., 80.), vec2(360., 260.)),
            Rect::from_min_size(Pos2::ZERO, vec2(800., 500.)),
        )
    }

    #[test]
    fn places_the_toolbar_next_to_or_inside_the_selection() {
        let (area, screen) = bounds();
        assert_eq!(placement(area, screen), pos2(486., 80.));
        assert_eq!(placement(screen, screen), pos2(754., 4.));
        assert_eq!(
            placement(area.translate(vec2(320., 20.)), screen),
            pos2(394., 100.)
        );
    }

    #[test]
    fn setup_clicks_use_the_original_button_order_and_drag_is_incremental() {
        let (area, screen) = bounds();
        let ctx = Context::default();
        let mut prefs = Prefs::default();
        let mut panel = RecordPanel::new(true, &prefs, false);
        let mut frame = |events| {
            let mut action = RecordAction::Wait;
            let _ = ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    action = panel.toolbar(ctx, &mut prefs, area, screen, false, 0.);
                },
            );
            action
        };
        frame(vec![]);
        frame(vec![]);
        let point = |index: usize| placement(area, screen) + vec2(20., 20. + index as f32 * 34.);
        let click = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for index in 0..=6 {
            let pos = point(index);
            frame(vec![Event::PointerMoved(pos)]);
            frame(vec![click(pos, true)]);
            let action = frame(vec![click(pos, false)]);
            match index {
                0 => assert!(matches!(action, RecordAction::Start(true))),
                1 => assert!(matches!(action, RecordAction::Cancel)),
                _ => assert!(matches!(action, RecordAction::Wait)),
            }
        }
        let pos = point(8);
        frame(vec![Event::PointerMoved(pos)]);
        frame(vec![click(pos, true)]);
        frame(vec![Event::PointerMoved(pos + vec2(9., -14.))]);
        let action = frame(vec![Event::PointerMoved(pos + vec2(15., -17.))]);
        assert!(matches!(action, RecordAction::Move(d) if d==vec2(6.,-3.)));
        for key in [
            "recordMouseHighlight",
            "recordKeystroke",
            "recordSystemAudio",
            "recordMicAudio",
            "recordWebcam",
        ] {
            assert!(prefs.flag(key, false), "missing {key}");
        }
        assert_eq!(panel.meter.read(&ctx, &prefs, true), 0.);
        assert!(panel.meter.meter.is_none());
    }

    #[test]
    fn offscreen_setup_matches_the_two_original_toolbar_palettes() {
        for appearance in ["dark", "light"] {
            let (area, screen) = bounds();
            let mut prefs = Prefs::default();
            prefs.set("recordMicAudio", true);
            prefs.set("hudAppearance", appearance);
            let mut panel = RecordPanel::new(false, &prefs, false);
            let ctx = Context::default();
            crate::style::apply(&ctx);
            ctx.set_pixels_per_point(2.);
            let mut raster = Raster::transparent();
            let mut output = None;
            for _ in 0..3 {
                let frame = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        panel.toolbar(ctx, &mut prefs, area, screen, false, 0.4);
                    },
                );
                output = raster.frame(&ctx, frame, [1600, 1000], true).unwrap();
            }
            let pos = placement(area, screen) * 2.;
            let image =
                image::imageops::crop_imm(&output.unwrap(), pos.x as u32, pos.y as u32, 80, 624)
                    .to_image();
            assert_eq!(image.get_pixel(0, 0)[3], 0);
            assert_eq!(
                image.get_pixel(6, 50)[0],
                if appearance == "dark" { 31 } else { 245 }
            );
            assert!(image.get_pixel(16, 394)[1] > image.get_pixel(16, 366)[1]);
            if let Some(dir) = std::env::var_os("WINSHOT_RECORDING_SNAPSHOTS") {
                image
                    .save(std::path::Path::new(&dir).join(format!("setup-{appearance}.png")))
                    .unwrap();
            }
        }
    }
}
