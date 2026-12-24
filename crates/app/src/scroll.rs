//! Floating, nonactivating controls for scrolling a live document. The worker
//! owns all screen reads and registration. The UI owns the two viewports.

mod input;
mod placement;
#[cfg(test)]
mod tests;
mod worker;

use crate::{
    host::{Flow, Host, Layout, Role, View},
    platform::{
        self,
        desktop::{self, Region},
    },
    style,
};
use anyhow::{Result, anyhow};
use crossbeam_channel::TryRecvError;
use egui::{self, Color32, TextureHandle, vec2};
use placement::Placement;
use std::time::Duration;
use winshot_resources::tr;
use winshot_storage::Project;
use worker::{Command, Finished, Options, Updates, Worker};

impl Host {
    pub fn start_scroll(&mut self, region: Region) {
        if self.isolated || self.has(Role::Scroll) || self.is_quitting() {
            return;
        }
        let Some(area) = region.clip(desktop::desktop()) else {
            self.notice(tr("Selection is outside the capture"), true);
            return;
        };
        let monitor = desktop::monitor(area.center());
        let place = Placement::new(area, monitor);
        let options = Options {
            area,
            scale: monitor.scale,
            automatic: self.prefs.flag("scrollAutoScrollEnabled", false),
            speed: self.prefs.int("scrollAutoScrollSpeed", 3).clamp(1, 4) as u8,
            max_length: self.prefs.int("scrollMaxHeight", 30_000).clamp(0, 100_000) as u32,
            pinned: self.prefs.flag("scrollFrozenDetection", true),
            preview: place.preview((area.w, area.h)).is_some(),
        };
        self.open(Controls {
            place,
            options,
            updates: Updates::default(),
            worker: None,
            stopping: false,
            preview_open: false,
        });
    }
}

struct Controls {
    place: Placement,
    options: Options,
    updates: Updates,
    worker: Option<Worker>,
    stopping: bool,
    preview_open: bool,
}

impl Controls {
    fn deliver(&self, host: &mut Host, finished: Finished) -> Result<()> {
        if host.is_quitting() {
            return Ok(());
        }
        if let Some(err) = finished.warning {
            host.show_error(err);
        }
        let mut project = Project::new(finished.image);
        project.scale = self.options.scale;
        host.deliver_scroll(project, finished.copy)
    }

    fn poll(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if self.worker.is_none() && !host.current_hwnd.is_null() {
            input::avoid_activation(host.current_hwnd);
            self.worker = Some(Worker::start(self.options, self.updates.clone())?);
        }
        if let Some(worker) = &self.worker {
            match worker.result.try_recv() {
                Ok(result) => {
                    if let Some(finished) = result? {
                        self.deliver(host, finished)?;
                    }
                    return Ok(Flow::Close);
                }
                Err(TryRecvError::Disconnected) => {
                    return Err(anyhow!("Scroll capture stopped unexpectedly."));
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let (size, automatic) = {
            let info = self.updates.lock().unwrap();
            (info.size, info.automatic)
        };
        if !self.preview_open
            && self.options.preview
            && size.0 > 0
            && let Some(bounds) = self.place.preview(size)
        {
            self.preview_open = true;
            host.open(Preview {
                bounds,
                place: self.place,
                updates: self.updates.clone(),
                texture: None,
            });
        }
        let (width, command) = draw_hud(
            ctx,
            size,
            self.options.scale,
            automatic,
            !self.stopping && self.worker.is_some(),
            crate::settings::theme(&host.prefs),
        );
        let hud = self.place.controls(width);
        if hud != self.place.hud && !host.current_hwnd.is_null() {
            self.place.hud = hud;
            platform::position(host.current_hwnd, hud, false, true);
            ctx.request_repaint();
        }
        if let Some(command) = command {
            if command == Command::Cancel {
                return Ok(Flow::Close);
            }
            if let Some(worker) = &self.worker {
                self.stopping = matches!(command, Command::Stop { .. });
                let _ = worker.send.send(command);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(32));
        Ok(Flow::Keep)
    }
}

fn draw_hud(
    ctx: &egui::Context,
    size: (u32, u32),
    scale: f32,
    automatic: bool,
    enabled: bool,
    theme: winshot_canvas::Theme,
) -> (f32, Option<Command>) {
    let mut label = tr("Scroll Capture");
    let w = (size.0 as f32 / scale) as u32;
    let h = (size.1 as f32 / scale) as u32;
    if w > 0 && h > 0 {
        label.push_str(&format!("  ·  {w}×{h}"));
    }
    let (title, auto_width, color) = if automatic {
        ("Scrolling...", 90., [255, 159, 10])
    } else {
        ("Auto Scroll", 86., [10, 132, 255])
    };
    let mut width = 0.;
    let mut command = None;
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let frame = ui.max_rect();
            ui.painter()
                .rect_filled(frame, 6., Color32::from(theme.background));
            let text = ui.painter().layout_no_wrap(
                label,
                egui::FontId::proportional(12.),
                theme.icon.into(),
            );
            width = text.size().x + 4. + auto_width + 56. + 4. * 8.;
            let y = frame.center().y - 12.;
            let stop =
                egui::Rect::from_min_size(egui::pos2(frame.right() - 64., y), vec2(56., 24.));
            let auto = egui::Rect::from_min_size(
                egui::pos2(stop.left() - 8. - auto_width, y),
                vec2(auto_width, 24.),
            );
            let left = frame.left() + 10.;
            let right = (auto.left() - 10.).max(left);
            let bounds = egui::Rect::from_x_y_ranges(left..=right, frame.y_range());
            let top = frame.center().y - text.size().y / 2.;
            ui.painter().with_clip_rect(bounds).galley(
                egui::pos2(left, top),
                text,
                theme.icon.into(),
            );
            ui.interact(bounds, ui.id().with("summary"), egui::Sense::hover())
                .on_hover_text(format!("{}  ·  Esc", tr("Cancel")));
            ui.add_enabled_ui(enabled, |ui| {
                if pill(ui, stop, "Stop", [255, 69, 58])
                    .on_hover_text(format!(
                        "{}  ·  Enter\n{}  ·  Ctrl+C",
                        tr("Stop"),
                        tr("Copy")
                    ))
                    .clicked()
                {
                    command = Some(Command::Stop { copy: false });
                }
                if pill(ui, auto, title, color).clicked() {
                    command = Some(Command::Toggle);
                }
            });
        });
    (width, command)
}

fn pill(ui: &mut egui::Ui, rect: egui::Rect, key: &str, [r, g, b]: [u8; 3]) -> egui::Response {
    let button = ui.interact(rect, ui.id().with(key), egui::Sense::click());
    let alpha = if button.is_pointer_button_down_on() {
        166
    } else {
        217
    };
    let label = tr(key);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
    });
    ui.painter()
        .rect_filled(rect, 12., Color32::from_rgba_unmultiplied(r, g, b, alpha));
    ui.painter()
        .with_clip_rect(rect.shrink2(vec2(4., 0.)))
        .text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.),
            Color32::WHITE,
        );
    button
}

