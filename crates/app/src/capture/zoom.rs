//! View-only navigation on the frozen screenshot. Wheel detents stay
//! independent of Windows' configured number of lines to scroll.
use egui::{
    self, Context, Event, InputState, Key, MouseWheelUnit, PointerButton, Rect, Vec2, vec2,
};
use std::time::Duration;

fn steps(unit: MouseWheelUnit, delta: Vec2) -> Vec2 {
    match unit {
        MouseWheelUnit::Line => delta,
        MouseWheelUnit::Point => delta / 40.,
        MouseWheelUnit::Page => delta * 8.,
    }
}

pub(crate) fn wheel(input: &InputState, editor: bool) -> f32 {
    let base: f32 = if editor { 1.25 } else { 1.125 };
    let mut factor = 1.;
    for event in &input.events {
        match *event {
            Event::MouseWheel {
                unit,
                delta,
                modifiers,
            } if !modifiers.alt && (!editor || modifiers.command) => {
                factor *= base.powf(steps(unit, delta).y.clamp(-24., 24.));
            }
            Event::Zoom(k) => factor *= k,
            _ => {}
        }
    }
    input.multi_touch().map_or(factor, |touch| touch.zoom_delta)
}

pub(crate) fn scroll(input: &InputState) -> Vec2 {
    let mut movement = Vec2::ZERO;
    for event in &input.events {
        if let Event::MouseWheel {
            unit,
            delta,
            modifiers,
        } = *event
            && !modifiers.alt
            && !modifiers.command
        {
            let lines = steps(unit, delta);
            movement += if modifiers.shift {
                vec2(lines.y + lines.x, 0.)
            } else {
                lines
            };
        }
    }
    movement * 40.
}

