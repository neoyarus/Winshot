//! Mouse, pen and keyboard: selecting, drawing, moving and typing.

use std::sync::Arc;

use egui::{
    Color32, CursorIcon, Event, EventFilter, FontId, Id, ImeEvent, Key, Modifiers, Painter, PointerButton, Pos2,
    Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use image::RgbaImage;

use crate::color::Color;
use crate::controls::{Control, Controls, paint_hover, resized};
use crate::document::Document;
use crate::geom::{Pt, Rect, chaikin, clamp_along_ray, interpolate_to_count, moving_average, pt, snap_square, snap45};
use crate::model::*;
use crate::text_edit::{DEFAULT_WIDTH, INSET, Motion, TextEdit, min_height};
use crate::view::{Mapping, Request, spotlights};
use crate::wheel::Wheel;
use crate::{Canvas, CanvasEvent, WaitingForText, clipboard};

#[derive(Default)]
pub(crate) enum Gesture {
    #[default]
    None,
    Draw(Box<Drawing>),
    Move(Moving),
    Lasso {
        start: Pos2,
        now: Pos2,
    },
    Crop {
        start: Pos2,
        now: Pos2,
    },
    /// Dragging out the box of a new text.
    TextBox {
        start: Pt,
        now: Pt,
    },
    SelectText,
}

pub(crate) struct Drawing {
    a: Annotation,
    from: Pt,
    /// Shift keeps a freehand stroke on the axis it starts along: the anchor, and whether that is horizontal.
    axis: Option<(Pt, Option<bool>)>,
    moved: bool,
    /// The last point of a freehand stroke is only a guess, which the next one replaces.
    guessed: bool,
}
impl Drawing {
    fn take_back_guess(&mut self) {
        if std::mem::take(&mut self.guessed)
            && let Some(points) = &mut self.a.points
        {
            points.pop();
            if let Some(pressures) = &mut self.a.pressures {
                pressures.pop();
            }
            self.a.end = *points.last().unwrap_or(&self.a.start);
        }
    }
}

/// Tells the canvas that the last event of the next frame is where the pointer will probably be when
/// that frame is on the screen.
pub fn guess(ctx: &egui::Context, event: Option<&Event>) {
    let at = event.and_then(|event| match event {
        Event::PointerMoved(at) => Some(*at),
        _ => None,
    });
    ctx.data_mut(|data| data.insert_temp(Id::new("guessed pointer"), at));
}

pub(crate) struct Moving {
    before: Document,
    from: Pt,
    control: Option<Control>,
    moved: bool,
    /// A Ctrl-click on a selected annotation takes it out of the selection, unless it turns into a drag.
    deselect: Option<u64>,
}

#[derive(Default)]
pub(crate) struct InputState {
    map: Mapping,
    last_click: Option<(f64, Pos2, u32)>,
    /// The press now held began on the canvas.
    pressed: bool,
    press_at: Pos2,
    pressure: Option<f64>,
    /// The pointer over the canvas, in canvas units.
    pub hover: Option<Pt>,
    /// Final constrained stroke endpoint until the pointer moves again.
    stroke_cursor: Option<Pt>,
    long_press: Option<(f64, Pt)>,
    /// Space moves what is being drawn; this is where the pointer was last.
    carry: Option<Pt>,
    /// Holding 1 or 2 measures the gap under the pointer, vertically or horizontally.
    pub auto_measure: Option<bool>,
    guides: (Option<f64>, Option<f64>),
    wheel: Option<Wheel>,
    toast: Option<(String, f64)>,
    pub asked_for_text: Option<usize>,
    caret_moved: f64,
}

const LONG_PRESS: f64 = 0.5;
const DOUBLE_CLICK: f64 = 0.5;

impl Canvas {
    /// Shows the image in `rect` and lets the user work on it. Call once per frame.
    ///
    /// Handles its shortcuts by taking those key events out of egui's input, so call it before reading the host's.
    pub fn show(&mut self, ui: &mut Ui, rect: egui::Rect) -> Response {
        self.show_inner(ui, rect, true)
    }

    /// The host has already painted [Self::shown_base] into its frame. Keep
    /// annotations, hit testing and controls live without drawing that base twice.
    pub fn show_with_backdrop(&mut self, ui: &mut Ui, rect: egui::Rect) -> Response {
        self.show_inner(ui, rect, false)
    }

    fn mapping(&self, rect: egui::Rect) -> Mapping {
        Mapping { rect, zoom: (rect.width() as f64 / self.canvas_rect().w.max(1e-6)).max(1e-6) }
    }

    pub fn hits_annotation_control(&self, painter: &Painter, rect: egui::Rect, p: Pos2) -> bool {
        self.text_edit.is_none() && self.controls(self.mapping(rect)).hit(painter, p).is_some()
    }

    /// Paint existing marks over the frozen screen while the capture bounds change.
    pub fn paint_selection_preview(&mut self, ui: &mut Ui, original: egui::Rect, selected: egui::Rect) {
        let old = std::mem::replace(&mut self.config.interactive, false);
        let map = self.mapping(original);
        self.paint(ui, map, selected, false);
        self.config.interactive = old;
        self.controls(map).paint(ui.painter(), &self.config.theme);
    }

    fn show_inner(&mut self, ui: &mut Ui, rect: egui::Rect, paint_base: bool) -> Response {
        let map = self.mapping(rect);
        self.input.map = map;
        let id = Id::new("winshot-canvas").with(ui.id());
        let interactive = self.config.interactive;
        let sense = if interactive { Sense::click_and_drag() } else { Sense::hover() };
        let mut response = ui.interact(rect, id, sense);
        if interactive {
            self.handle_input(ui, &mut response, map);
        }
        self.paint(ui, map, rect, paint_base);
        response
    }

    fn handle_input(&mut self, ui: &mut Ui, response: &mut Response, map: Mapping) {
        let ctx = ui.ctx().clone();
        let (events, modifiers, time, down) =
            ui.input(|i| (i.events.clone(), i.modifiers, i.time, i.pointer.primary_down()));
        self.track_press(&ctx);

        // Controls stick out of the image, so each of them is a widget of its own.
        let mut on_canvas = response.contains_pointer();
        let mut hovered_control = None;
        if self.text_edit.is_none() {
            let painter = ui.painter().clone();
            for (i, (control, area)) in self.controls(map).areas(&painter).into_iter().enumerate() {
                if ui.interact(area, response.id.with(("control", i)), Sense::click_and_drag()).contains_pointer() {
                    on_canvas = true;
                    hovered_control = Some(control);
                }
            }
            let pointer = ctx.pointer_hover_pos();
            hovered_control =
                pointer.and_then(|p| self.controls(map).hit(&painter, p)).filter(|_| hovered_control.is_some());
        }

        if let Some(wheel) = &self.input.wheel {
            // The ring may reach past the image, and over it nothing else counts.
            let area = egui::Rect::from_center_size(wheel.center, Vec2::splat(2.0 * Wheel::REACH));
            on_canvas |= ui.interact(area, response.id.with("wheel"), Sense::click_and_drag()).contains_pointer();
        }

        let mine = |focused: Option<Id>| focused.is_none() || focused == Some(response.id);
        if self.text_edit.is_some() && ctx.memory(|m| mine(m.focused())) {
            response.request_focus();
            let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ctx.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        }
        let keyboard = ctx.memory(|m| mine(m.focused())) && !egui::Popup::is_any_open(&ctx);

        let mut consumed = Vec::new();
        let mut last_move = None;
        let guess = ctx.data(|data| data.get_temp::<Option<Pos2>>(Id::new("guessed pointer"))).flatten();
        let crop = self.tool == Tool::Crop && self.config.grow_to_fit;
        let crop_area = map.rect.intersect(ui.clip_rect());
        let accepts_primary = |pos| {
            if !crop {
                return on_canvas;
            }
            crop_area.contains(pos) && ctx.layer_id_at(pos).is_none_or(|layer| layer == ui.layer_id())
        };
        for (i, event) in events.iter().enumerate() {
            if !matches!(event, Event::PointerMoved(_))
                && let Some(p) = last_move.take()
            {
                self.pointer_moved(p, modifiers);
            }
            match event {
                Event::Touch { phase, force, .. } => {
                    self.input.pressure = match phase {
                        egui::TouchPhase::End | egui::TouchPhase::Cancel => None,
                        _ => force.filter(|f| f.is_finite()).map(|f| f64::from(f.clamp(0., 1.))),
                    };
                }
                // A stroke needs every point; for anything else the latest one is enough.
                Event::PointerMoved(p) if matches!(self.gesture, Gesture::Draw(_)) => {
                    let count = self.stroke_points();
                    self.pointer_moved(*p, modifiers);
                    if i + 1 == events.len()
                        && guess == Some(*p)
                        && self.stroke_points() > count
                        && let Gesture::Draw(drawing) = &mut self.gesture
                    {
                        drawing.guessed = true;
                    }
                }
                Event::PointerMoved(p) => last_move = Some(*p),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers }
                    if accepts_primary(*pos) =>
                {
                    self.input.pressed = true;
                    // Shortcuts work again after clicking the image, whatever had the keyboard before.
                    ctx.memory_mut(|m| {
                        if let Some(other) = m.focused().filter(|f| *f != response.id) {
                            m.surrender_focus(other);
                        }
                    });
                    let clicks = self.count_click(*pos, time);
                    self.press(ui.painter(), *pos, *modifiers, clicks, time);
                }
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. }
                    if self.input.pressed =>
                {
                    self.input.pressed = false;
                    self.pointer_moved(*pos, modifiers);
                    self.release(*pos);
                }
                Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers }
                    if on_canvas =>
                {
                    self.right_press(*pos, *modifiers);
                }
                Event::PointerButton { pos, button: PointerButton::Secondary, pressed: false, .. } => {
                    self.right_release(*pos);
                }
                Event::PointerGone => {
                    self.input.hover = None;
                    self.input.stroke_cursor = None;
                }
                // Some hosts send the shortcut and the clipboard event in the
                // same frame. Leave just the latter to the canvas or host.
                _ if keyboard && paired_clipboard_key(event, &events) => consumed.push(i),
                _ if keyboard && self.key_event(&ctx, event, time) => consumed.push(i),
                _ => {}
            }
        }
        if let Some(p) = last_move {
            self.pointer_moved(p, modifiers);
        }
        if !consumed.is_empty() {
            let mut i = 0;
            ui.input_mut(|input| {
                input.events.retain(|_| {
                    i += 1;
                    !consumed.contains(&(i - 1))
                });
            });
        }
        // A release outside the window may never arrive.
        if self.input.pressed && !down {
            self.input.pressed = false;
            self.release(ctx.pointer_latest_pos().unwrap_or(self.input.press_at));
        }

        self.long_press(&ctx, time);
        let pointer = ctx.pointer_latest_pos().filter(|_| on_canvas || self.input.pressed);
        self.input.hover = pointer.map(|p| map.to_canvas(p));
        if let Some(icon) = pointer.and_then(|p| self.cursor(map, p, hovered_control)) {
            ctx.set_cursor_icon(icon);
        }
    }

    pub(crate) fn track_press(&mut self, ctx: &egui::Context) {
        self.history.press = ctx.input(|i| i.pointer.any_down().then(|| i.pointer.press_start_time()).flatten());
    }

    fn count_click(&mut self, at: Pos2, time: f64) -> u32 {
        let clicks = match self.input.last_click {
            Some((when, place, n)) if time - when <= DOUBLE_CLICK && place.distance(at) <= 4.0 => n % 3 + 1,
            _ => 1,
        };
        self.input.last_click = Some((time, at, clicks));
        clicks
    }

    fn controls(&self, map: Mapping) -> Controls<'_> {
        let selected: Vec<_> = self.selection.iter().filter_map(|id| self.doc.get(*id)).map(|a| &**a).collect();
        let delete_label = format!("{} {}", self.translate("Delete"), selected.len());
        Controls { selected, map, delete_label }
    }

    fn reach(&self) -> f64 {
        8.0 / self.input.map.zoom
    }

    fn hit(&self, p: Pt) -> Option<&Arc<Annotation>> {
        // Added pictures lie under everything else.
        let over = |layer: bool| {
            let hits =
                |a: &&Arc<Annotation>| a.is_image_layer == layer && a.is_movable() && a.hit_test(p, self.reach());
            self.doc.annotations.iter().rev().find(hits)
        };
        over(false).or_else(|| over(true))
    }

    // Pointer

    fn press(&mut self, painter: &Painter, at: Pos2, modifiers: Modifiers, clicks: u32, time: f64) {
        self.input.stroke_cursor = None;
        let map = self.input.map;
        let p = map.to_canvas(at);
        self.input.press_at = at;
        if self.input.wheel.is_some() {
            return self.pick_from_wheel(at);
        }
        if let Some(edit) = &mut self.text_edit {
            if map.rect_to_screen(edit.frame).expand(4.0).contains(at) {
                let layout = edit.layout(self.settings.text_font_size, self.settings.color);
                let inside = p - edit.frame.min() - pt(INSET, INSET);
                edit.click(inside, clicks, modifiers.shift, &layout);
                self.input.caret_moved = time;
                self.gesture = Gesture::SelectText;
                return;
            }
            self.commit_text();
        }

        if self.tool == Tool::Crop && self.config.grow_to_fit && map.rect.contains(at) {
            self.select(&[]);
            self.gesture = Gesture::Crop { start: at, now: at };
            return;
        }
        let sampling = self.tool == Tool::ColorSampler;
        let through = self.tool != Tool::Select && modifiers.alt;
        if !through && !sampling {
            if let Some(control) = self.controls(map).hit(painter, at) {
                return match control {
                    Control::Delete => self.delete_selection(),
                    Control::EditText => self.edit_text(self.selection[0]),
                    _ => self.start_moving(p, Some(control), None),
                };
            }
            // Freehand tools draw over what is there. Holding still picks it up instead.
            let freehand = matches!(self.tool, Tool::Pencil | Tool::Marker);
            let hit = self.hit(p).map(|a| (a.id, a.tool));
            if let Some((id, tool)) = hit {
                if !freehand || modifiers.command || self.selection.len() > 1 {
                    if clicks >= 2 && tool == Tool::Text {
                        return self.edit_text(id);
                    }
                    let selected = self.selection.contains(&id);
                    if modifiers.command && !selected {
                        let ids: Vec<u64> = self.selection.iter().copied().chain([id]).collect();
                        self.select(&ids);
                    } else if !selected {
                        self.select(&[id]);
                    }
                    return self.start_moving(p, None, (modifiers.command && selected).then_some(id));
                }
                self.input.long_press = Some((time, p));
            }
        }
        if modifiers.command || self.tool == Tool::Select {
            if !modifiers.command {
                self.select(&[]);
            }
            self.gesture = Gesture::Lasso { start: at, now: at };
            return;
        }
        if !self.canvas_rect().contains(p) {
            return;
        }
        self.select(&[]);
        if self.tool == Tool::Measure
            && let Some(line) = self.auto_measure()
        {
            self.commit(line);
            return;
        }
        match self.tool {
            Tool::Text => self.gesture = Gesture::TextBox { start: p, now: p },
            Tool::ColorSampler => {
                if let Some((x, y)) = self.pixel_at(p) {
                    self.copy_sample(painter.ctx(), self.color_at(x, y), time);
                }
            }
            Tool::Stamp => self.place_stamp(p),
            _ => {
                if let Some(a) = self.new_drawing(p) {
                    self.gesture =
                        Gesture::Draw(Box::new(Drawing { a, from: p, axis: None, moved: false, guessed: false }));
                }
            }
        }
    }

    fn place_stamp(&mut self, p: Pt) {
        let Some(stamp) = self.stamp.clone() else { return };
        let r = stamp_rect(&stamp, p, self.settings.stamp_size);
        let mut a = Annotation::new(Tool::Stamp, r.min(), r.max(), Color::WHITE.with_alpha(0.0), 0.0);
        a.stamp = Some(stamp);
        self.commit(a);
    }

    fn new_drawing(&mut self, p: Pt) -> Option<Annotation> {
        let s = &self.settings;
        let mut start = p;
        let tool = match self.tool {
            Tool::Blur => Tool::Pixelate,
            tool => tool,
        };
        let width = match tool {
            Tool::Marker => s.marker_width,
            Tool::Number => s.number_size,
            Tool::Loupe => s.loupe_size,
            _ => s.stroke_width,
        };
        if tool == Tool::Measure && s.measure_clamp {
            start = self.canvas_rect().clamp(p);
        }
        let mut a = Annotation::new(tool, start, start, self.color_for(tool), width);
        let outline = s.outline_enabled.then_some(s.outline_color);
        match tool {
            Tool::Pencil => {
                a.line_style = s.line_style;
                a.points = Some(vec![p]);
                a.pressures = s.pencil_pressure_enabled.then(|| vec![self.input.pressure.unwrap_or(1.0)]);
            }
            Tool::Marker => {
                a.points = Some(vec![p]);
                if s.smart_marker_enabled {
                    if let Some(line) = self.text_line_at(p) {
                        a.stroke_width = (line.h + 4.0) / 6.0;
                    }
                    self.ask_for_text();
                }
            }
            Tool::Line => (a.line_style, a.outline_color) = (s.line_style, outline),
            Tool::Arrow => {
                (a.line_style, a.outline_color) = (s.line_style, outline);
                (a.arrow_style, a.arrow_reversed) = (s.arrow_style, s.arrow_reversed);
            }
            Tool::Rectangle | Tool::Ellipse => {
                let style = if outline.is_some() { LineStyle::Solid } else { s.line_style };
                (a.line_style, a.outline_color, a.fill) = (style, outline, s.fill);
                if tool == Tool::Rectangle {
                    a.corner_radius = s.corner_radius;
                }
            }
            Tool::Number => {
                a.outline_color = outline;
                a.number = Some(self.next_number());
                a.number_format = s.number_format;
            }
            Tool::Pixelate => a.censor_mode = if self.tool == Tool::Blur { CensorMode::Blur } else { s.censor_mode },
            Tool::Highlight => {
                a.color = Color::BLACK;
                a.dim_opacity = s.dim_opacity;
                a.line_style = if s.spotlight_dashed { LineStyle::Dashed } else { LineStyle::Solid };
            }
            Tool::Loupe => a = self.loupe_at(p),
            Tool::Measure => {
                a.measure_in_points = s.measure_in_points;
                a.calibration = self.doc.calibration;
            }
            Tool::FilledRectangle => {}
            _ => return None,
        }
        Some(a)
    }

    fn loupe_at(&self, center: Pt) -> Annotation {
        let s = &self.settings;
        let r = Rect::around(center, s.loupe_size / 2.0);
        let mut a = Annotation::new(Tool::Loupe, r.min(), r.max(), s.color, s.loupe_size);
        a.loupe_magnification = s.loupe_magnification;
        a.loupe_outline = s.loupe_outline_enabled;
        a.outline_color = Some(s.loupe_outline_color);
        a
    }

    fn pointer_moved(&mut self, at: Pos2, modifiers: Modifiers) {
        self.input.stroke_cursor = None;
        if let Some(wheel) = &mut self.input.wheel {
            return wheel.point_at(at);
        }
        let map = self.input.map;
        let p = map.to_canvas(at);
        if self.input.press_at.distance(at) > 3.0 {
            self.input.long_press = None;
        }
        match std::mem::take(&mut self.gesture) {
            Gesture::Draw(mut drawing) => {
                match &mut self.input.carry {
                    Some(last) => {
                        let d = p - *last;
                        *last = p;
                        drawing.a.translate(d);
                        drawing.from += d;
                    }
                    None => self.continue_drawing(&mut drawing, p, modifiers.shift),
                }
                self.gesture = Gesture::Draw(drawing);
            }
            Gesture::Move(mut moving) => {
                self.move_selected(&mut moving, p, modifiers);
                self.gesture = Gesture::Move(moving);
            }
            Gesture::Crop { start, .. } => self.gesture = Gesture::Crop { start, now: at },
            Gesture::Lasso { start, .. } => self.gesture = Gesture::Lasso { start, now: at },
            Gesture::TextBox { start, .. } => self.gesture = Gesture::TextBox { start, now: p },
            Gesture::SelectText => {
                if let Some(edit) = &mut self.text_edit
                    && self.input.press_at.distance(at) > 2.0
                {
                    let layout = edit.layout(self.settings.text_font_size, self.settings.color);
                    let inside = p - edit.frame.min() - pt(INSET, INSET);
                    edit.drag(inside, &layout);
                }
                self.gesture = Gesture::SelectText;
            }
            Gesture::None => {}
        }
    }

    /// How many real points a freehand stroke has so far.
    fn stroke_points(&self) -> usize {
        match &self.gesture {
            Gesture::Draw(d) => d.a.points.as_ref().map_or(0, |points| points.len() - usize::from(d.guessed)),
            _ => 0,
        }
    }

    fn continue_drawing(&mut self, d: &mut Drawing, p: Pt, shift: bool) {
        d.take_back_guess();
        let a = &mut d.a;
        d.moved |= (p - d.from).len() * self.input.map.zoom > 2.0;
        match a.tool {
            Tool::Pencil | Tool::Marker => {
                self.input.guides = (None, None);
                let points = a.points.get_or_insert_default();
                let p = if a.tool == Tool::Marker && self.settings.smart_marker_enabled {
                    pt(p.x, a.start.y)
                } else if shift {
                    let (anchor, horizontal) = d.axis.get_or_insert((*points.last().unwrap_or(&a.start), None));
                    let delta = p - *anchor;
                    if horizontal.is_none() && delta.len() > 5.0 {
                        *horizontal = Some(delta.x.abs() >= delta.y.abs());
                    }
                    match horizontal {
                        Some(true) => pt(p.x, anchor.y),
                        Some(false) => pt(anchor.x, p.y),
                        None => *anchor,
                    }
                } else {
                    d.axis = None;
                    p
                };
                if points.last() == Some(&p) {
                    return;
                }
                a.end = p;
                points.push(p);
                if let Some(pressures) = &mut a.pressures {
                    pressures.push(self.input.pressure.unwrap_or(1.0));
                }
            }
            Tool::Loupe => {
                // Dragging leaves the magnified place behind and takes the lens along.
                let rooted = (p - d.from).len() > 6.0;
                if rooted || a.loupe_source.is_some() {
                    let r = Rect::around(if rooted { p } else { d.from }, self.settings.loupe_size / 2.0);
                    (a.start, a.end) = (r.min(), r.max());
                    a.loupe_source = rooted.then(|| Rect::around(d.from, 1.0));
                    a.sync_loupe_source();
                }
            }
            _ => {
                let square = matches!(
                    a.tool,
                    Tool::Rectangle | Tool::FilledRectangle | Tool::Ellipse | Tool::Pixelate | Tool::Highlight
                );
                let area = self.canvas_rect();
                let mut to = if !shift {
                    self.snap(p, &[a.id])
                } else {
                    self.input.guides = (None, None);
                    if square {
                        snap_square(p, a.start)
                    } else if a.tool == Tool::Number {
                        p
                    } else {
                        snap45(p, a.start)
                    }
                };
                if a.tool == Tool::Measure && self.settings.measure_clamp {
                    to = if shift { clamp_along_ray(to, a.start, area) } else { area.clamp(to) };
                }
                a.end = to;
            }
        }
    }

    fn release(&mut self, at: Pos2) {
        self.input.long_press = None;
        self.input.carry = None;
        self.input.guides = (None, None);
        let map = self.input.map;
        match std::mem::take(&mut self.gesture) {
            Gesture::Draw(d) => self.finish_drawing(*d),
            Gesture::Move(m) => self.finish_moving(m),
            Gesture::Lasso { start, now } => {
                let area = map.rect_to_canvas(egui::Rect::from_two_pos(start, now));
                if area.has_area() {
                    let inside = |a: &&Arc<Annotation>| a.is_movable() && area.touches(a.bounds());
                    let mut ids = self.selection.clone();
                    ids.extend(self.doc.annotations.iter().filter(inside).map(|a| a.id));
                    self.select(&ids);
                }
            }
            Gesture::Crop { start, .. } => {
                let area = egui::Rect::from_two_pos(start, at);
                if area.width() > 5.
                    && area.height() > 5.
                    && let Some(r) = map.rect_to_canvas(area).intersect(self.canvas_rect())
                {
                    let pixel = |x: f64| (x * self.scale).round() as u32;
                    self.crop(pixel(r.x), pixel(r.y), pixel(r.w), pixel(r.h));
                }
            }
            Gesture::TextBox { start, .. } => {
                let r = Rect::from_points(start, map.to_canvas(at));
                let r = if r.w > 5.0 && r.h > 5.0 { r } else { Rect::new(start.x, start.y, DEFAULT_WIDTH, 0.0) };
                self.new_text(r);
            }
            Gesture::SelectText | Gesture::None => {}
        }
    }

    fn finish_drawing(&mut self, mut d: Drawing) {
        d.take_back_guess();
        let mut a = d.a;
        match a.tool {
            Tool::Pencil | Tool::Marker => {
                let points = a.points.take().unwrap_or_default();
                if points.len() < 3 {
                    let dot = points[0] + pt(0.5, 0.0);
                    let last = points.last().copied().filter(|p| *p != points[0]).unwrap_or(dot);
                    a.points = Some(vec![points[0], last, last]);
                    a.pressures = a.pressures.map(|p| vec![p[0]; 3]);
                } else if a.tool == Tool::Pencil && self.settings.pencil_smooth_mode > 0 {
                    let mut points = points;
                    let mut pressures = a.pressures.take();
                    if self.settings.pencil_smooth_mode == 2 {
                        // Repeating the end lets the average catch up with it.
                        const WINDOW: usize = 8;
                        let last = points[points.len() - 1];
                        points.extend([last; WINDOW - 1]);
                        points = moving_average(&points, WINDOW);
                        if let Some(p) = &mut pressures {
                            p.extend([p[p.len() - 1]; WINDOW - 1]);
                            let averaged: Vec<Pt> = p.iter().map(|v| pt(*v, 0.0)).collect();
                            *p = moving_average(&averaged, WINDOW / 2).iter().map(|v| v.x).collect();
                        }
                    }
                    let smooth = chaikin(&points, 2);
                    a.pressures = pressures.map(|p| interpolate_to_count(&p, smooth.len()));
                    a.points = Some(smooth);
                } else {
                    a.points = Some(points);
                }
                if a.tool == Tool::Marker && self.settings.smart_marker_enabled {
                    if self.text_lines.is_some() {
                        self.snap_to_text(&mut a);
                    } else {
                        self.waiting.push(WaitingForText::Marker(a.id));
                    }
                }
                self.input.stroke_cursor = a.points.as_ref().and_then(|points| points.last().copied());
                self.commit(a);
            }
            Tool::Number | Tool::Loupe => self.commit(a),
            _ => {
                let size = a.end - a.start;
                if !d.moved || size.x.abs() <= 2.0 && size.y.abs() <= 2.0 {
                    return;
                }
                if a.tool == Tool::Pixelate && self.settings.censor_text_only {
                    let area = a.bounds();
                    if self.text_lines.is_some() {
                        return self.censor_text_in(area);
                    }
                    self.waiting.push(WaitingForText::Censor(area));
                    return self.ask_for_text();
                }
                self.commit(a);
            }
        }
    }

    fn commit(&mut self, a: Annotation) {
        let reference = (a.tool == Tool::Measure && self.popovers.awaiting_reference).then_some(a.id);
        self.add(a);
        if let Some(id) = reference {
            self.popovers.awaiting_reference = false;
            self.select(&[id]);
            self.popovers.open_scale = true;
        }
    }

    // Moving and resizing

    fn start_moving(&mut self, from: Pt, control: Option<Control>, deselect: Option<u64>) {
        self.gesture = Gesture::Move(Moving { before: self.doc.clone(), from, control, moved: false, deselect });
    }

    fn move_selected(&mut self, m: &mut Moving, p: Pt, modifiers: Modifiers) {
        if !m.moved && (p - m.from).len() * self.input.map.zoom < 2.0 {
            return;
        }
        m.moved = true;
        let delta = p - m.from;
        self.input.guides = (None, None);
        let Some(control) = m.control else {
            let selected = self.selection.clone();
            let Some(first) = selected.first().and_then(|id| m.before.get(*id)) else { return };
            // WPF anchors the group at the first selected object's top left.
            let origin = first.bounds().min();
            let delta = if modifiers.alt { delta } else { self.snap(origin + delta, &selected) - origin };
            for id in selected {
                self.put_moved(m, id, |a| a.translate(delta));
            }
            return;
        };
        let Some(&id) = self.selection.first() else { return };
        let snapped = match control {
            Control::Waypoint(_) if !modifiers.alt => self.snap(p, &[id]),
            _ => p,
        };
        self.put_moved(m, id, |a| match control {
            Control::Rotate => {
                let center = a.bounds().center();
                let (from, to) = (m.from - center, p - center);
                let mut angle = a.rotation + to.y.atan2(to.x) - from.y.atan2(from.x);
                let step = std::f64::consts::PI / 12.0;
                if modifiers.shift {
                    angle = (angle / step).round_ties_even() * step;
                }
                a.rotation = angle;
            }
            Control::LoupeSource => a.loupe_source = a.loupe_source.map(|r| r.offset(delta)),
            Control::LoupeSourceSize => {
                let Some(source) = a.loupe_source else { return };
                let radius = (p - source.center()).len().max(1.0);
                a.loupe_magnification = (a.loupe_lens().w / (radius * 2.0)).clamp(1.1, 6.0);
                a.sync_loupe_source();
            }
            Control::Bend => a.control = Some(p),
            Control::Waypoint(i) => {
                let mut points = a.waypoints();
                points[i] = snapped;
                a.start = points[0];
                a.end = points[points.len() - 1];
                a.anchors = (points.len() > 2).then_some(points);
                a.control = None;
            }
            Control::Resize(side) => {
                let r = a.bounds();
                let handle = |r: Rect| r.center() + pt(side.0 as f64 * r.w / 2.0, side.1 as f64 * r.h / 2.0);
                let target = handle(r) + delta.rotated(-a.rotation);
                let next = resized(r, side, target, modifiers.shift.then_some(r.w / r.h.max(1.0)));
                a.fit_to(next);
                if a.tool == Tool::Text {
                    a.fit_text();
                }
            }
            Control::Delete | Control::EditText => {}
        });
    }

    /// Replaces an annotation with a changed copy of how it was when the drag began.
    fn put_moved(&mut self, m: &Moving, id: u64, change: impl FnOnce(&mut Annotation)) {
        let (Some(before), Some(i)) = (m.before.get(id), self.doc.index(id)) else { return };
        let mut a = (**before).clone();
        change(&mut a);
        if a.tool.is_censor() {
            // The old effect belongs to the old place. A plain preview shows until the drag ends.
            a.baked = None;
        }
        self.doc.annotations[i] = Arc::new(a);
    }

    fn finish_moving(&mut self, m: Moving) {
        if !m.moved {
            if let Some(id) = m.deselect {
                let rest: Vec<u64> = self.selection.iter().copied().filter(|s| *s != id).collect();
                self.select(&rest);
            }
            return;
        }
        if matches!(m.control, Some(Control::Resize(_)))
            && let Some(&id) = self.selection.first()
            && let Some(a) = self.doc.get_mut(id)
            && a.tool == Tool::Text
            && a.has_text()
        {
            a.text_image = crate::draw::text_snapshot(a);
        }
        self.history.push(m.before, &mut self.doc);
        self.after_move();
    }

    /// Refreshes what depends on where the selected annotations are.
    fn after_move(&mut self) {
        let ids = self.selection.clone();
        if ids.iter().any(|id| self.doc.get(*id).is_some_and(|a| a.is_image_layer)) {
            self.rebake_all();
        } else {
            self.rebake(&ids);
        }
        if self.config.grow_to_fit {
            self.grow();
        }
    }

    pub(crate) fn cancel_gesture(&mut self) {
        self.input.guides = (None, None);
        self.input.stroke_cursor = None;
        self.input.long_press = None;
        self.input.carry = None;
        self.input.wheel = None;
        if let Gesture::Move(m) = std::mem::take(&mut self.gesture) {
            self.doc = m.before;
        }
    }

    fn nudge(&mut self, by: Pt) {
        self.history.checkpoint_merged(&mut self.doc, "nudge");
        for id in self.selection.clone() {
            if let Some(a) = self.doc.get_mut(id) {
                a.translate(by);
            }
        }
        self.after_move();
    }

    /// Lines worth aligning with: the edges and middle of the image and of the other annotations.
    fn snap_lines(&self, except: &[u64]) -> (Vec<f64>, Vec<f64>) {
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        if !self.settings.snap_guides {
            return (xs, ys);
        }
        let others = self.doc.annotations.iter().filter(|a| !except.contains(&a.id)).map(|a| a.bounds());
        for r in std::iter::once(self.canvas_rect()).chain(others) {
            xs.extend([r.x, r.right(), r.center().x]);
            ys.extend([r.y, r.bottom(), r.center().y]);
        }
        (xs, ys)
    }

    fn snap(&mut self, p: Pt, except: &[u64]) -> Pt {
        let (xs, ys) = self.snap_lines(except);
        let reach = 5.0 / self.input.map.zoom;
        let (x, y) = (nearest(&xs, p.x, reach), nearest(&ys, p.y, reach));
        self.input.guides = (x, y);
        pt(x.unwrap_or(p.x), y.unwrap_or(p.y))
    }

    fn long_press(&mut self, ctx: &egui::Context, time: f64) {
        let Some((since, p)) = self.input.long_press else { return };
        if time - since < LONG_PRESS {
            return ctx.request_repaint_after_secs((LONG_PRESS - (time - since)) as f32);
        }
        self.input.long_press = None;
        if let Some(id) = self.hit(p).map(|a| a.id) {
            self.select(&[id]);
            self.start_moving(p, None, None);
        }
    }

    // Right button

    fn right_press(&mut self, at: Pos2, modifiers: Modifiers) {
        let p = self.input.map.to_canvas(at);
        if self.text_edit.is_none()
            && let Some(id) = self.hit(p).filter(|a| matches!(a.tool, Tool::Line | Tool::Arrow)).map(|a| a.id)
        {
            self.history.checkpoint(&mut self.doc);
            if let Some(a) = self.doc.get_mut(id) {
                a.add_anchor(p);
            }
            return self.select(&[id]);
        }
        self.input.wheel = Some(Wheel::new(at, modifiers.command));
    }

    fn right_release(&mut self, at: Pos2) {
        if let Some(wheel) = &mut self.input.wheel
            && !wheel.sticky
        {
            wheel.point_at(at);
            // A plain click leaves the wheel open for the next one to pick a color.
            if wheel.color().is_some() { self.pick_from_wheel(at) } else { wheel.sticky = true }
        }
    }

    fn pick_from_wheel(&mut self, at: Pos2) {
        if let Some(mut wheel) = self.input.wheel.take() {
            wheel.point_at(at);
            if let Some(color) = wheel.color() {
                self.apply_color(color, None);
            }
        }
    }

    // Eyedropper and ruler

    fn pixel_at(&self, p: Pt) -> Option<(u32, u32)> {
        let q = p * self.scale;
        let [w, h] = self.size();
        (q.x >= 0.0 && q.y >= 0.0 && q.x < w as f64 && q.y < h as f64).then_some((q.x as u32, q.y as u32))
    }

    /// The current source or host-adjusted preview, without annotations.
    pub fn shown_base(&self) -> &Picture {
        self.display_base.as_ref().unwrap_or(&self.doc.base)
    }

    fn color_at(&self, x: u32, y: u32) -> Color {
        sample_pixel(self.shown_base().image(), x, y)
    }

    fn copy_sample(&mut self, ctx: &egui::Context, color: Color, time: f64) {
        ctx.copy_text(color.hex());
        self.input.toast = Some((self.translate("Copied %@").replace("%@", &color.hex()), time + 2.0));
        self.events.push(CanvasEvent::ColorPicked(color));
        ctx.request_repaint();
    }

    /// Allow the eyedropper to sample the frozen display outside the capture.
    /// The canvas itself handles points inside the selected area.
    pub fn show_external_sampler(&mut self, ui: &mut Ui, image: &RgbaImage, screen: egui::Rect, selected: egui::Rect) {
        if self.tool != Tool::ColorSampler
            || !self.config.interactive
            || self.input.wheel.is_some()
            || egui::Popup::is_any_open(ui.ctx())
            || !ui.rect_contains_pointer(screen)
        {
            return;
        }
        let Some(at) = ui.ctx().pointer_hover_pos().filter(|p| !selected.contains(*p)) else { return };
        let Some((x, y)) = external_pixel(image, screen, at) else { return };
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        Self::paint_magnifier(ui.painter(), at, image, x, y);
        if ui.input(|i| i.pointer.primary_pressed()) {
            self.select(&[]);
            self.copy_sample(ui.ctx(), sample_pixel(image, x, y), ui.input(|i| i.time));
        }
    }

    /// The stretch of even color under the pointer, while 1 or 2 is held.
    fn auto_measure(&self) -> Option<Annotation> {
        let vertical = self.input.auto_measure.filter(|_| self.tool == Tool::Measure)?;
        let (x, y) = self.pixel_at(self.input.hover?)?;
        let [w, h] = self.size();
        let (at, limit) = if vertical { (y, h) } else { (x, w) };
        let pixel = |i: u32| if vertical { self.color_at(x, i) } else { self.color_at(i, y) };
        let reference = pixel(at);
        let same = |i: &u32| {
            let c = pixel(*i);
            let d = |a: u8, b: u8| a.abs_diff(b) as u32;
            d(c.r, reference.r) + d(c.g, reference.g) + d(c.b, reference.b) <= 30
        };
        let first = (0..at).rev().take_while(same).last().unwrap_or(at);
        let last = (at + 1..limit).take_while(same).last().unwrap_or(at);
        // The ruler connects the matching pixel coordinates, as in WPF.
        let (first, last) = (first as f64, last as f64);
        let middle = if vertical { x } else { y } as f64;
        let place = |v: f64| if vertical { pt(middle, v) } else { pt(v, middle) } / self.scale;
        let color = self.color_for(Tool::Measure);
        let mut a = Annotation::new(Tool::Measure, place(first), place(last), color, self.settings.stroke_width);
        a.measure_in_points = self.settings.measure_in_points;
        a.calibration = self.doc.calibration;
        Some(a)
    }

    // Recognized text

    /// Asks the host for the lines of text, once per image.
    pub(crate) fn ask_for_text(&mut self) {
        if self.text_lines.is_none() && self.input.asked_for_text != Some(self.base_id()) {
            self.input.asked_for_text = Some(self.base_id());
            self.events.push(CanvasEvent::RecognizeText);
        }
    }

    fn text_line_at(&self, p: Pt) -> Option<Rect> {
        let near = |l: &&Rect| l.expand2(10.0, l.h * 0.5).contains(p);
        let lines = self.text_lines.iter().flatten().filter(near);
        lines.min_by(|a, b| (a.center().y - p.y).abs().total_cmp(&(b.center().y - p.y).abs())).copied()
    }

    /// Lays a marker stroke over the line of text it covers most.
    pub(crate) fn snap_to_text(&self, a: &mut Annotation) {
        let Some(points) = a.points.as_deref().filter(|p| !p.is_empty()) else { return };
        let (min, max) = points.iter().fold((f64::MAX, f64::MIN), |(l, r), p| (l.min(p.x), r.max(p.x)));
        let y = points[0].y;
        let overlap = |l: &Rect| max.min(l.right()) - min.max(l.x);
        let lines = self.text_lines.iter().flatten();
        let best = lines
            .filter(|l| y >= l.y - 8.0 && y <= l.bottom() + 8.0 && overlap(l) > 10.0)
            .max_by(|a, b| overlap(a).total_cmp(&overlap(b)));
        if let Some(line) = best {
            let middle = line.y + line.h * 0.45;
            (a.start, a.end) = (pt(min, middle), pt(max, middle));
            a.points = Some(vec![a.start, a.end]);
            a.stroke_width = (line.h + 4.0) / 6.0;
        }
    }

    pub(crate) fn censor_text_in(&mut self, area: Rect) {
        let lines = self.text_lines.iter().flatten().filter_map(|l| l.intersect(area));
        let censors = lines.map(|l| self.new_censor(l.expand(2.0))).collect();
        self.add_all(censors);
    }

    // Text

    fn new_text(&mut self, frame: Rect) {
        self.text_style.color = Some(self.color_for(Tool::Text));
        let mut style = self.text_style.clone();
        style.font_size = Some(self.settings.text_font_size);
        let mut edit = TextEdit::new(frame, None, style, self.text_align);
        edit.frame.h = min_height(self.settings.text_font_size);
        self.text_edit = Some(edit);
    }

    pub(crate) fn edit_text(&mut self, id: u64) {
        self.commit_text();
        let Some(a) = self.doc.get(id).filter(|a| a.tool == Tool::Text).cloned() else { return };
        self.select(&[id]);
        if a.text_image.is_some() && !a.has_text() {
            // A legacy bitmap without an editable text run must survive a double-click.
            return;
        }
        self.adopt_text_style(&a);
        let rich = a.styled_text().unwrap_or_default();
        let mut frame = a.text_rect.unwrap_or(a.bounds());
        if !a.text_wraps() {
            // Room to type on, instead of wrapping at the width the text happened to have.
            let width = frame.w.max(DEFAULT_WIDTH);
            frame = widened(frame, width, rich.align);
        }
        let mut edit = TextEdit::new(frame, Some(&rich), a.default_text_style(), rich.align);
        edit.original = Some(a);
        self.text_edit = Some(edit);
        self.selection.clear();
    }

    /// The annotation the text being typed would make, and the one it replaces.
    pub(crate) fn edited_text(&self) -> Option<(Annotation, Option<u64>)> {
        let edit = self.text_edit.as_ref()?;
        let s = &self.settings;
        let original = edit.original.as_deref();
        let color = self.color_for(Tool::Text);
        let layout = edit.layout(s.text_font_size, color);
        let (w, h) = layout.size();
        let height = (h.ceil() + 2.0 * INSET).max(min_height(s.text_font_size));
        let width = (w.ceil() + 2.0 * INSET).clamp(20.0, edit.frame.w.max(20.0));
        let rich = edit.rich();
        let frame = widened(Rect { h: height, ..edit.frame }, width, rich.align);
        let mut a = match original {
            Some(a) => Annotation { start: frame.min(), end: frame.max(), ..a.clone() },
            None => Annotation::new(Tool::Text, frame.min(), frame.max(), color, s.stroke_width),
        };
        a.text_rect = Some(frame);
        a.text = Some(rich.text());
        a.align = rich.align;
        a.rich_text = Some(rich);
        a.text_image = None;
        self.style_text(&mut a);
        Some((a, original.map(|a| a.id)))
    }

    /// Gives a text annotation the text tool's current look, except for its runs.
    pub(crate) fn style_text(&self, a: &mut Annotation) {
        let s = &self.settings;
        a.font_size = s.text_font_size;
        a.font_family = Some(s.text_font_family.as_str()).filter(|f| *f != "System").map(Into::into);
        let style = &self.text_style;
        (a.bold, a.italic, a.underline, a.strikethrough) =
            (style.bold, style.italic, style.underline, style.strikethrough);
        a.text_background = s.text_background_enabled.then_some(s.text_background);
        a.text_outline = s.text_outline_enabled.then_some(s.text_outline_color);
        a.text_stroke = s.text_stroke_enabled.then_some(s.text_stroke_color);
    }

    /// Finishes typing and keeps the text. Does nothing when no text is being edited.
    pub fn commit_text(&mut self) {
        let made = self.edited_text();
        let Some(edit) = self.text_edit.take() else { return };
        if matches!(self.gesture, Gesture::SelectText) {
            self.gesture = Gesture::None;
        }
        let Some((mut a, _)) = made else { return };
        let empty = edit.is_empty();
        match edit.original {
            None if empty => {}
            None => {
                a.text_image = crate::draw::text_snapshot(&a);
                self.add(a);
            }
            Some(original) if empty => {
                self.history.checkpoint(&mut self.doc);
                self.doc.annotations.retain(|a| a.id != original.id);
            }
            Some(original) => {
                let unchanged = a.rich_text == original.styled_text() && a.same_text_look(&original);
                if !unchanged && let Some(i) = self.doc.index(original.id) {
                    a.text_image = crate::draw::text_snapshot(&a);
                    self.history.checkpoint(&mut self.doc);
                    self.doc.annotations[i] = Arc::new(a);
                }
            }
        }
    }

    /// Stops typing and forgets the changes.
    pub fn cancel_text(&mut self) {
        self.text_edit = None;
        self.gesture = Gesture::None;
    }

    pub fn is_editing_text(&self) -> bool {
        self.text_edit.is_some()
    }

    // Keyboard

    /// Handles an event and tells whether it was meant for the canvas.
    fn key_event(&mut self, ctx: &egui::Context, event: &Event, time: f64) -> bool {
        // egui-winit sends these clipboard actions in place of their key
        // events. A user-assigned undo or redo still takes precedence.
        let clipboard_key = match event {
            Event::Copy => Some(Key::C),
            Event::Cut => Some(Key::X),
            Event::Paste(_) => Some(Key::V),
            _ => None,
        };
        if let Some(key) = clipboard_key {
            let modifiers = ctx.input(|i| i.modifiers);
            let matches = |binding: &egui::KeyboardShortcut| {
                key == binding.logical_key && modifiers.matches_exact(binding.modifiers)
            };
            let undo = self.config.shortcuts.undo.iter().any(matches);
            if undo || self.config.shortcuts.redo.iter().any(matches) {
                self.input.caret_moved = time;
                self.step_history(undo);
                self.sync_letter_style();
                return true;
            }
        }
        if self.text_edit.is_some() {
            return self.text_event(ctx, event, time);
        }
        match event {
            Event::Copy if !self.selection.is_empty() => {
                // Even if the clipboard is busy the command was for the
                // selection. Don't let the host copy the whole screenshot.
                self.copy();
                true
            }
            Event::Cut if !self.selection.is_empty() => {
                let copied = self.copy();
                if copied {
                    self.delete_selection();
                }
                copied
            }
            Event::Paste(_) => self.paste(),
            Event::Key { key, pressed, repeat, modifiers, .. } => {
                if *pressed {
                    self.key_down(*key, *modifiers, *repeat)
                } else {
                    self.key_up(*key)
                }
            }
            _ => false,
        }
    }

    fn key_up(&mut self, key: Key) -> bool {
        match key {
            Key::Space => self.input.carry.take().is_some(),
            Key::Num1 | Key::Num2 => self.input.auto_measure.take().is_some(),
            _ => false,
        }
    }

    fn key_down(&mut self, key: Key, modifiers: Modifiers, repeat: bool) -> bool {
        let is = |list: &[egui::KeyboardShortcut]| {
            list.iter().any(|s| s.logical_key == key && modifiers.matches_exact(s.modifiers))
        };
        if is(&self.config.shortcuts.undo) {
            self.undo();
            return true;
        }
        if is(&self.config.shortcuts.redo) {
            self.redo();
            return true;
        }
        if modifiers.command_only() {
            match key {
                Key::C if !self.selection.is_empty() => {
                    self.copy();
                }
                Key::X if !self.selection.is_empty() => {
                    if self.copy() {
                        self.delete_selection();
                    }
                }
                Key::V => return self.paste(),
                Key::D if !self.selection.is_empty() => self.duplicate_selection(),
                Key::A if self.doc.annotations.iter().any(|a| a.is_movable()) => {
                    let all = self.doc.annotations.iter().filter(|a| a.is_movable());
                    let ids: Vec<u64> = all.map(|a| a.id).collect();
                    self.set_tool(Tool::Select);
                    self.select(&ids);
                }
                _ => return false,
            }
            return true;
        }
        if modifiers.command || modifiers.alt {
            return false;
        }
        if key == Key::Escape {
            let busy = !matches!(self.gesture, Gesture::None) || self.input.wheel.is_some();
            if busy {
                self.cancel_gesture();
            } else if !self.selection.is_empty() {
                self.select(&[]);
            } else {
                return false;
            }
            return true;
        }
        let idle = matches!(self.gesture, Gesture::None);
        let step = if modifiers.shift { 10.0 } else { 1.0 };
        let by = match key {
            Key::ArrowLeft => Some(pt(-step, 0.0)),
            Key::ArrowRight => Some(pt(step, 0.0)),
            Key::ArrowUp => Some(pt(0.0, -step)),
            Key::ArrowDown => Some(pt(0.0, step)),
            _ => None,
        };
        if let Some(by) = by {
            if idle && !self.selection.is_empty() {
                self.nudge(by);
                return true;
            }
            return false;
        }
        match key {
            Key::Delete | Key::Backspace if idle && modifiers.is_none() && !self.selection.is_empty() => {
                self.delete_selection();
                return true;
            }
            Key::Space if matches!(self.gesture, Gesture::Draw(_)) => {
                if self.input.carry.is_none() {
                    self.input.carry = self.input.hover;
                }
                return true;
            }
            Key::Num1 | Key::Num2 if self.tool == Tool::Measure => {
                self.input.auto_measure = Some(key == Key::Num1);
                return true;
            }
            _ => {}
        }
        let tool = self.config.shortcuts.tools.iter().find(|(k, _)| *k == key).map(|(_, t)| *t);
        if let Some(tool) = tool.filter(|_| idle && !repeat) {
            self.set_tool(tool);
            return true;
        }
        false
    }

    /// Puts the selected annotations on the clipboard.
    fn copy(&self) -> bool {
        let Some(json) = self.copy_selection() else { return false };
        let selected = self.selection.iter().filter_map(|id| self.doc.get(*id));
        let text: Vec<&str> = selected.filter_map(|a| a.text.as_deref()).collect();
        let text = if text.is_empty() { "Winshot annotations".to_owned() } else { text.join("\n") };
        clipboard::write(json.to_string().as_bytes(), &text).is_ok()
    }

    /// Pastes annotations from the clipboard. `false` when there are none, so the host can paste an image.
    pub fn paste(&mut self) -> bool {
        let json = clipboard::read().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        json.is_some_and(|json| self.paste_annotations(&json).is_ok())
    }

    fn text_event(&mut self, ctx: &egui::Context, event: &Event, time: f64) -> bool {
        let shortcuts = &self.config.shortcuts;
        let Some(edit) = &mut self.text_edit else { return false };
        let font_size = self.settings.text_font_size;
        let color = self.settings.color;
        self.input.caret_moved = time;
        match event {
            Event::Text(text) => edit.insert(text),
            Event::Paste(text) => {
                if !text.is_empty() {
                    edit.insert(&text.replace("\r\n", "\n"));
                }
            }
            Event::Copy | Event::Cut => {
                let text = edit.selected_text();
                if !text.is_empty() {
                    ctx.copy_text(text);
                    if matches!(event, Event::Cut) {
                        edit.insert("");
                    }
                }
            }
            Event::Ime(ImeEvent::Preedit(text)) => edit.compose(text),
            Event::Ime(ImeEvent::Commit(text)) => edit.insert(text),
            Event::Key { key, pressed, modifiers, .. } => {
                let is = |list: &[egui::KeyboardShortcut]| {
                    list.iter().any(|s| s.logical_key == *key && modifiers.matches_exact(s.modifiers))
                };
                let word = modifiers.command;
                let motion = match key {
                    Key::ArrowLeft if word => Motion::WordLeft,
                    Key::ArrowLeft => Motion::Left,
                    Key::ArrowRight if word => Motion::WordRight,
                    Key::ArrowRight => Motion::Right,
                    Key::ArrowUp => Motion::Up,
                    Key::ArrowDown => Motion::Down,
                    Key::Home if word => Motion::Start,
                    Key::Home => Motion::LineStart,
                    Key::End if word => Motion::End,
                    Key::End => Motion::LineEnd,
                    Key::Backspace if word => Motion::WordLeft,
                    Key::Backspace => Motion::Left,
                    Key::Delete if word => Motion::WordRight,
                    Key::Delete => Motion::Right,
                    _ => {
                        if !pressed {
                            return !modifiers.command && !modifiers.alt;
                        }
                        if is(&shortcuts.undo) {
                            edit.undo();
                        } else if is(&shortcuts.redo) {
                            edit.redo();
                        } else if modifiers.command_only() {
                            match key {
                                Key::A => edit.select_all(),
                                Key::B => self.toggle_letters(|s| &mut s.bold),
                                Key::I => self.toggle_letters(|s| &mut s.italic),
                                Key::U => self.toggle_letters(|s| &mut s.underline),
                                Key::Enter => self.commit_text(),
                                _ => return false,
                            }
                        } else if modifiers.alt || modifiers.command {
                            return false;
                        } else {
                            match key {
                                Key::Enter if modifiers.shift => edit.insert("\n"),
                                Key::Enter => self.commit_text(),
                                Key::Escape => self.cancel_text(),
                                _ => return key.name().len() == 1 || matches!(key, Key::Space | Key::Tab),
                            }
                        }
                        self.sync_letter_style();
                        return true;
                    }
                };
                if *pressed {
                    let layout = edit.layout(font_size, color);
                    if matches!(key, Key::Backspace | Key::Delete) {
                        edit.delete(motion, &layout);
                    } else {
                        edit.move_caret(motion, modifiers.shift, &layout);
                    }
                }
            }
            _ => return false,
        }
        self.sync_letter_style();
        true
    }

    /// Lets the toolbar show the style at the caret.
    fn sync_letter_style(&mut self) {
        if let Some(edit) = &self.text_edit {
            let TextStyle { bold, italic, underline, strikethrough, .. } = edit.typing;
            let style = &mut self.text_style;
            (style.bold, style.italic, style.underline, style.strikethrough) = (bold, italic, underline, strikethrough);
        }
    }

    // Painting

    fn cursor(&self, map: Mapping, p: Pos2, control: Option<Control>) -> Option<CursorIcon> {
        if self.input.wheel.is_some() {
            return Some(CursorIcon::Default);
        }
        if let Some(edit) = &self.text_edit
            && map.rect_to_screen(edit.frame).expand(4.0).contains(p)
        {
            return Some(CursorIcon::Text);
        }
        if let Gesture::Move(m) = &self.gesture {
            let rotation = self.selected().map_or(0.0, |a| a.rotation);
            return Some(m.control.map_or(CursorIcon::Move, |c| match c {
                Control::Rotate => CursorIcon::Grabbing,
                c => c.cursor(rotation),
            }));
        }
        if self.tool == Tool::ColorSampler {
            return Some(CursorIcon::Crosshair);
        }
        if let Some(control) = control {
            return Some(control.cursor(self.selected().map_or(0.0, |a| a.rotation)));
        }
        let over = matches!(self.gesture, Gesture::None) && self.hit(map.to_canvas(p)).is_some();
        Some(match self.tool {
            Tool::Select if over => CursorIcon::Move,
            Tool::Select => CursorIcon::Default,
            Tool::Pencil | Tool::Marker | Tool::Crop => CursorIcon::Crosshair,
            _ if over => CursorIcon::Move,
            Tool::Text => CursorIcon::Text,
            _ => CursorIcon::Crosshair,
        })
    }

    fn paint(&mut self, ui: &mut Ui, map: Mapping, selected: egui::Rect, paint_base: bool) {
        let time = ui.input(|i| i.time);
        // Annotations end at the edge of the image, as they do in the export.
        let inside = ui.painter().with_clip_rect(ui.clip_rect().intersect(selected));
        let painter = ui.painter().clone();
        let under = self.under_while_moving();
        if paint_base {
            self.view.paint_base(&inside, map, &under.0);
        }

        let moving: Vec<u64> = match &self.gesture {
            Gesture::Move(m) if m.moved => self.selection.clone(),
            _ => Vec::new(),
        };
        let edited = self.edited_text();
        let replaced = edited.as_ref().and_then(|(_, id)| *id);
        let (mut live, committed): (Vec<_>, Vec<_>) =
            self.doc.annotations.iter().cloned().partition(|a| moving.contains(&a.id));
        let committed: Vec<_> = committed.into_iter().filter(|a| Some(a.id) != replaced).collect();
        let mut opacity = 1.0;
        match &self.gesture {
            Gesture::Draw(d) => live.push(Arc::new(d.a.clone())),
            Gesture::None if self.config.interactive => {
                if let Some(line) = self.auto_measure() {
                    live.push(Arc::new(line));
                } else if let Some((preview, alpha)) = self.tool_preview() {
                    live.push(Arc::new(preview));
                    opacity = alpha;
                }
            }
            _ => {}
        }
        let spotlights = spotlights(committed.iter().chain(&live));
        let request =
            |annotations, spotlights| Request { annotations, spotlights, under: under.1.clone(), scale: self.scale };
        self.view.paint_committed(&inside, map, selected, request(committed, spotlights));

        if let Some((a, _)) = edited {
            self.paint_text_selection(&inside, map);
            live.push(Arc::new(a));
        }
        self.view.paint_live(&inside, map, selected, request(live, Vec::new()), opacity);
        self.paint_caret(ui, map, time);

        if !self.config.interactive {
            return;
        }
        if self.text_edit.is_none() {
            let hovered = self.input.hover.filter(|_| self.selection.is_empty() && self.tool == Tool::Select);
            if let Some(a) = hovered.and_then(|p| self.hit(p)) {
                paint_hover(&painter, a, map);
            }
            self.controls(map).paint(&painter, &self.config.theme);
        }
        self.paint_cursor_preview(&inside, map);
        let blue: Color32 = Color::BLUE.with_alpha(0.85).into();
        match self.gesture {
            Gesture::Lasso { start, now } if start.distance(now) > 1.0 => {
                let r = egui::Rect::from_two_pos(start, now);
                painter.rect(r, 0.0, Color::BLUE.with_alpha(0.1), Stroke::new(1.0_f32, blue), StrokeKind::Middle);
            }
            Gesture::Crop { start, now } => {
                let r = egui::Rect::from_two_pos(start, now);
                inside.rect_stroke(r, 0., Stroke::new(1_f32, Color32::WHITE), StrokeKind::Middle);
            }
            Gesture::TextBox { start, now } => {
                let r = egui::Rect::from_two_pos(map.to_screen(start), map.to_screen(now));
                painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, blue), StrokeKind::Middle);
            }
            _ => {}
        }
        let guide = Stroke::new(1.0_f32, blue);
        if let Some(x) = self.input.guides.0 {
            painter.vline(map.to_screen(pt(x, 0.0)).x, map.rect.y_range(), guide);
        }
        if let Some(y) = self.input.guides.1 {
            painter.hline(map.rect.x_range(), map.to_screen(pt(0.0, y)).y, guide);
        }
        if self.tool == Tool::ColorSampler
            && let Some(p) = self.input.hover
            && let Some((x, y)) = self.pixel_at(p)
        {
            Self::paint_magnifier(&painter, map.to_screen(p), self.shown_base().image(), x, y);
        }
        if let Some(wheel) = &self.input.wheel {
            wheel.paint(&painter, self.settings.color);
        }
        self.paint_toast(&painter, map, time);
    }

    /// The base to show, and what loupes magnify. During a drag, loupes keep showing the state before it.
    fn under_while_moving(&mut self) -> (Picture, Picture) {
        let base = self.shown_base().clone();
        let under = match (&self.gesture, self.composites.iter().find(|c| c.1)) {
            (Gesture::Move(m), Some((_, _, before))) if m.moved => before.clone(),
            _ => self.magnified(),
        };
        (base, under)
    }

    /// What a click would place, shown at the pointer.
    fn tool_preview(&self) -> Option<(Annotation, f32)> {
        let p = self.input.hover.filter(|p| self.canvas_rect().contains(*p) && self.text_edit.is_none())?;
        if self.input.wheel.is_some() || self.hit(p).is_some() || !self.selection.is_empty() {
            return None;
        }
        match self.tool {
            Tool::Loupe => Some((self.loupe_at(p), 1.0)),
            Tool::Stamp => {
                let stamp = self.stamp.clone()?;
                let r = stamp_rect(&stamp, p, self.settings.stamp_size);
                let mut a = Annotation::new(Tool::Stamp, r.min(), r.max(), Color::WHITE, 0.0);
                a.stamp = Some(stamp);
                Some((a, 0.5))
            }
            _ => None,
        }
    }

    /// The size of the pencil or marker around the pointer.
    fn paint_cursor_preview(&self, painter: &Painter, map: Mapping) {
        let Some(p) = self.input.hover.filter(|_| matches!(self.gesture, Gesture::None) && self.input.wheel.is_none())
        else {
            return;
        };
        let p = self.input.stroke_cursor.unwrap_or(p);
        if !self.canvas_rect().contains(p) {
            return;
        }
        let s = &self.settings;
        let at = map.to_screen(p);
        match self.tool {
            Tool::Pencil => {
                let radius = ((s.stroke_width / 2.0).max(2.0) * map.zoom) as f32;
                painter.circle_filled(at, radius, self.color_for(Tool::Pencil));
                painter.circle_stroke(at, radius + 0.5, Stroke::new(1.0_f32, Color32::from_white_alpha(153)));
                painter.circle_stroke(at, radius - 0.5, Stroke::new(0.5_f32, Color32::from_black_alpha(77)));
            }
            Tool::Marker => {
                let smart = s.smart_marker_enabled;
                let line = self.text_line_at(p).filter(|_| smart);
                let height = (line.map_or(s.marker_width * 6.0, |l| l.h).max(1.0) * map.zoom) as f32;
                let fill = s.color.with_alpha(if smart { 0.45 } else { 0.35 });
                let border = Stroke::new(1.0_f32, Color32::from(s.color.with_alpha(if smart { 0.8 } else { 0.7 })));
                let width = if smart { (height * 0.55).min(14.0) } else { height };
                let r = egui::Rect::from_center_size(at, vec2(width, height));
                painter.rect(r, width / 2.0, fill, border, StrokeKind::Middle);
            }
            _ => {}
        }
    }

    fn paint_text_selection(&self, painter: &Painter, map: Mapping) {
        let Some(edit) = &self.text_edit else { return };
        let layout = edit.layout(self.settings.text_font_size, self.settings.color);
        let origin = edit.frame.min() + pt(INSET, INSET);
        for r in layout.range_boxes(edit.selection_units()) {
            // A selected line break is a narrow box.
            let r = Rect { w: r.w.max(4.0), ..r }.offset(origin);
            painter.rect_filled(map.rect_to_screen(r), 0.0, self.config.theme.accent.with_alpha(0.45));
        }
    }

    fn paint_caret(&mut self, ui: &Ui, map: Mapping, time: f64) {
        let Some(edit) = &mut self.text_edit else { return };
        let (font_size, color) = (self.settings.text_font_size, self.settings.color);
        let layout = edit.layout(font_size, color);
        edit.fit(&layout, font_size);
        let painter = ui.painter();
        let frame = map.rect_to_screen(edit.frame);
        let accent = Stroke::new(1.0_f32, Color32::from(self.config.theme.accent.with_alpha(0.8)));
        painter.rect_stroke(frame.expand(1.0), 2.0, accent, StrokeKind::Outside);

        let origin = edit.frame.min() + pt(INSET, INSET);
        for r in layout.range_boxes(edit.preedit_units()) {
            let r = map.rect_to_screen(r.offset(origin));
            painter.hline(r.x_range(), r.bottom(), Stroke::new(1.0_f32, Color32::from(color)));
        }
        let (top, height) = edit.caret(&layout);
        let top = origin + top;
        let caret = egui::Rect::from_min_max(map.to_screen(top), map.to_screen(top + pt(0.0, height)));
        // Solid while typing, then blinking.
        const HALF: f64 = 0.53;
        let phase = (time - self.input.caret_moved).max(0.0) / HALF;
        if (phase as u64).is_multiple_of(2) {
            let x = caret.center().x.max(frame.left() + 1.0);
            painter.vline(
                x,
                caret.y_range(),
                Stroke::new(3.0_f32, Color32::from(color.contrast(0.5).with_alpha(0.35))),
            );
            painter.vline(x, caret.y_range(), Stroke::new(1.5_f32, Color32::from(color.with_alpha(1.0))));
        }
        ui.ctx().request_repaint_after_secs(((1.0 - phase.fract()) * HALF) as f32 + 0.01);
        ui.ctx().output_mut(|o| o.ime = Some(egui::output::IMEOutput { rect: frame, cursor_rect: caret }));
    }

    /// The pixels around the eyedropper, enlarged, with the color's code.
    fn paint_magnifier(painter: &Painter, at: Pos2, image: &RgbaImage, x: u32, y: u32) {
        const RADIUS: i64 = 5;
        const CELL: f32 = 8.0;
        let size = (2 * RADIUS + 1) as f32 * CELL;
        let bounds = painter.clip_rect();
        let mut min = at + vec2(18.0, 18.0);
        if min.x + size > bounds.right() {
            min.x = at.x - size - 18.0;
        }
        if min.y + size + 24.0 > bounds.bottom() {
            min.y = at.y - size - 36.0;
        }
        let border = Stroke::new(1.0_f32, Color32::from_white_alpha(217));
        let frame = egui::Rect::from_min_size(min, vec2(size, size + 20.0));
        painter.rect(frame, 4.0, Color32::from_black_alpha(215), border, StrokeKind::Outside);
        let (w, h) = (i64::from(image.width()), i64::from(image.height()));
        for row in -RADIUS..=RADIUS {
            for column in -RADIUS..=RADIUS {
                let color = sample_pixel(
                    image,
                    (x as i64 + column).clamp(0, w - 1) as u32,
                    (y as i64 + row).clamp(0, h - 1) as u32,
                );
                let cell = min + vec2((column + RADIUS) as f32, (row + RADIUS) as f32) * CELL;
                painter.rect_filled(egui::Rect::from_min_size(cell, Vec2::splat(CELL)), 0.0, color);
            }
        }
        let middle = egui::Rect::from_min_size(min + Vec2::splat(RADIUS as f32 * CELL), Vec2::splat(CELL));
        painter.rect_stroke(middle, 0.0, border, StrokeKind::Outside);
        let caption = pos2(frame.center().x, frame.bottom() - 10.0);
        let hex = sample_pixel(image, x, y).hex();
        painter.text(caption, egui::Align2::CENTER_CENTER, hex, FontId::monospace(11.0), Color32::WHITE);
    }

    fn paint_toast(&mut self, painter: &Painter, map: Mapping, time: f64) {
        let Some((text, until)) = &self.input.toast else { return };
        if time >= *until {
            self.input.toast = None;
            return;
        }
        let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(13.0), Color32::WHITE);
        let area = map.rect.intersect(painter.clip_rect());
        let center = pos2(area.center().x, area.top() + 32.0);
        let r = egui::Rect::from_center_size(center, galley.size() + vec2(24.0, 12.0));
        painter.rect_filled(r, 8.0, Color32::from_black_alpha(190));
        painter.galley(r.min + vec2(12.0, 6.0), galley, Color32::WHITE);
        painter.ctx().request_repaint_after_secs((until - time) as f32);
    }
}

