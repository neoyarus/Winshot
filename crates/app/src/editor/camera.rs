//! The editor scrolls the scaled document plus its forty-point margins.
//! Keep the toolbar insets unscaled. Navigation never changes the document.
use egui::{Color32, CursorIcon, Key, PointerButton, Rect, Ui, Vec2, vec2};

#[cfg(test)]
mod tests;

const MARGIN: f32 = 40.;

#[derive(Debug, Copy, Clone)]
pub(super) enum Drag {
    Pan(PointerButton),
    Bar(usize, f32),
    Page,
}

#[derive(Default, Debug)]
pub(super) struct Camera {
    pub(super) zoom: Option<f32>,
    pub(super) offset: Vec2,
    pub(super) drag: Option<Drag>,
}

#[derive(Copy, Clone)]
struct Scrollbar {
    track: Rect,
    thumb: Rect,
    speed: f32,
}

impl Camera {
    pub(super) fn factor(&self, bounds: Rect, (w, h): (u32, u32), dpi: f32) -> f32 {
        self.zoom.unwrap_or_else(|| {
            if w as f32 <= bounds.width() * dpi && h as f32 <= bounds.height() * dpi {
                1.
            } else {
                Self::fit_factor(bounds, (w, h), dpi).min(1.)
            }
        })
    }
    fn fit_factor(bounds: Rect, (w, h): (u32, u32), scale: f32) -> f32 {
        let padded = vec2(w as f32, h as f32) / scale + Vec2::splat(2. * MARGIN);
        (bounds.size() / padded).min_elem().clamp(0.1, 8.)
    }
    pub(super) fn fit(&mut self, bounds: Rect, size: (u32, u32), scale: f32) {
        self.zoom = Some(Self::fit_factor(bounds, size, scale));
        self.offset = Vec2::ZERO;
    }
    fn limits(&self, bounds: Rect, size: (u32, u32), dpi: f32) -> Vec2 {
        let padded = vec2(size.0 as f32, size.1 as f32) / dpi + Vec2::splat(2. * MARGIN);
        ((padded * self.factor(bounds, size, dpi) - bounds.size()) * 0.5).max(Vec2::ZERO)
    }
    pub(super) fn map(&mut self, bounds: Rect, size: (u32, u32), dpi: f32) -> Rect {
        let k = self.factor(bounds, size, dpi);
        let extent = vec2(size.0 as f32, size.1 as f32) * (k / dpi);
        let max = self.limits(bounds, size, dpi);
        if self.zoom.is_none() {
            self.zoom = Some(k);
            if k == 1. {
                self.offset = max - (2. * max).min(Vec2::splat(MARGIN / 2.));
            }
        }
        self.offset = self.offset.clamp(-max, max);
        Rect::from_center_size(bounds.center() + self.offset, extent)
    }
    pub(super) fn adjust(&mut self, factor: f32, at: Vec2, old: f32) {
        if !factor.is_finite() {
            return;
        }
        let zoom = (old * factor).clamp(0.1, 8.);
        self.offset = at + (self.offset - at) * (zoom / old);
        self.zoom = Some(zoom);
    }
    fn bars(&self, viewport: Rect, max: Vec2) -> [Option<Scrollbar>; 2] {
        std::array::from_fn(|axis| {
            let scroll = max[axis] * 2.;
            let span = viewport.size()[axis];
            if scroll < 0.01 || span < 36. {
                return None;
            }
            let mut track = viewport;
            track.min[axis] += 3.;
            track.max[axis] -= 12.;
            track.max[1 - axis] -= 3.;
            track.min[1 - axis] = track.max[1 - axis] - 7.;
            let extent = track.size()[axis];
            let length = (extent * span / (span + scroll)).clamp(18., extent - 1.);
            let speed = scroll / (extent - length);
            let mut thumb = track;
            thumb.min[axis] += (max[axis] - self.offset[axis].clamp(-max[axis], max[axis])) / speed;
            thumb.max[axis] = thumb.min[axis] + length;
            Some(Scrollbar {
                track,
                thumb,
                speed,
            })
        })
    }
    pub(super) fn paint_scrollbars(&self, ui: &Ui, bounds: Rect, size: (u32, u32), dpi: f32) {
        for bar in self
            .bars(ui.max_rect(), self.limits(bounds, size, dpi))
            .into_iter()
            .flatten()
        {
            let hover = ui.rect_contains_pointer(bar.track);
            ui.painter().rect_filled(
                bar.thumb,
                4,
                Color32::from_white_alpha(if hover { 125 } else { 78 }),
            );
        }
    }
    pub(super) fn navigate(
        &mut self,
        ui: &Ui,
        bounds: Rect,
        size: (u32, u32),
        dpi: f32,
        enabled: bool,
        cropping: bool,
    ) -> bool {
        if !enabled || ui.ctx().wants_keyboard_input() || egui::Popup::is_any_open(ui.ctx()) {
            self.drag = None;
            return false;
        }
        let viewport = ui.max_rect();
        let over = ui.rect_contains_pointer(viewport);
        let zoom = self.factor(bounds, size, dpi);
        let mut cursor = None;
        let block = ui.input(|i| {
            let ctrl = i.modifiers.command;
            if ctrl && i.key_pressed(Key::Num1) {
                self.fit(bounds, size, dpi);
            } else if ctrl && i.key_pressed(Key::Num0) {
                self.adjust(1. / zoom, Vec2::ZERO, zoom);
            } else if ctrl && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) {
                self.adjust(1.25, Vec2::ZERO, zoom);
            } else if ctrl && i.key_pressed(Key::Minus) {
                self.adjust(0.8, Vec2::ZERO, zoom);
            }
            let pointer = &i.pointer;
            if over && let Some(point) = pointer.hover_pos() {
                let k = crate::capture::zoom::wheel(i, true);
                if k != 1. {
                    self.adjust(k, point - bounds.center(), zoom);
                } else if !ctrl {
                    self.offset += crate::capture::zoom::scroll(i);
                }
                if let Some(touch) = i.multi_touch() {
                    self.offset += touch.translation_delta;
                    return true;
                }
                if pointer.button_pressed(PointerButton::Middle) {
                    self.drag = Some(Drag::Pan(PointerButton::Middle));
                } else if pointer.primary_pressed() {
                    if i.key_down(Key::Space) && !cropping {
                        self.drag = Some(Drag::Pan(PointerButton::Primary));
                    } else {
                        for (axis, bar) in self
                            .bars(viewport, self.limits(bounds, size, dpi))
                            .into_iter()
                            .enumerate()
                        {
                            if let Some(bar) = bar
                                && bar.track.contains(point)
                            {
                                self.drag = Some(if bar.thumb.contains(point) {
                                    Drag::Bar(axis, bar.speed)
                                } else {
                                    self.offset[axis] += (bar.thumb.center()[axis] - point[axis])
                                        .signum()
                                        * viewport.size()[axis];
                                    Drag::Page
                                });
                            }
                        }
                    }
                } else if i.key_down(Key::Space) && !cropping && !pointer.primary_down() {
                    cursor = Some(CursorIcon::Grab);
                }
            }
            let Some(drag) = self.drag else { return false };
            let button = match drag {
                Drag::Pan(b) => b,
                _ => PointerButton::Primary,
            };
            if matches!(drag, Drag::Pan(_)) {
                cursor = Some(CursorIcon::Grabbing);
            }
            if !pointer.button_pressed(button) {
                match drag {
                    Drag::Pan(_) => self.offset += pointer.delta(),
                    Drag::Bar(axis, speed) => self.offset[axis] -= pointer.delta()[axis] * speed,
                    Drag::Page => {}
                }
            }
            if !pointer.button_down(button) {
                self.drag = None;
            }
            true
        });
        if let Some(cursor) = cursor {
            ui.ctx().set_cursor_icon(cursor);
        }
        block
    }
}
