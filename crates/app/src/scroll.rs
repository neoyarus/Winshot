//! Floating, nonactivating controls for scrolling a live document. The worker
//! owns all screen reads and registration. The UI owns the two viewports.

mod input;
mod placement;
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
use egui::{self, Color32, RichText, TextureHandle, vec2};
use placement::Placement;
use std::time::Duration;
use winshot_resources::{icon_button, tr};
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
        let place = Placement::new(area, monitor.work, monitor.scale);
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
        if finished.copy
            && let Err(err) = host.copy_image(&finished.image, self.options.scale)
        {
            host.show_error(err);
        }
        let mut project = Project::new(finished.image);
        project.scale = self.options.scale;
        host.edit_project(project, None, None)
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
        let mut command = None;
        let frame = style::surface().inner_margin(egui::Margin::symmetric(6, 2));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().interact_size.y = 24.;
                if icon_button(ui, "xmark", "Cancel", false)
                    .on_hover_text("Esc")
                    .clicked()
                {
                    command = Some(Command::Cancel);
                }
                ui.add_enabled_ui(!self.stopping && self.worker.is_some(), |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pill(ui, "Stop", 56., style::RECORD)
                            .on_hover_text(format!(
                                "{}  ·  Enter\n{}  ·  Ctrl+C",
                                tr("Stop"),
                                tr("Copy")
                            ))
                            .clicked()
                        {
                            command = Some(Command::Stop { copy: false });
                        }
                        let (title, color) = if automatic {
                            ("Scrolling...", Color32::from_rgb(212, 113, 32))
                        } else {
                            ("Auto Scroll", style::ACCENT)
                        };
                        if pill(ui, title, 94., color).clicked() {
                            command = Some(Command::Toggle);
                        }
                        let mut label = tr("Scroll Capture");
                        if size.0 > 0 {
                            let scale = self.options.scale;
                            let w = (size.0 as f32 / scale) as u32;
                            let h = (size.1 as f32 / scale) as u32;
                            label.push_str(&format!("  ·  {w}×{h}"));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(label).size(12.).color(style::TEXT))
                                    .truncate(),
                            );
                        });
                    });
                });
            });
        });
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

fn pill(ui: &mut egui::Ui, key: &str, width: f32, color: Color32) -> egui::Response {
    ui.add_sized(
        vec2(width, 24.),
        egui::Button::new(
            RichText::new(tr(key))
                .size(12.)
                .strong()
                .color(Color32::WHITE),
        )
        .fill(color)
        .stroke(egui::Stroke::NONE)
        .corner_radius(12)
        .truncate(),
    )
}

impl View for Controls {
    fn layout(&self) -> Layout {
        Layout::float(Role::Scroll, tr("Scroll Capture"), self.place.hud, false).excluded()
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
        spec.builder = spec.builder.with_mouse_passthrough(true);
        spec
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if !host.has(Role::Scroll) {
            return Ok(Flow::Close);
        }
        let (size, image) = {
            let mut info = self.updates.lock().unwrap();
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
        }
        egui::CentralPanel::default()
            .frame(style::surface().inner_margin(3))
            .show(ctx, |ui| {
                if let Some(tex) = &self.texture {
                    let rect = style::fit(ui.max_rect(), size);
                    ui.painter()
                        .image(tex.id(), rect, style::UV, Color32::WHITE);
                }
            });
        Ok(Flow::Keep)
    }
}
