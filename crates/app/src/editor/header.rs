//! Detached editor controls, including Windows caption commands and drag-out.
use super::*;
use crate::{gallery, operations::Task};
use egui::{Align, Color32, CursorIcon, Response, RichText, Sense, Stroke, Ui, ViewportCommand};
use std::time::Duration;
use winshot_storage::Export;

pub(super) type Drag = Task<(Project, PathBuf, crate::document::SavedState)>;

fn caption(ui: &mut Ui, max: bool, tint: Color32, action: &mut Option<Edit>) {
    for (index, label) in [
        "Close",
        if max { "Restore" } else { "Maximize" },
        "Minimize",
    ]
    .into_iter()
    .enumerate()
    {
        let (rect, button) = ui.allocate_exact_size(vec2(46., 32.), Sense::click());
        let text = tr(label);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
        let mut ink = tint;
        if button.hovered() || button.has_focus() {
            let color = if index == 0 {
                ink = Color32::WHITE;
                Color32::from_rgb(196, 43, 28)
            } else {
                tint.gamma_multiply(0.12)
            };
            ui.painter().rect_filled(rect, 0, color);
        }
        let pen = Stroke::new(1_f32, ink);
        let p = ui.painter();
        let glyph = Rect::from_center_size(rect.center(), Vec2::splat(10.));
        match index {
            0 => {
                p.line_segment([glyph.left_top(), glyph.right_bottom()], pen);
                p.line_segment([glyph.left_bottom(), glyph.right_top()], pen);
            }
            1 if max => {
                let front = Rect::from_min_max(glyph.min + vec2(0., 2.), glyph.max - vec2(2., 0.));
                p.rect_stroke(front, 1, pen, egui::StrokeKind::Inside);
                p.add(egui::Shape::line(
                    vec![
                        front.left_top() + vec2(2., 0.),
                        glyph.min + vec2(2., 0.),
                        glyph.right_top(),
                        glyph.max - vec2(0., 2.),
                        front.max - vec2(0., 2.),
                    ],
                    pen,
                ));
            }
            1 => {
                p.rect_stroke(glyph, 1, pen, egui::StrokeKind::Inside);
            }
            _ => {
                p.hline(glyph.x_range(), rect.center().y, pen);
            }
        }
        if button.on_hover_text(text).clicked() {
            match index {
                0 => *action = Some(Edit::Close),
                1 => ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max)),
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
    }
}

fn drag_button(ui: &mut Ui, tint: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(40., 22.), Sense::click_and_drag());
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5, tint.gamma_multiply(0.09));
    }
    for x in [5., 9., 31., 35.] {
        for y in [7., 11., 15.] {
            ui.painter()
                .circle_filled(rect.min + vec2(x, y), 1., tint.gamma_multiply(0.4));
        }
    }
    gallery::symbol(
        ui,
        "photo",
        Rect::from_center_size(rect.center(), Vec2::splat(12.)),
        tint,
    );
    let label = tr("Click to copy · Drag to app");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
}

