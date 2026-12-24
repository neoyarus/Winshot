//! An image pinned above other windows. Drag it anywhere, zoom with the wheel
//! and fade it with Alt and the wheel. Unlike the other gallery windows, a pin
//! is part of later captures.
use super::{black, native, picture::Picture, pointer, symbol, white};
use crate::{
    host::{Flow, Host, Layout, Role, View},
    platform::{
        self,
        desktop::{self, Region},
    },
};
use anyhow::Result;
use egui::{
    Align2, Context, Event, FontId, Key, PointerButton, Pos2, Rect, StrokeKind, Vec2, pos2, vec2,
};
use image::RgbaImage;
use std::sync::Arc;
use winshot_resources::tr;
use winshot_storage::Project;

const ZOOM: (f32, f32) = (0.1, 5.);
const SCREEN_FRACTION: f32 = 0.8;

#[derive(Clone, Copy)]
pub(crate) struct PinSource {
    area: Region,
    inset: Option<Vec2>,
}

impl PinSource {
    pub(crate) fn capture(area: Region, project: &Project) -> Self {
        let inset = if project
            .edit
            .get("beautifyEnabled")
            .and_then(|v| v.as_bool())
            == Some(true)
        {
            winshot_imaging::Beautify::from_edit_state(&project.edit).map(|frame| {
                let (x, y) = frame.content_offset(project.scale);
                vec2(x as f32, y as f32)
            })
        } else {
            None
        };
        Self { area, inset }
    }
}

pub fn open(host: &mut Host, image: Arc<RgbaImage>, scale: Option<f32>, origin: Option<PinSource>) {
    let here = desktop::monitor(desktop::cursor());
    let captured = origin.map(|source| desktop::monitor(source.area.center()).scale);
    let scale = scale.or(captured);
    // Show the capture as large as it was, also on a display with another scale.
    let ratio = scale.map_or(1., |scale| here.scale / scale);
    let pixels = vec2(image.width() as f32, image.height() as f32);
    let frame = origin
        .filter(|_| host.prefs.int("pinPlacement", 0) == 1)
        .and_then(|source| at_capture(pixels, source, &desktop::screens()))
        .unwrap_or_else(|| in_center(pixels * ratio, here.work));
    host.open(Pin::new(image, scale.unwrap_or(1.), frame));
}

fn rect(area: Region) -> Rect {
    Rect::from_min_size(
        pos2(area.x as f32, area.y as f32),
        vec2(area.w as f32, area.h as f32),
    )
}

fn region(rect: Rect) -> Region {
    Region::new(
        rect.min.x.round() as i32,
        rect.min.y.round() as i32,
        rect.width().round().max(1.) as u32,
        rect.height().round().max(1.) as u32,
    )
}

fn fit_scale(size: Vec2, screen: Rect) -> f32 {
    let room = screen.size() * SCREEN_FRACTION / size.max(vec2(1., 1.));
    room.min_elem().min(1.)
}

fn in_center(size: Vec2, work: Region) -> Rect {
    let work = rect(work);
    let size = size.max(vec2(1., 1.));
    Rect::from_center_size(work.center(), size * fit_scale(size, work))
}

/// Align the photographed content with the selection, including when the
/// frame has more padding above the content than below it. A multi-screen
/// selection stays at its captured size. Return None if the display is gone.
fn at_capture(size: Vec2, source: PinSource, screens: &[Region]) -> Option<Rect> {
    let area = source.area;
    let overlaps: Vec<(Region, u64)> = screens
        .iter()
        .filter_map(|screen| {
            let part = screen.clip(area)?;
            Some((*screen, u64::from(part.w) * u64::from(part.h)))
        })
        .collect();
    let screen = rect(overlaps.iter().max_by_key(|(_, overlap)| *overlap)?.0);
    let selection = rect(area);
    let fit = if overlaps.len() > 1 {
        1.
    } else {
        fit_scale(size, screen)
    };
    let content_center = source
        .inset
        .map_or(size * 0.5, |offset| offset + selection.size() * 0.5);
    let frame = Rect::from_min_size(selection.center() - content_center * fit, size * fit);
    if overlaps.len() > 1 {
        return Some(frame);
    }
    let min = pos2(
        frame
            .min
            .x
            .clamp(screen.min.x, screen.max.x - frame.width()),
        frame
            .min
            .y
            .clamp(screen.min.y, screen.max.y - frame.height()),
    );
    Some(Rect::from_min_size(min, frame.size()))
}

/// The frame at a new size, with the point under the cursor staying there.
fn zoomed(frame: Rect, size: Vec2, pivot: Pos2) -> Rect {
    let part = (pivot - frame.min) / frame.size().max(vec2(1., 1.));
    Rect::from_min_size(pivot - part * size, size)
}

