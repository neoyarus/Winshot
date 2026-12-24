//! Recording setup only. A saved camera preference shows the placement
//! control. It never acts as consent to turn the camera on for a preview.

use super::{RecordAction, adjusted_config};
use crate::{preferences::Prefs, style};
use egui::{
    self, Color32, CursorIcon, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use std::time::Duration;
use winshot_recording::{Webcam, WebcamPosition as Position, WebcamPreview, WebcamShape};
use winshot_resources::tr;

mod live;
pub(super) use live::LiveBubble;

#[derive(Default)]
pub(super) struct CameraPreview {
    requested: bool,
    closing: bool,
    pending: Option<bool>,
    device: Option<String>,
    stream: Option<WebcamPreview>,
    texture: Option<TextureHandle>,
    icon: Option<TextureHandle>,
    error: Option<String>,
    drag: Option<Gesture>,
}

impl CameraPreview {
    /// Called on an explicit click to enable the webcam or show its preview.
    pub(super) fn request(&mut self) {
        if self.pending.is_none() {
            self.requested = true;
            self.error = None;
        }
    }

    /// A device switch should carry over an explicitly requested preview,
    /// without treating an enabled preference loaded from disk as consent.
    pub(super) fn device_changed(&mut self, was_enabled: bool, enabled: bool) {
        let preview = enabled && (!was_enabled || self.requested);
        self.stop();
        self.error = None;
        if preview {
            self.request();
        }
    }

    fn stop(&mut self) {
        self.requested = false;
        self.texture = None;
        if let Some(stream) = &self.stream {
            stream.stop();
            self.closing = true;
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(stream) = &mut self.stream {
            if let Some(result) = stream.poll_finished() {
                if !self.closing {
                    self.error = result.err().map(|e| format!("{e:#}"));
                    self.requested = false;
                }
                self.stream = None;
                self.texture = None;
                self.closing = false;
            } else {
                ctx.request_repaint_after(Duration::from_millis(if self.closing {
                    15
                } else {
                    33
                }));
            }
        }
    }

    /// Hold the record request until Media Foundation has released the camera
    /// and the preview worker has joined. Escape remains responsive.
    pub(super) fn action(&mut self, ctx: &egui::Context, action: RecordAction) -> RecordAction {
        match action {
            RecordAction::Move(_) => return action,
            RecordAction::Cancel => {
                self.pending = None;
                self.stop();
                return action;
            }
            RecordAction::Start(gif) => {
                self.pending.get_or_insert(gif);
                self.stop();
            }
            RecordAction::Wait => {}
        }
        self.poll(ctx);
        if self.stream.is_none()
            && let Some(gif) = self.pending.take()
        {
            return RecordAction::Start(gif);
        }
        RecordAction::Wait
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        prefs: &mut Prefs,
        area: Rect,
        pixels: (u32, u32),
        scale: f32,
        allow_live: bool,
    ) {
        self.poll(ctx);
        // The recorder rounds the captured width and height down to even.
        let size = (pixels.0 & !1, pixels.1 & !1);
        if !prefs.flag("recordWebcam", false) || !area.is_positive() || size.0 < 2 || size.1 < 2 {
            self.stop();
            self.drag = None;
            self.error = None;
            return;
        }
        let Some(mut camera) = adjusted_config(prefs, false, scale).webcam else {
            return;
        };
        let can_preview = allow_live && !cfg!(test) && self.pending.is_none();
        if !can_preview || (!self.closing && self.stream.is_some() && self.device != camera.device)
        {
            self.stop();
        }
        if self.requested && self.stream.is_none() && can_preview {
            self.device = camera.device.clone();
            match WebcamPreview::start(&camera) {
                Ok(stream) => self.stream = Some(stream),
                Err(err) => {
                    self.error = Some(format!("{err:#}"));
                    self.requested = false;
                }
            }
            ctx.request_repaint();
        }

        let to_screen = egui::emath::RectTransform::from_to(
            Rect::from_min_size(Pos2::ZERO, vec2(pixels.0 as f32, pixels.1 as f32)),
            area,
        );
        let physical = self
            .drag
            .as_ref()
            .map_or_else(|| frame(&camera, size), |drag| drag.current);
        let rect = to_screen.transform_rect(physical);
        camera.size = physical.width() as u32;
        if !self.closing
            && let Some(stream) = &self.stream
            && let Some(frame) = stream.take_frame(&camera)
        {
            let image = egui::ColorImage::from_rgba_premultiplied([frame.side; 2], &frame.rgba);
            if let Some(texture) = &mut self.texture {
                texture.set(image, TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("Webcam preview", image, TextureOptions::LINEAR));
            }
        }

        egui::Area::new(egui::Id::new(("webcam-placement", ctx.viewport_id())))
            .fixed_pos(rect.min)
            .movable(false)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(rect.size(), Sense::click_and_drag());
                let dir = self
                    .drag
                    .as_ref()
                    .and_then(|d| d.resize)
                    .unwrap_or_else(|| direction(physical, size));
                let knob = Rect::from_center_size(
                    rect.center() + dir * rect.size() * 0.31,
                    Vec2::splat(16.),
                );
                let pressed = ctx.input(|i| i.pointer.press_origin());
                if self.pending.is_none()
                    && response.drag_started()
                    && let Some(at) = pressed
                {
                    let resize = (rect.width() >= 48. && knob.contains(at)).then_some(dir);
                    self.drag = Some(Gesture::new(physical, to_screen.inverse() * at, resize));
                }
                if let Some(drag) = &mut self.drag
                    && let Some(at) = response.interact_pointer_pos()
                {
                    drag.update(to_screen.inverse() * at, size, scale);
                    ctx.request_repaint();
                }
                if self.drag.is_some()
                    && (response.drag_stopped() || !ctx.input(|i| i.pointer.primary_down()))
                    && let Some(drag) = self.drag.take()
                {
                    save(prefs, drag.current, size, scale, drag.resize.is_some());
                    ctx.request_repaint();
                }
                if response.clicked() && can_preview {
                    if self.requested {
                        self.stop();
                    } else {
                        self.request();
                    }
                    ctx.request_repaint();
                }
                if response.hovered() && self.drag.is_none() && self.pending.is_none() {
                    let delta = ctx.input(|i| {
                        if i.modifiers.alt && i.raw_scroll_delta.y != 0. {
                            8. * scale * i.raw_scroll_delta.y.signum()
                        } else {
                            i.multi_touch()
                                .map_or(0., |t| physical.width() * (t.zoom_delta - 1.))
                        }
                    });
                    if delta.is_finite() && delta != 0. {
                        let side = size_pixels(physical.width() + delta, scale);
                        save(
                            prefs,
                            centered(physical.center(), side, size),
                            size,
                            scale,
                            true,
                        );
                    }
                }
                self.paint(ui, rect, camera.shape);
                if (response.hovered() || self.drag.is_some()) && self.pending.is_none() {
                    if rect.width() >= 48. {
                        ui.painter().circle(
                            knob.center(),
                            6.,
                            Color32::WHITE,
                            (1_f32, Color32::from_black_alpha(95)),
                        );
                    }
                    let resize = self.drag.as_ref().map_or_else(
                        || response.hover_pos().is_some_and(|p| knob.contains(p)),
                        |d| d.resize.is_some(),
                    );
                    ctx.set_cursor_icon(if resize {
                        if dir.x == dir.y {
                            CursorIcon::ResizeNwSe
                        } else {
                            CursorIcon::ResizeNeSw
                        }
                    } else if self.drag.is_some() {
                        CursorIcon::Grabbing
                    } else {
                        CursorIcon::Grab
                    });
                }
                let mut help = self.error.clone().unwrap_or_else(|| {
                    tr(if self.requested {
                        "Stop preview"
                    } else {
                        "Preview"
                    })
                });
                help.push('\n');
                help.push_str(&tr("Drag to move. Alt + scroll to resize."));
                response.on_hover_text(help);
            });
    }

    fn paint(&mut self, ui: &egui::Ui, rect: Rect, shape: WebcamShape) {
        let painter = ui.painter().with_clip_rect(rect);
        if let Some(texture) = &self.texture {
            painter.image(texture.id(), rect, style::UV, Color32::WHITE);
            return;
        }
        let side = rect.width().min(rect.height());
        let outline = egui::Stroke::new(1_f32, Color32::from_white_alpha(140));
        match shape {
            WebcamShape::Circle => {
                painter.circle(rect.center(), side * 0.5, style::BAR, outline);
            }
            WebcamShape::RoundedRect => {
                painter.rect(
                    rect,
                    side * 0.2,
                    style::BAR,
                    outline,
                    egui::StrokeKind::Inside,
                );
            }
        }
        if side < 18. {
            return;
        }
        let label = if self.closing {
            "Stopping..."
        } else if self.requested {
            "Starting..."
        } else if self.error.is_some() {
            "Retry"
        } else {
            "Preview"
        };
        let center = rect.center() - vec2(0., if side >= 72. { 9. } else { 0. });
        let icon = Rect::from_center_size(center, Vec2::splat(24_f32.min(side * 0.5)));
        if self.closing || self.requested {
            egui::Spinner::new().size(icon.width()).paint_at(ui, icon);
        } else {
            if self.icon.is_none()
                && let Some(bitmap) = winshot_resources::icon("web.camera", 48, [255; 4])
            {
                self.icon = Some(style::texture(ui.ctx(), "Webcam", &bitmap));
            }
            if let Some(texture) = &self.icon {
                painter.image(texture.id(), icon, style::UV, style::TEXT);
            }
        }
        if side >= 72. {
            painter.text(
                rect.center() + vec2(0., 14.),
                egui::Align2::CENTER_CENTER,
                tr(label),
                egui::FontId::proportional(12.),
                style::TEXT,
            );
        }
    }
}