impl Editor {
    fn zoom_menu(&mut self, ui: &mut Ui, secondary: Color32) {
        let area = Self::viewport(ui.ctx().content_rect());
        let size = self.doc.size();
        let scale = self.doc.canvas.scale() as f32;
        let current = self.camera.factor(area, size, scale);
        let caption = RichText::new(format!("{:.0}% ▾", current * 100.))
            .monospace()
            .size(11.)
            .color(secondary);
        ui.menu_button(caption, |ui| {
            for (label, key, factor) in [("Zoom In", "Ctrl++", 1.25), ("Zoom Out", "Ctrl+-", 0.8)] {
                if ui
                    .add(egui::Button::new(tr(label)).shortcut_text(key))
                    .clicked()
                {
                    self.camera.adjust(factor, Vec2::ZERO, current);
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .add(egui::Button::new(tr("Fit Canvas")).shortcut_text("Ctrl+1"))
                .clicked()
            {
                self.camera.fit(area, size, scale);
                ui.close();
            }
            ui.separator();
            for pct in [50, 100, 200] {
                let zoom = pct as f32 / 100.;
                let mut choice =
                    egui::Button::new(format!("{pct}%")).selected((zoom - current).abs() < 0.01);
                if pct == 100 {
                    choice = choice.shortcut_text("Ctrl+0");
                }
                if ui.add(choice).clicked() {
                    self.camera.adjust(zoom / current, Vec2::ZERO, current);
                    ui.close();
                }
            }
        });
    }
    pub(super) fn poll_drag(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<()> {
        let Some(drag) = self.drag.as_ref() else {
            return Ok(());
        };
        let Some(result) = drag.poll() else {
            ctx.request_repaint_after(Duration::from_millis(16));
            return Ok(());
        };
        self.drag = None;
        let (project, path, state) = result?;
        if ctx.input(|i| i.pointer.primary_down()) && !host.isolated {
            self.outgoing_file = Some(path.clone());
            if gallery::drag_file(host.current_hwnd, &path)? {
                self.queue_write(host, project, state, None, After::default())?;
            }
        }
        Ok(())
    }
    pub(super) fn top(&mut self, ctx: &egui::Context, host: &Host) -> Result<Option<Edit>> {
        let mut action = None;
        let mut drag = false;
        let theme = self.doc.canvas.config.theme;
        let ink = Color32::from(theme.icon);
        let secondary = ink.gamma_multiply(0.53);
        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let title = self.title();
        if self.last_title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
        egui::TopBottomPanel::top(egui::Id::new(("editor-header", ctx.viewport_id())))
            .exact_height(32.)
            .frame(egui::Frame::new().fill(theme.background.into()))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                ui.spacing_mut().item_spacing.x = 0.;
                ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                ui.visuals_mut().override_text_color = Some(ink);
                ui.horizontal_centered(|ui| {
                    ui.add_space(12.);
                    let base = self.base_region();
                    if let Some(sel) = &mut self.crop {
                        ui.allocate_ui(vec2(202., 30.), |ui| {
                            sel.resolution(ui, base);
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            caption(ui, max, ink, &mut action);
                            ui.add_space(12.);
                            if style::primary(ui, "Apply").clicked() {
                                action = Some(Edit::Crop);
                            }
                            ui.add_space(8.);
                            if ui.button(tr("Cancel")).clicked() {
                                self.crop = None;
                            }
                        });
                        return;
                    }
                    if full.width() >= 560. {
                        let (w, h) = self.doc.size();
                        ui.label(
                            RichText::new(format!("{w} × {h}"))
                                .monospace()
                                .size(11.)
                                .color(secondary),
                        );
                        ui.add_space(12.);
                    }
                    for (cmd, icon, label, gap) in [
                        (Edit::Crop, "crop", "Crop", 4.),
                        (
                            Edit::FlipH,
                            "arrow.left.and.right.righttriangle.left.righttriangle.right",
                            "Flip Horizontal",
                            4.,
                        ),
                        (
                            Edit::FlipV,
                            "arrow.up.and.down.righttriangle.up.righttriangle.down",
                            "Flip Vertical",
                            4.,
                        ),
                        (Edit::AddCapture, "rectangle.badge.plus", "Add Capture", 12.),
                        (
                            Edit::Project,
                            "square.and.arrow.down.on.square",
                            "Save as Editable Project (⇧⌘S)",
                            12.,
                        ),
                    ] {
                        ui.add_space(gap);
                        let selected = cmd == Edit::Crop
                            && self.doc.canvas.tool() == winshot_canvas::Tool::Crop;
                        let b =
                            buttons::symbol(ui, theme, icon, &tr(label), vec2(24., 22.), selected);
                        if b.clicked() {
                            action = Some(cmd);
                        }
                        if cmd == Edit::Crop {
                            b.context_menu(|ui| {
                                if ui.button(tr("Resolution")).clicked() {
                                    action = Some(Edit::CropOptions);
                                    ui.close();
                                }
                            });
                        }
                        if cmd == Edit::Project {
                            b.context_menu(|ui| {
                                if ui.button(tr("Save Project As...")).clicked() {
                                    action = Some(Edit::ProjectAs);
                                    ui.close();
                                }
                            });
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        caption(ui, max, ink, &mut action);
                        ui.add_space(12.);
                        self.zoom_menu(ui, secondary);
                        ui.add_space(10.);
                        let handle = drag_button(ui, ink);
                        if handle.clicked() {
                            action = Some(Edit::Output(Output::Copy));
                        }
                        drag = handle.drag_started_by(egui::PointerButton::Primary);
                        if !self.can_quit() {
                            ui.add_space(12.);
                            let text = RichText::new(tr("Done"))
                                .color(Color32::from(theme.accent))
                                .size(12.)
                                .strong();
                            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                                action = Some(Edit::Done);
                            }
                        }
                        let title = ui.allocate_rect(
                            ui.available_rect_before_wrap(),
                            Sense::click_and_drag(),
                        );
                        if title.secondary_clicked() && !host.isolated {
                            platform::caption_menu(host.current_hwnd);
                        } else if title.double_clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                        } else if title.drag_started_by(egui::PointerButton::Primary) {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    });
                });
                ui.painter().hline(
                    full.x_range(),
                    full.bottom() - 0.5,
                    Stroke::new(0.5_f32, ink.gamma_multiply(0.10)),
                );
            });
        if drag && !host.isolated && self.drag.is_none() {
            let project = self.doc.project()?;
            let state = self.doc.save_state();
            let template = host
                .prefs
                .string("filenameTemplate", winshot_storage::DEFAULT_TEMPLATE);
            self.drag = Some(Task::start(move || {
                // A drag target must never see the uncensored project or raw source.
                let options = Export {
                    source_scale: project.scale,
                    ..Default::default()
                };
                let path = gallery::scratch_image(project.composite(), &options, &template)?;
                Ok((project, path, state))
            }));
            ctx.request_repaint();
        }
        Ok(action)
    }
}