impl View for Controls {
    fn layout(&self) -> Layout {
        let mut spec =
            Layout::float(Role::Scroll, tr("Scroll Capture"), self.place.hud, false).excluded();
        spec.builder = spec.builder.with_transparent(true);
        spec
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        match self.poll(ctx, host) {
            Ok(flow) => Ok(flow),
            Err(err) => {
                // A failed worker is terminal. Do not surface the same error
                // on every viewport repaint.
                host.show_error(err);
                Ok(Flow::Close)
            }
        }
    }
    fn finish(&mut self, host: &mut Host) {
        self.worker.take();
        if self.preview_open {
            host.dismiss(Role::ScrollPreview);
        }
    }
}

struct Preview {
    bounds: Region,
    place: Placement,
    updates: Updates,
    texture: Option<TextureHandle>,
}

impl View for Preview {
    fn layout(&self) -> Layout {
        let mut spec = Layout::float(
            Role::ScrollPreview,
            tr("Scroll Capture"),
            self.bounds,
            false,
        )
        .excluded();
        spec.builder = spec
            .builder
            .with_transparent(true)
            .with_mouse_passthrough(true);
        spec
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if !host.has(Role::Scroll) {
            return Ok(Flow::Close);
        }
        let (size, image) = {
            let mut info = self.updates.lock().unwrap();
            info.preview_ctx.get_or_insert_with(|| ctx.clone());
            (info.size, info.thumbnail.take())
        };
        if let Some(image) = image {
            self.texture = Some(style::texture(ctx, "Scroll capture preview", &image));
        }
        if let Some(bounds) = self.place.preview(size)
            && bounds != self.bounds
            && !host.current_hwnd.is_null()
        {
            self.bounds = bounds;
            platform::position(host.current_hwnd, bounds, false, true);
            ctx.request_repaint();
        }
        if let Some(tex) = &self.texture {
            draw_preview(ctx, tex, size);
        }
        Ok(Flow::Keep)
    }
}

fn draw_preview(ctx: &egui::Context, tex: &TextureHandle, size: (u32, u32)) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            let room = ui.max_rect().shrink(placement::SHADOW);
            if !room.is_positive() {
                return;
            }
            let mut rect = style::fit(room, size);
            rect = rect.translate(vec2(0., room.top() - rect.top()));
            let shadow = egui::epaint::Shadow {
                offset: [2, 2],
                blur: 16,
                spread: 0,
                color: Color32::from_black_alpha(89),
            };
            ui.painter().add(shadow.as_shape(rect, 6));
            egui::Image::new((tex.id(), rect.size()))
                .corner_radius(6)
                .paint_at(ui, rect);
        });
}