type Dimensions = (u32, u32);

fn frame(camera: &Webcam, (w, h): Dimensions) -> Rect {
    let r = camera.frame(w, h);
    Rect::from_min_size(
        pos2(r.x as f32, r.y as f32),
        vec2(r.width as f32, r.height as f32),
    )
}

fn placed(side: u32, position: Position, size: Dimensions) -> Rect {
    frame(
        &Webcam {
            size: side,
            position,
            ..Webcam::default()
        },
        size,
    )
}

// Webcam::frame truncates fractional pixels. A round trip through normalized
// coordinates (and the bottom-left origin in preferences) can put an exact
// integer just below that boundary. In that case encode the pixel midpoint.
fn fraction(pixel: f32, span: u32, from_end: bool) -> f32 {
    let span = span as f32;
    let pixel = pixel.clamp(0., span);
    let flip = |v: f32| if from_end { 1. - v } else { v };
    let value = flip(pixel / span);
    if (flip(value) * span).floor() == pixel.floor() {
        value
    } else {
        flip((pixel.floor() + 0.5) / span)
    }
}

fn centered(center: Pos2, side: u32, size: Dimensions) -> Rect {
    placed(
        side,
        Position::Free {
            x: fraction(center.x, size.0, false),
            y: fraction(center.y, size.1, false),
        },
        size,
    )
}