pub(super) struct Zoom {
    factor: f32,
    offset: Vec2,
    pan: Option<PointerButton>,
    label_until: f64,
    field: Option<String>,
}
impl Default for Zoom {
    fn default() -> Self {
        Self {
            factor: 1.,
            offset: Vec2::ZERO,
            pan: None,
            label_until: -1.,
            field: None,
        }
    }
}
impl Zoom {
    fn at(&mut self, area: Rect, factor: f32, anchor: egui::Pos2, time: f64) {
        if !factor.is_finite() {
            return;
        }
        let factor = factor.clamp(1., 8.);
        let at = anchor - area.min;
        self.offset = at + (self.offset - at) * (factor / self.factor);
        self.factor = factor;
        if factor == 1. {
            self.offset = Vec2::ZERO;
        }
        self.label_until = time + 1.5;
    }
    pub fn view(&self, area: Rect) -> Option<Rect> {
        (self.factor > 1.)
            .then(|| Rect::from_min_size(area.min + self.offset, area.size() * self.factor))
    }
    /// Returns true while panning so a navigation gesture can't draw a mark.
    pub fn navigate(&mut self, ui: &egui::Ui, area: Rect, moving: &mut bool) -> bool {
        let ctx = ui.ctx();
        if self.field.is_some() || ctx.wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
            self.pan = None;
            return false;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Num0)) {
            *self = Self::default();
            return false;
        }
        let point = ctx
            .pointer_interact_pos()
            .or_else(|| ctx.pointer_hover_pos());
        let over = point.is_some_and(|p| ctx.layer_id_at(p).is_none_or(|id| id == ui.layer_id()));
        let inside = over && point.is_some_and(|p| area.contains(p));
        let mut cursor = None;
        let pan = ctx.input(|i| {
            if inside {
                let k = wheel(i, false);
                if k != 1. {
                    self.at(area, self.factor * k, point.unwrap(), i.time);
                }
                if self.factor > 1.
                    && let Some(touch) = i.multi_touch()
                {
                    self.offset += touch.translation_delta;
                }
            }
            if i.pointer.button_pressed(PointerButton::Middle) && over {
                if inside && self.factor > 1. {
                    self.pan = Some(PointerButton::Middle);
                } else {
                    *moving = !*moving;
                }
            }
            if inside && self.factor > 1. && i.key_down(Key::Space) && i.pointer.primary_pressed() {
                self.pan = Some(PointerButton::Primary);
            }
            let panning = self.pan.is_some();
            if let Some(button) = self.pan {
                cursor = Some(egui::CursorIcon::Grabbing);
                if !i.pointer.button_pressed(button) {
                    self.offset += i.pointer.delta();
                }
                if !i.pointer.button_down(button) {
                    self.pan = None;
                }
            } else if inside && self.factor > 1. && i.key_down(Key::Space) {
                cursor = Some(egui::CursorIcon::Grab);
            }
            self.offset = self
                .offset
                .clamp(area.size() * (1. - self.factor), Vec2::ZERO);
            // Space pressed before a drag reserves it for navigation. An
            // existing stroke still receives Space to reposition the mark.
            let reserve = inside
                && self.factor > 1.
                && i.key_down(Key::Space)
                && !i.pointer.primary_down()
                && !i.pointer.primary_released();
            panning || reserve || i.multi_touch().is_some()
        });
        if let Some(cursor) = cursor {
            ctx.set_cursor_icon(cursor);
        }
        pan
    }
    pub fn badge(&mut self, ctx: &Context, area: Rect, theme: winshot_canvas::Theme) {
        let time = ctx.input(|i| i.time);
        let remain = self.label_until - time;
        if self.field.is_none() {
            if remain < -0.18 {
                return;
            }
            if remain > 0. {
                ctx.request_repaint_after(Duration::from_secs_f64(remain));
            } else {
                ctx.request_repaint();
            }
        }
        egui::Area::new(egui::Id::new(("zoom-badge", ctx.viewport_id())))
            .movable(false)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(area.right_top() + vec2(-8., 8.))
            .show(ctx, |ui| {
                let id = ui.id().with("percent");
                if let Some(text) = &mut self.field {
                    let r = ui.add(
                        egui::TextEdit::singleline(text)
                            .id(id)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(64.),
                    );
                    if r.gained_focus() {
                        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(text.chars().count()),
                            )));
                        state.store(ctx, id);
                    }
                    let escape =
                        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
                    let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
                    if enter || escape || r.lost_focus() || r.clicked_elsewhere() {
                        let value = text
                            .trim()
                            .trim_end_matches('%')
                            .trim()
                            .replace(',', ".")
                            .parse::<f32>();
                        self.field = None;
                        if !escape && let Ok(percent) = value {
                            self.at(area, percent / 100., area.center(), time);
                        }
                        self.label_until = time + 1.5;
                        r.surrender_focus();
                    }
                } else {
                    ui.set_opacity((1. + remain as f32 / 0.18).clamp(0., 1.));
                    let label = format!("{:.0}%", self.factor * 100.);
                    let content = egui::RichText::new(&label)
                        .monospace()
                        .size(11.)
                        .color(egui::Color32::from(theme.icon));
                    if ui
                        .add(egui::Button::new(content).fill(egui::Color32::from(theme.background)))
                        .clicked()
                    {
                        self.field = Some(label);
                        ctx.memory_mut(|m| m.request_focus(id));
                        ctx.request_repaint();
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_is_pointer_anchored_and_cannot_shrink_the_capture() {
        let area = Rect::from_min_size(egui::pos2(-150., 90.), vec2(440., 360.));
        let point = area.left_top() + vec2(170., 260.);
        let mut z = Zoom::default();
        for k in [1.125, 2.5, 1.75, 14.] {
            z.at(area, k, point, 1.);
            let view = z.view(area).unwrap();
            assert!((view.left_top() + (point - area.min) * k.min(8.)).distance(point) < 0.001);
        }
        z.at(area, 0.25, point, 3.);
        assert!(z.view(area).is_none());
        z.at(area, f32::NAN, point, 4.);
        assert!(z.view(area).is_none());
    }

    #[test]
    fn mouse_wheel_controls_differ_between_editor_and_overlay() {
        let mut input = InputState::default();
        let event = |modifiers| Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0., 1.),
            modifiers,
        };
        input.events = vec![event(egui::Modifiers::NONE)];
        assert_eq!(wheel(&input, false), 1.125);
        assert_eq!(wheel(&input, true), 1.);
        assert_eq!(scroll(&input), vec2(0., 40.));
        input.events = vec![event(egui::Modifiers::SHIFT)];
        assert_eq!(scroll(&input), vec2(40., 0.));
        input.events = vec![event(egui::Modifiers::COMMAND)];
        assert_eq!(wheel(&input, true), 1.25);
        assert_eq!(scroll(&input), Vec2::ZERO);
    }
}