/// Wheel notches. Touchpads report smaller steps.
pub fn notches(unit: egui::MouseWheelUnit, delta: Vec2) -> Vec2 {
    match unit {
        egui::MouseWheelUnit::Line => delta,
        egui::MouseWheelUnit::Page => delta * 3.,
        egui::MouseWheelUnit::Point => delta / 50.,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Command {
    Copy,
    Save,
    Close,
}

struct Pin {
    picture: Picture,
    scale: f32,
    window: native::Window,
    /// Physical pixels, unrounded so that zooming in and out returns exactly.
    frame: Rect,
    base: Vec2,
    zoom: f32,
    opacity: f32,
    /// Cursor and frame when the drag began.
    drag: Option<((i32, i32), Rect)>,
}

impl Pin {
    fn new(image: Arc<RgbaImage>, scale: f32, frame: Rect) -> Self {
        Self {
            picture: Picture::new(image),
            scale,
            window: native::Window::default(),
            frame,
            base: frame.size(),
            zoom: 1.,
            opacity: 1.,
            drag: None,
        }
    }

    fn zoom_to(&mut self, zoom: f32, pivot: Pos2) {
        self.zoom = zoom.clamp(ZOOM.0, ZOOM.1);
        self.frame = zoomed(self.frame, self.base * self.zoom, pivot);
    }

    fn run(&mut self, command: Command, host: &mut Host) -> Result<Flow> {
        match command {
            Command::Copy => host.copy_image_silently(&self.picture.image, self.scale)?,
            Command::Save => {
                native::below_dialog(host.current_hwnd, || {
                    host.save_image(&self.picture.image, self.scale, true)
                })?;
            }
            Command::Close => return Ok(Flow::Close),
        }
        Ok(Flow::Keep)
    }

    fn command(
        &self,
        ctx: &Context,
        hwnd: windows_sys::Win32::Foundation::HWND,
    ) -> Option<Command> {
        if ctx.input(|i| i.pointer.button_clicked(PointerButton::Secondary)) {
            return native::activating_menu(
                hwnd,
                &[
                    native::Item::new("Copy to Clipboard", "doc.on.doc", Command::Copy)
                        .key("Ctrl+C"),
                    native::Item::new("Save As...", "square.and.arrow.down", Command::Save)
                        .key("Ctrl+S"),
                    native::Item::separator(),
                    native::Item::new("Close", "xmark", Command::Close).key("Esc"),
                ],
            );
        }
        ctx.input(|i| {
            let ctrl = |key| i.modifiers.command_only() && i.key_pressed(key);
            if i.key_pressed(Key::Escape) || ctrl(Key::Q) {
                Some(Command::Close)
            } else if i.events.contains(&Event::Copy) {
                Some(Command::Copy)
            } else {
                ctrl(Key::S).then_some(Command::Save)
            }
        })
    }

    /// The buttons at the top right. A small pin only has room for some.
    fn controls(&mut self, ui: &mut egui::Ui, host: &mut Host) -> Result<Flow> {
        let bounds = ui.max_rect();
        let mut right = bounds.right() - 6.;
        let mut button = |ui: &mut egui::Ui, id: &str, width: f32, gap: f32| {
            let area =
                Rect::from_min_size(pos2(right - width, bounds.top() + 6.), vec2(width, 24.));
            if area.left() < bounds.left() || area.bottom() > bounds.bottom() {
                return None;
            }
            right -= width + gap;
            let response = ui
                .interact(area, ui.id().with(id), egui::Sense::CLICK)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let fill = black(if response.hovered() { 0.7 } else { 0.6 });
            ui.painter().rect_filled(area, 12, fill);
            Some((area, response))
        };
        let glyph = |area: Rect| Rect::from_center_size(area.center(), Vec2::splat(12.));

        let mut flow = Flow::Keep;
        if let Some((area, response)) = button(ui, "close", 24., 4.) {
            symbol(ui, "xmark", glyph(area), white(1.));
            if response.on_hover_text(tr("Close")).clicked() {
                flow = Flow::Close;
            }
        }
        if let Some((area, response)) = button(ui, "edit", 24., 6.) {
            symbol(ui, "pencil", glyph(area), white(1.));
            if response.on_hover_text(tr("Open in Editor")).clicked() {
                let project = Project {
                    scale: self.scale,
                    ..Project::new((*self.picture.image).clone())
                };
                host.edit_project(project, None, None)?;
                flow = Flow::Close;
            }
        }
        if let Some((area, response)) = button(ui, "zoom", 46., 0.) {
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                format!("{:.0}%", self.zoom * 100.),
                FontId::monospace(11.),
                white(1.),
            );
            if response.clicked() {
                self.zoom_to(1., self.frame.center());
            }
        }
        Ok(flow)
    }
}

impl View for Pin {
    fn layout(&self) -> Layout {
        let mut layout = Layout::float(Role::Pin, "Winshot", region(self.frame), false);
        // Dropping a file here would open it, which a pin should not do.
        layout.builder = layout.builder.with_drag_and_drop(false);
        layout
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        let hwnd = host.current_hwnd;
        platform::non_activating_tool(hwnd);
        let (x, y) = desktop::cursor();
        let cursor = pos2(x as f32, y as f32);
        let (events, pinch) = ctx.input(|i| {
            let pinch = i.multi_touch().map(|touch| touch.zoom_delta);
            (i.events.clone(), pinch)
        });
        for event in events {
            if let Event::MouseWheel {
                unit,
                delta,
                modifiers,
            } = event
            {
                let y = notches(unit, delta).y;
                if modifiers.alt {
                    self.opacity = (self.opacity + y / 10.).clamp(0.1, 1.);
                } else {
                    self.zoom_to(self.zoom * (1. + y * 0.3).max(0.2), cursor);
                }
            }
        }
        if let Some(factor) = pinch {
            self.drag = None;
            self.zoom_to(self.zoom * factor, cursor);
        }
        if let Some(((from_x, from_y), frame)) = self.drag {
            let delta = vec2((x - from_x) as f32, (y - from_y) as f32);
            self.frame = frame.translate(delta);
            ctx.request_repaint();
        }

        let shown = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(crate::style::STAGE))
            .show(ctx, |ui| -> Result<Flow> {
                let bounds = ui.max_rect();
                let body = ui.interact(bounds, ui.id().with("pin"), pointer());
                self.picture.paint(ctx, ui.painter(), bounds);
                let radius = if self.window.rounded { 4 } else { 0 };
                ui.painter()
                    .rect_stroke(bounds, radius, (1., white(0.3)), StrokeKind::Inside);
                let down = ctx.input(|i| i.pointer.primary_down());
                if !down || pinch.is_some() {
                    self.drag = None;
                } else if self.drag.is_none() && body.is_pointer_button_down_on() {
                    self.drag = Some(((x, y), self.frame));
                }
                if self.drag.is_none() && ui.rect_contains_pointer(bounds) {
                    return self.controls(ui, host);
                }
                Ok(Flow::Keep)
            });
        if shown.inner? == Flow::Close {
            return Ok(Flow::Close);
        }
        self.window.sync(
            hwnd,
            region(self.frame),
            self.opacity,
            windows_sys::Win32::Graphics::Dwm::DWMWCP_ROUNDSMALL,
        );
        match self.command(ctx, hwnd) {
            Some(command) => self.run(command, host),
            None => Ok(Flow::Keep),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;

    const MAIN: Region = Region::new(0, 0, 1440, 900);
    const WORK: Region = Region::new(0, 25, 1440, 805);
    const EXTERNAL: Region = Region::new(-1920, -480, 1920, 1080);
    const SCREENS: [Region; 2] = [MAIN, EXTERNAL];

    fn unframed(area: Region) -> PinSource {
        PinSource { area, inset: None }
    }

    fn close(a: Rect, b: Rect) -> bool {
        (a.min - b.min).length() < 0.01 && (a.max - b.max).length() < 0.01
    }

    #[test]
    fn center_caps_large_images() {
        let frame = in_center(vec2(2880., 1800.), WORK);
        assert!((frame.height() - 644.).abs() < 0.01);
        assert!((frame.width() - 1030.4).abs() < 0.01);
        assert!((frame.center() - rect(WORK).center()).length() < 0.01);
        assert_eq!(in_center(vec2(300., 200.), WORK).size(), vec2(300., 200.));
    }

    #[test]
    fn capture_stays_on_its_display() {
        let area = Region::new(-1800, -420, 400, 150);
        let same = at_capture(vec2(400., 150.), unframed(area), &SCREENS).unwrap();
        assert!(close(same, rect(area)));
        let padded = at_capture(vec2(550., 340.), unframed(area), &SCREENS).unwrap();
        assert_eq!(padded.top(), -480.);
        assert!(rect(EXTERNAL).contains_rect(padded));
    }

    #[test]
    fn framed_pin_aligns_source_content_including_the_window_title() {
        let area = Region::new(400, 300, 300, 200);
        let mut project = Project::new(RgbaImage::new(area.w, area.h));
        project.edit = serde_json::json!({"beautifyEnabled":true,"beautifyPadding":48.});
        let pin = |doc: &Project, size| {
            at_capture(size, PinSource::capture(area, doc), &SCREENS).unwrap()
        };
        let with_title = pin(&project, vec2(396., 324.));
        assert_eq!(with_title.min, pos2(352., 224.));
        assert_eq!(with_title.min + vec2(48., 76.), rect(area).min);
        project.edit["beautifyIsWindowSnap"] = serde_json::json!(true);
        assert_eq!(pin(&project, vec2(396., 296.)).min, pos2(352., 252.));
        project.edit["beautifyEnabled"] = serde_json::json!(false);
        assert_eq!(pin(&project, vec2(300., 200.)), rect(area));
    }

    #[test]
    fn pin_scales_the_content_offset_and_preserves_fractional_dpi_across_monitors() {
        let area = Region::new(220, 180, 1000, 540);
        let mut project = Project::new(RgbaImage::new(area.w, area.h));
        project.scale = 1.5;
        project.edit = serde_json::json!({"beautifyEnabled":true,"beautifyPadding":81.});
        let source = PinSource::capture(area, &project);
        assert_eq!(source.inset, Some(vec2(121.5, 163.5)));
        let size = vec2(1243., 825.);
        let pin = at_capture(size, source, &SCREENS).unwrap();
        let k = fit_scale(size, rect(MAIN));
        assert!(k < 1.);
        let center = pin.min + (source.inset.unwrap() + rect(area).size() * 0.5) * k;
        assert!(center.distance(rect(area).center()) < 0.001);
        let spanning = Region::new(-300, 180, 1000, 540);
        let combined = at_capture(size, PinSource::capture(spanning, &project), &SCREENS).unwrap();
        assert_eq!(combined.size(), size);
        assert_eq!(combined.min + source.inset.unwrap(), rect(spanning).min);
    }

    #[test]
    fn capture_across_displays_stays_in_place() {
        let area = Region::new(-200, 140, 600, 300);
        let same = at_capture(vec2(600., 300.), unframed(area), &SCREENS).unwrap();
        assert!(close(same, rect(area)));
        let padded = at_capture(vec2(696., 396.), unframed(area), &SCREENS).unwrap();
        assert!(close(padded, rect(Region::new(-248, 92, 696, 396))));
    }

    #[test]
    fn a_missing_display_has_no_place() {
        let area = Region::new(5000, 5000, 300, 200);
        assert_eq!(at_capture(vec2(300., 200.), unframed(area), &SCREENS), None);
        assert_eq!(at_capture(vec2(1., 1.), unframed(MAIN), &[]), None);
    }

    #[test]
    fn full_display_capture_is_capped() {
        let frame = at_capture(vec2(1440., 900.), unframed(MAIN), &SCREENS).unwrap();
        assert!((frame.size() - vec2(1152., 720.)).length() < 0.01);
        assert!(rect(MAIN).contains_rect(frame));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let frame = Rect::from_min_size(pos2(100., 50.), vec2(200., 100.));
        let pivot = pos2(150., 100.);
        let large = zoomed(frame, vec2(400., 200.), pivot);
        assert_eq!(large, Rect::from_min_size(pos2(50., 0.), vec2(400., 200.)));
        assert!(close(zoomed(large, frame.size(), pivot), frame));
    }

    #[test]
    fn frames_round_to_pixels() {
        let frame = Rect::from_min_size(pos2(-10.4, 3.6), vec2(0.2, 7.5));
        assert_eq!(region(frame), Region::new(-10, 4, 1, 8));
    }

    #[test]
    fn wheel_zooms_and_alt_fades() {
        let (_folder, mut host) = testing::host();
        let frame = Rect::from_min_size(pos2(0., 0.), vec2(200., 100.));
        let mut pin = Pin::new(Arc::new(RgbaImage::new(200, 100)), 1., frame);
        let mut ui = testing::Ui::new(200., 100.);
        let mut wheel = |pin: &mut Pin, y, modifiers| {
            let event = Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0., y),
                modifiers,
            };
            ui.run(pin, &mut host, vec![event]).0
        };
        wheel(&mut pin, 1., egui::Modifiers::NONE);
        assert!((pin.zoom - 1.3).abs() < 1e-4);
        assert!((pin.frame.size() - vec2(260., 130.)).length() < 0.01);
        for _ in 0..20 {
            wheel(&mut pin, -1., egui::Modifiers::NONE);
            wheel(&mut pin, -1., egui::Modifiers::ALT);
        }
        assert_eq!((pin.zoom, pin.opacity), (0.1, 0.1));
        wheel(&mut pin, 3., egui::Modifiers::ALT);
        assert!((pin.opacity - 0.4).abs() < 1e-4 && pin.zoom == 0.1);
        assert_eq!(ui.key(&mut pin, &mut host, Key::Escape), Flow::Close);
    }
}