fn size_pixels(px: f32, scale: f32) -> u32 {
    ((px / scale).round().clamp(80., 480.) * scale).round() as u32
}

fn direction(rect: Rect, size: Dimensions) -> Vec2 {
    vec2(
        if rect.center().x <= size.0 as f32 * 0.5 {
            1.
        } else {
            -1.
        },
        if rect.center().y <= size.1 as f32 * 0.5 {
            1.
        } else {
            -1.
        },
    )
}

struct Gesture {
    start: Pos2,
    initial: Rect,
    current: Rect,
    resize: Option<Vec2>,
}

impl Gesture {
    fn new(initial: Rect, start: Pos2, resize: Option<Vec2>) -> Self {
        Self {
            initial,
            current: initial,
            start,
            resize,
        }
    }

    fn update(&mut self, pos: Pos2, size: Dimensions, scale: f32) {
        let Some(dir) = self.resize else {
            self.current = centered(
                self.initial.center() + (pos - self.start),
                self.initial.width() as u32,
                size,
            );
            return;
        };
        // Keep the corner opposite the handle fixed while resizing. Compute
        // available room from the same padding used by Webcam::frame.
        let anchor = self.initial.center() - dir * self.initial.size() * 0.5;
        let distance = |p: Pos2| ((p - anchor) * dir).max_elem();
        let desired = self.initial.width() + distance(pos) - distance(self.start);
        let bounds = Rect::from_min_max(
            placed(2, Position::TopLeft, size).min,
            placed(2, Position::BottomRight, size).max,
        );
        let room = vec2(
            if dir.x > 0. {
                bounds.right() - anchor.x
            } else {
                anchor.x - bounds.left()
            },
            if dir.y > 0. {
                bounds.bottom() - anchor.y
            } else {
                anchor.y - bounds.top()
            },
        )
        .min_elem();
        let px = size_pixels(desired, scale).min(room.max(2.) as u32);
        self.current = centered(anchor + dir * (px as f32 * 0.5), px, size);
    }
}

