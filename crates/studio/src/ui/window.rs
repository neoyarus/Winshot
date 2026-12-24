//! Windows Studio uses a single 52-point band for commands and window controls.
//! The host handles native resize hit testing, the system menu and close veto.
use super::style::TEXT;
use egui::{Color32, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportCommand, vec2};
use winshot_resources::tr;

const BUTTON: f32 = 46.;
pub(super) const CAPTION: f32 = 3. * BUTTON;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    Close,
    Menu,
}

pub(super) fn controls(ui: &mut Ui, area: Rect) -> Option<WindowCommand> {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let mut event = None;
    let drag = ui.interact(
        area.with_max_x(area.right() - CAPTION),
        ui.id().with("title bar"),
        Sense::click_and_drag(),
    );
    if drag.double_clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if drag.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    } else if drag.secondary_clicked() {
        event = Some(WindowCommand::Menu);
    }
    let labels = [
        "Close",
        if maximized { "Restore" } else { "Maximize" },
        "Minimize",
    ];
    for (index, label) in labels.into_iter().enumerate() {
        let rect = Rect::from_min_size(
            area.right_top() - vec2((index + 1) as f32 * BUTTON, 0.),
            vec2(BUTTON, area.height()),
        );
        let button = ui.interact(rect, ui.id().with(("caption", index)), Sense::click());
        let title = tr(label);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &title));
        let painter = ui.painter();
        if button.hovered() || button.has_focus() {
            let fill = if index == 0 {
                Color32::from_rgb(196, 43, 28)
            } else {
                Color32::from_white_alpha(26)
            };
            painter.rect_filled(rect, 0, fill);
        }
        let icon = Rect::from_center_size(rect.center(), Vec2::splat(10.));
        let pen = Stroke::new(1_f32, TEXT);
        match index {
            0 => {
                painter.line_segment([icon.left_top(), icon.right_bottom()], pen);
                painter.line_segment([icon.left_bottom(), icon.right_top()], pen);
            }
            1 if maximized => {
                let front = Rect::from_min_max(icon.min + vec2(0., 2.), icon.max - vec2(2., 0.));
                painter.rect_stroke(front, 1, pen, StrokeKind::Inside);
                painter.add(egui::Shape::line(
                    vec![
                        front.left_top() + vec2(2., 0.),
                        icon.min + vec2(2., 0.),
                        icon.right_top(),
                        icon.max - vec2(0., 2.),
                        front.right_bottom() - vec2(0., 2.),
                    ],
                    pen,
                ));
            }
            1 => {
                painter.rect_stroke(icon, 1, pen, StrokeKind::Inside);
            }
            _ => {
                painter.hline(icon.x_range(), icon.center().y, pen);
            }
        }
        if button.on_hover_text(title).clicked() {
            match index {
                0 => event = Some(WindowCommand::Close),
                1 => ui
                    .ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
    }
    event
}