fn sample_pixel(image: &RgbaImage, x: u32, y: u32) -> Color {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    Color::rgb(r, g, b)
}

fn external_pixel(image: &RgbaImage, screen: egui::Rect, at: Pos2) -> Option<(u32, u32)> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 || !screen.is_positive() || !screen.contains(at) {
        return None;
    }
    let uv = (at - screen.min) / screen.size();
    Some((((uv.x * w as f32) as u32).min(w - 1), ((uv.y * h as f32) as u32).min(h - 1)))
}

fn paired_clipboard_key(event: &Event, events: &[Event]) -> bool {
    let Event::Key { key, modifiers, pressed: true, .. } = event else { return false };
    modifiers.command_only()
        && match key {
            Key::C => events.iter().any(|e| matches!(e, Event::Copy)),
            Key::X => events.iter().any(|e| matches!(e, Event::Cut)),
            Key::V => events.iter().any(|e| matches!(e, Event::Paste(_))),
            _ => false,
        }
}

fn nearest(lines: &[f64], point: f64, reach: f64) -> Option<f64> {
    // A tie goes to the last guide, in drawing order.
    lines
        .iter()
        .rev()
        .copied()
        .filter(|l| (l - point).abs() <= reach)
        .min_by(|a, b| (a - point).abs().total_cmp(&(b - point).abs()))
}

fn stamp_rect(stamp: &Picture, center: Pt, size: f64) -> Rect {
    let aspect = stamp.width() as f64 / stamp.height().max(1) as f64;
    let (w, h) = if aspect >= 1.0 { (size, size / aspect) } else { (size * aspect, size) };
    Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h)
}

/// Changes a text box's width without moving its text: from the left, the middle or the right.
pub(crate) fn widened(r: Rect, width: f64, align: TextAlign) -> Rect {
    let shift = match align {
        TextAlign::Center => (r.w - width) / 2.0,
        TextAlign::Right => r.w - width,
        _ => 0.0,
    };
    Rect { x: r.x + shift, w: width, ..r }
}