fn save(prefs: &mut Prefs, rect: Rect, size: Dimensions, scale: f32, resized: bool) -> Rect {
    if resized {
        prefs.set(
            "webcamSizePoints",
            (rect.width() / scale).round().clamp(80., 480.) as u32,
        );
    }
    let snap = if resized { 0.5 } else { 24. * scale };
    if prefs.flag("webcamSnapToCorners", true) {
        let nearest = [
            (Position::BottomRight, "bottomRight"),
            (Position::BottomLeft, "bottomLeft"),
            (Position::TopRight, "topRight"),
            (Position::TopLeft, "topLeft"),
        ]
        .into_iter()
        .map(|(position, name)| {
            let target = placed(rect.width() as u32, position, size);
            (rect.min.distance(target.min), name, target)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((distance, name, target)) = nearest
            && distance <= snap
        {
            prefs.set("webcamPosition", name);
            prefs.remove("webcamFreeCenter");
            return target;
        }
    }
    // Keep the original project's bottom-left convention on disk.
    let center = rect.center();
    prefs.set(
        "webcamFreeCenter",
        [
            fraction(center.x, size.0, false),
            fraction(center.y, size.1, true),
        ],
    );
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Dimensions = (1600, 900);

    fn enabled() -> Prefs {
        let mut prefs = Prefs::default();
        prefs.set("recordWebcam", true);
        prefs.set("webcamSizePoints", 120);
        prefs
    }

    #[test]
    fn changing_the_camera_does_not_revive_an_inactive_preview() {
        let mut setup = CameraPreview::default();
        setup.device_changed(true, true);
        assert!(!setup.requested);
        setup.device_changed(false, true);
        assert!(setup.requested);
        setup.device_changed(true, true);
        assert!(setup.requested);
        setup.device_changed(true, false);
        assert!(!setup.requested);
        assert!(setup.stream.is_none());
    }

    #[test]
    fn saved_enabled_state_only_draws_a_placeholder_in_isolated_setup() {
        let mut prefs = enabled();
        let mut setup = CameraPreview::default();
        let ctx = egui::Context::default();
        assert!(!setup.requested);
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), |ctx| {
                setup.show(
                    ctx,
                    &mut prefs,
                    Rect::from_min_size(Pos2::ZERO, vec2(800., 450.)),
                    SIZE,
                    2.,
                    false,
                );
            });
            assert!(setup.stream.is_none() && !setup.requested);
            setup.request();
        }
        assert!(matches!(
            setup.action(&ctx, RecordAction::Start(true)),
            RecordAction::Start(true)
        ));
        assert!(matches!(
            setup.action(&ctx, RecordAction::Wait),
            RecordAction::Wait
        ));
        assert!(matches!(
            setup.action(&ctx, RecordAction::Cancel),
            RecordAction::Cancel
        ));
        assert!(setup.stream.is_none() && !setup.requested);
    }

    #[test]
    fn free_center_round_trips_in_bottom_left_coordinates() {
        let mut prefs = enabled();
        let initial = placed(120, Position::BottomRight, SIZE);
        let mut drag = Gesture::new(initial, initial.center(), None);
        drag.update(pos2(400., 675.), SIZE, 1.);
        save(&mut prefs, drag.current, SIZE, 1., false);
        assert_eq!(
            prefs.get::<[f32; 2]>("webcamFreeCenter"),
            Some([0.25, 0.25])
        );
        let camera = adjusted_config(&prefs, false, 1.).webcam.unwrap();
        assert_eq!(frame(&camera, SIZE), drag.current);
    }

    #[test]
    fn saving_placement_at_fractional_dpi_does_not_shift_the_recorded_pixel() {
        let mut prefs = enabled();
        prefs.set("webcamSnapToCorners", false);
        for size in [(1920, 1080), (2560, 1440)] {
            for (points, scale) in [(120, 1.), (120, 1.25), (121, 1.25), (121, 1.5), (120, 1.75)] {
                prefs.set("webcamSizePoints", points);
                let side = size_pixels(points as f32 * scale, scale);
                for offset in (12..size.1 - 12 - side).step_by(37) {
                    let rect = Rect::from_min_size(
                        pos2((offset + 95) as f32, offset as f32),
                        Vec2::splat(side as f32),
                    );
                    assert_eq!(centered(rect.center(), side, size), rect);
                    save(&mut prefs, rect, size, scale, false);
                    let camera = adjusted_config(&prefs, false, scale).webcam.unwrap();
                    assert_eq!(frame(&camera, size), rect);
                }
            }
        }
    }

    #[test]
    fn motion_clamps_at_every_edge_and_snap_radius_follows_monitor_scale() {
        let mut prefs = enabled();
        let original = placed(240, Position::TopRight, SIZE);
        let mut drag = Gesture::new(original, original.center(), None);
        drag.update(pos2(-9999., 9999.), SIZE, 2.);
        assert_eq!(drag.current, placed(240, Position::BottomLeft, SIZE));
        let near = drag.current.translate(vec2(38., -24.));
        save(&mut prefs, near, SIZE, 1., false);
        assert!(prefs.get::<[f32; 2]>("webcamFreeCenter").is_some());
        save(&mut prefs, near, SIZE, 2., false);
        assert_eq!(prefs.text("webcamPosition", ""), "bottomLeft");
        assert!(prefs.get::<[f32; 2]>("webcamFreeCenter").is_none());
        assert_eq!(
            frame(&adjusted_config(&prefs, false, 2.).webcam.unwrap(), SIZE),
            drag.current
        );
        prefs.set("webcamSnapToCorners", false);
        save(&mut prefs, near, SIZE, 2., false);
        assert!(prefs.get::<[f32; 2]>("webcamFreeCenter").is_some());
    }

    #[test]
    fn resizing_keeps_the_outer_corner_fixed_and_saves_logical_points() {
        for corner in [
            Position::TopLeft,
            Position::TopRight,
            Position::BottomLeft,
            Position::BottomRight,
        ] {
            let mut prefs = enabled();
            let rect = placed(180, corner, SIZE);
            let dir = direction(rect, SIZE);
            let press = rect.center() + dir * rect.size() * 0.31;
            let mut drag = Gesture::new(rect, press, Some(dir));
            drag.update(press + dir * 60., SIZE, 1.5);
            assert_eq!(drag.current, placed(240, corner, SIZE));
            save(&mut prefs, drag.current, SIZE, 1.5, true);
            assert_eq!(prefs.int("webcamSizePoints", 0), 160);
            let camera = adjusted_config(&prefs, false, 1.5).webcam.unwrap();
            assert_eq!(frame(&camera, SIZE), drag.current);
        }
        assert_eq!(size_pixels(-90., 1.5), 120);
        assert_eq!(size_pixels(1999., 2.), 960);
    }

    #[test]
    fn tiny_and_narrow_captures_never_place_the_bubble_outside() {
        for size in [(2, 2), (2, 200), (30, 38), (90, 260), (800, 92)] {
            let area = Rect::from_min_size(Pos2::ZERO, vec2(size.0 as f32, size.1 as f32));
            let original = placed(480, Position::BottomRight, size);
            for resize in [None, Some(direction(original, size))] {
                let mut drag = Gesture::new(original, original.center(), resize);
                drag.update(pos2(-900., 3800.), size, 2.);
                assert!(area.contains_rect(drag.current));
            }
        }
    }
}
