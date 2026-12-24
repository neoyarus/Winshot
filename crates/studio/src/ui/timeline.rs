//! The timeline: the clip with its trim handles, and a lane for each kind of edit.
//! Time runs in recording seconds, so a cut keeps its place instead of shifting everything after it.

use super::icons::{self, Icon, hatch};
use super::style::*;
use crate::document::{Document, Edge, Selection};
use egui::{
    Align2, Color32, CursorIcon, Event, MouseWheelUnit, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2,
};
use winshot_resources::tr;

const LEADING: f32 = 14.0;
const TRAILING: f32 = 24.0;
const RULER: f32 = 26.0;
const CLIP: f32 = 58.0;
const LANE_HEIGHT: f32 = 30.0;
const GAP: f32 = 6.0;
const GUTTER: f32 = 38.0;
const MAX_SCALE: f32 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Clip,
    Zoom,
    Edits,
    Overlays,
    Captions,
}

struct Item {
    selection: Selection,
    lane: Lane,
    row: usize,
    start: f64,
    end: f64,
    title: String,
    detail: &'static str,
    color: Color32,
    icon: Option<Icon>,
}

impl Item {
    /// A freeze is a moment in the recording, so it has a place but no length.
    fn is_point(&self) -> bool {
        matches!(self.selection, Selection::Freeze(_))
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Scrub,
    TrimStart,
    TrimEnd,
    Item {
        selection: Selection,
        edge: Edge,
        grab: f64,
    },
}

/// What the user asked for. The editor carries it out, since most of it involves the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    ScrubStart,
    ScrubEnd,
    Seek(f64),
    Add(Lane, f64),
    AddBlur(f64),
    AddSpeed(f64),
    AddFreeze(f64),
    EditText,
}

#[derive(Default)]
pub struct Timeline {
    /// Points per second. Zero fits the whole recording.
    scale: f32,
    scroll: Vec2,
    drag: Option<Drag>,
    menu: Option<(Option<Selection>, f64)>,
    pub thumbnails: Vec<Option<TextureHandle>>,
    pub waveform: Vec<f32>,
}

pub fn speed_label(factor: f64) -> String {
    format!("{}×", (factor * 100.0).round() / 100.0)
}

/// Where everything is this frame.
struct View {
    area: Rect,
    scale: f32,
    scroll: Vec2,
    rows: usize,
}

impl View {
    fn x(&self, time: f64) -> f32 {
        self.area.left() + LEADING + time as f32 * self.scale - self.scroll.x
    }

    fn time(&self, x: f32) -> f64 {
        ((x - self.area.left() - LEADING + self.scroll.x) / self.scale) as f64
    }

    fn lane(&self, lane: Lane, row: usize) -> Rect {
        let clip = RULER + 6.0;
        let zoom = clip + CLIP + GAP;
        let step = LANE_HEIGHT + GAP;
        let (top, height) = match lane {
            Lane::Clip => (clip, CLIP),
            Lane::Zoom => (zoom, LANE_HEIGHT),
            Lane::Edits => (zoom + step, LANE_HEIGHT),
            Lane::Overlays => (zoom + step * (2 + row) as f32, LANE_HEIGHT),
            Lane::Captions => (zoom + step * (2 + self.rows) as f32, LANE_HEIGHT),
        };
        let top = self.area.top() + top - self.scroll.y;
        Rect::from_min_size(pos2(self.area.left(), top), vec2(self.area.width(), height))
    }

    fn item(&self, item: &Item) -> Rect {
        let lane = self.lane(item.lane, item.row);
        let (left, right) = (self.x(item.start), self.x(item.end));
        let width = (right - left).max(if item.is_point() { 22.0 } else { 6.0 });
        Rect::from_min_size(
            pos2(left, lane.top() + 2.0),
            vec2(width, lane.height() - 4.0),
        )
    }

    fn range(&self, start: f64, end: f64, lane: Rect) -> Rect {
        let left = self.x(start);
        Rect::from_x_y_ranges(left..=self.x(end).max(left + 1.0), lane.y_range())
    }
}

/// Lays overlapping titles and blurs out in as few rows as they fit.
fn items(document: &Document) -> (Vec<Item>, usize) {
    let p = &document.project;
    let mut items = vec![];
    let mut add = |selection, lane, start, end, title, detail, color, icon| {
        items.push(Item {
            selection,
            lane,
            row: 0,
            start,
            end,
            title,
            detail,
            color,
            icon,
        });
    };
    for z in &p.zooms {
        let detail = if z.is_automatic {
            "Auto"
        } else if z.follows_cursor {
            "Follow"
        } else {
            "Fixed"
        };
        let title = format!("{:.1}×", z.zoom_level);
        add(
            Selection::Zoom(z.id),
            Lane::Zoom,
            z.start_time,
            z.end_time,
            title,
            detail,
            ZOOM,
            Some(Icon::ZoomIn),
        );
    }
    for c in &p.cuts {
        add(
            Selection::Cut(c.id),
            Lane::Edits,
            c.start_time,
            c.end_time,
            tr("Cut"),
            "",
            CUT,
            Some(Icon::Scissors),
        );
    }
    for s in &p.speeds {
        let title = speed_label(s.speed_factor);
        add(
            Selection::Speed(s.id),
            Lane::Edits,
            s.start_time,
            s.end_time,
            title,
            "",
            SPEED,
            Some(Icon::Gauge),
        );
    }
    for f in &p.freezes {
        let (title, end) = (
            format!("{:.1}s", f.hold_duration),
            f.at_time + f.hold_duration,
        );
        add(
            Selection::Freeze(f.id),
            Lane::Edits,
            f.at_time,
            end,
            title,
            "",
            FREEZE,
            Some(Icon::Snowflake),
        );
    }
    for t in &p.texts {
        let title = if t.text.trim().is_empty() {
            tr("Text")
        } else {
            t.text.replace('\n', " ")
        };
        add(
            Selection::Text(t.id),
            Lane::Overlays,
            t.start_time,
            t.end_time,
            title,
            "",
            TITLE,
            Some(Icon::Letters),
        );
    }
    for c in &p.censors {
        let title = tr(c.style.label());
        add(
            Selection::Censor(c.id),
            Lane::Overlays,
            c.start_time,
            c.end_time,
            title,
            "",
            CENSOR,
            Some(Icon::Hidden),
        );
    }
    for c in &p.captions {
        let title = c.text.replace('\n', " ");
        add(
            Selection::Caption(c.id),
            Lane::Captions,
            c.start_time,
            c.end_time,
            title,
            "",
            CAPTION,
            None,
        );
    }
    let mut overlays: Vec<&mut Item> = items
        .iter_mut()
        .filter(|i| i.lane == Lane::Overlays)
        .collect();
    overlays.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut ends: Vec<f64> = vec![];
    for item in overlays {
        item.row = ends
            .iter()
            .position(|end| *end <= item.start + 1e-4)
            .unwrap_or(ends.len());
        if item.row == ends.len() {
            ends.push(item.end);
        } else {
            ends[item.row] = item.end;
        }
    }
    (items, ends.len().max(1))
}

fn hit_edge(rect: Rect, point: bool, at: Pos2) -> Option<Edge> {
    if !rect.expand2(vec2(4.0, 0.0)).contains(at) {
        return None;
    }
    // A narrow item stays movable: its edges never take more than a third of it each.
    let reach = 6f32.min((rect.width() / 3.0).max(2.0));
    if point {
        Some(Edge::Body)
    } else if at.x - rect.left() <= reach {
        Some(Edge::Start)
    } else if rect.right() - at.x <= reach {
        Some(Edge::End)
    } else {
        Some(Edge::Body)
    }
}

/// The nearest candidate within a few pixels, or the time itself.
fn snap(time: f64, scale: f32, candidates: &[f64]) -> f64 {
    let reach = 7.0 / scale as f64;
    let nearest = candidates
        .iter()
        .copied()
        .min_by(|a, b| (a - time).abs().total_cmp(&(b - time).abs()));
    nearest.filter(|c| (c - time).abs() < reach).unwrap_or(time)
}

impl Timeline {
    /// The height at which every lane is visible.
    pub fn height(document: &Document) -> f32 {
        let captions = usize::from(!document.project.captions.is_empty());
        let lanes = 2 + items(document).1 + captions;
        RULER + 6.0 + CLIP + GAP + (LANE_HEIGHT + GAP) * lanes as f32 + 8.0
    }

    pub fn fit(&mut self) {
        (self.scale, self.scroll) = (0.0, Vec2::ZERO);
    }

    fn zoom_around(&mut self, factor: f32, anchor: f32, view: &View, fit: f32) {
        let time = view.time(anchor);
        let next = (view.scale * factor).clamp(fit, MAX_SCALE.max(fit));
        self.scale = if next <= fit * 1.001 { 0.0 } else { next };
        self.scroll.x = LEADING + time as f32 * next - (anchor - view.area.left());
    }

    /// `zoom` is a request from the zoom buttons, centred on the playhead.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        document: &mut Document,
        playhead: f64,
        playing: bool,
        zoom: Option<f32>,
    ) -> Vec<Request> {
        let duration = document.duration();
        let (items, rows) = items(document);
        let lanes = Rect::from_min_max(area.min + vec2(GUTTER, 0.0), area.max);
        let fit = ((lanes.width() - LEADING - TRAILING) / duration as f32).max(0.01);
        let scale = if self.scale > 0.0 {
            self.scale.max(fit)
        } else {
            fit
        };
        let mut view = View {
            area: lanes,
            scale,
            scroll: self.scroll,
            rows,
        };
        let response = ui.interact(lanes, ui.id().with("timeline"), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Other, true, tr("Timeline"))
        });

        if let Some(factor) = zoom {
            self.zoom_around(
                factor,
                view.x(playhead).clamp(lanes.left(), lanes.right()),
                &view,
                fit,
            );
        }
        if response.hovered() {
            // Interpret the wheel before egui turns Alt into vertical scrolling.
            let (wheel, factor) = ui.input(|input| {
                let mut scroll = Vec2::ZERO;
                let mut zoom = 1.0;
                for event in &input.events {
                    match event {
                        Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                        } => {
                            let points = *delta
                                * match unit {
                                    MouseWheelUnit::Point => 1.0,
                                    MouseWheelUnit::Line => 40.0,
                                    MouseWheelUnit::Page => lanes.height(),
                                };
                            if modifiers.alt || modifiers.ctrl || modifiers.command {
                                zoom *= 1.1_f32.powf((points.x + points.y) / 40.0);
                            } else if modifiers.shift {
                                scroll.x += points.x + points.y;
                            } else {
                                scroll += points;
                            }
                        }
                        Event::Zoom(factor) => zoom *= factor,
                        _ => {}
                    }
                }
                (
                    scroll,
                    zoom * input.multi_touch().map_or(1.0, |touch| touch.zoom_delta),
                )
            });
            if factor != 1.0 {
                let anchor = response.hover_pos().map_or(lanes.center().x, |p| p.x);
                self.zoom_around(factor, anchor, &view, fit);
            }
            self.scroll -= wheel;
        }
        let height = Self::height(document);
        view.scale = if self.scale > 0.0 {
            self.scale.max(fit)
        } else {
            fit
        };
        let width = LEADING + duration as f32 * view.scale + TRAILING;
        // Follows the playhead a screenful at a time while playing.
        if playing && self.scale > 0.0 {
            let x = LEADING + playhead as f32 * view.scale - self.scroll.x;
            if x > lanes.width() - 40.0 || x < 0.0 {
                self.scroll.x = LEADING + playhead as f32 * view.scale - 60.0;
            }
        }
        self.scroll.x = self.scroll.x.clamp(0.0, (width - lanes.width()).max(0.0));
        self.scroll.y = self.scroll.y.clamp(0.0, (height - lanes.height()).max(0.0));
        view.scroll = self.scroll;

        let requests = self.interact(ui, &response, document, &items, &view, playhead);
        // Dragged items have moved since the list was made.
        let (items, _) = self::items(document);
        self.paint(
            ui,
            area,
            document,
            &items,
            &view,
            playhead,
            response.hover_pos(),
        );
        requests
    }

    fn hit(
        &self,
        document: &Document,
        items: &[Item],
        view: &View,
        at: Pos2,
    ) -> Option<(Selection, Edge, f64)> {
        let test = |item: &Item| {
            Some((
                item.selection,
                hit_edge(view.item(item), item.is_point(), at)?,
                item.start,
            ))
        };
        // The selected item wins where two touch, so its edges can always be grabbed.
        let selected = items
            .iter()
            .find(|i| Some(i.selection) == document.selection)
            .and_then(test);
        selected.or_else(|| items.iter().find_map(test))
    }

    fn interact(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        document: &mut Document,
        items: &[Item],
        view: &View,
        playhead: f64,
    ) -> Vec<Request> {
        let duration = document.duration();
        let mut requests = vec![];
        let clamp = |t: f64| t.clamp(0.0, duration);
        let clip = view.lane(Lane::Clip, 0).expand2(vec2(0.0, 4.0));
        let (trim_start, trim_end) = (
            view.x(document.project.trim_start),
            view.x(document.project.trim_end),
        );
        let trim_hit = |at: Pos2| {
            let (a, b) = ((at.x - trim_start).abs(), (at.x - trim_end).abs());
            (clip.contains(at) && a.min(b) < 10.0).then_some(if b <= a {
                Drag::TrimEnd
            } else {
                Drag::TrimStart
            })
        };

        if let Some(at) = response.hover_pos().filter(|_| self.drag.is_none()) {
            let icon = match self.hit(document, items, view, at) {
                _ if trim_hit(at).is_some() => CursorIcon::ResizeHorizontal,
                Some((_, Edge::Body, _)) => CursorIcon::PointingHand,
                Some(_) => CursorIcon::ResizeHorizontal,
                None => CursorIcon::Default,
            };
            ui.ctx().set_cursor_icon(icon);
        }

        let (pressed, down, pointer) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
            )
        });
        if let Some(at) = pointer {
            if response.double_clicked() {
                let time = clamp(view.time(at.x));
                match self.hit(document, items, view, at) {
                    Some((Selection::Text(_), ..)) => requests.push(Request::EditText),
                    Some(_) => {}
                    None => {
                        let lanes = [Lane::Zoom, Lane::Edits, Lane::Overlays, Lane::Captions];
                        let bottom = |lane| {
                            if lane == Lane::Overlays {
                                view.rows - 1
                            } else {
                                0
                            }
                        };
                        let lane = lanes.into_iter().find(|&lane| {
                            let all = view.lane(lane, 0).union(view.lane(lane, bottom(lane)));
                            all.contains(at)
                                && (lane != Lane::Captions || !document.project.captions.is_empty())
                        });
                        requests.extend(lane.map(|lane| Request::Add(lane, time)));
                    }
                }
                self.drag = None;
            } else if pressed && response.is_pointer_button_down_on() {
                release_focus(ui);
                self.drag = Some(if let Some(trim) = trim_hit(at) {
                    trim
                } else if let Some((selection, edge, start)) = self.hit(document, items, view, at) {
                    document.selection = Some(selection);
                    Drag::Item {
                        selection,
                        edge,
                        grab: view.time(at.x) - start,
                    }
                } else {
                    document.selection = None;
                    requests.push(Request::ScrubStart);
                    Drag::Scrub
                });
            }
        }

        if let (Some(drag), Some(at)) = (self.drag, pointer) {
            if down {
                let moved = pressed
                    || ui.input(|i| i.pointer.delta() != Vec2::ZERO)
                    || self.autoscroll(ui, view, at);
                if moved {
                    self.drag_to(
                        drag,
                        clamp(view.time(at.x)),
                        view.time(at.x),
                        document,
                        items,
                        view,
                        playhead,
                        &mut requests,
                    );
                }
                if !matches!(drag, Drag::Scrub) {
                    ui.ctx().set_cursor_icon(match drag {
                        Drag::Item {
                            edge: Edge::Body, ..
                        } => CursorIcon::Grabbing,
                        _ => CursorIcon::ResizeHorizontal,
                    });
                }
            } else {
                self.drag = None;
                if matches!(drag, Drag::Scrub) {
                    requests.push(Request::ScrubEnd);
                }
            }
        }

        if response.secondary_clicked()
            && let Some(at) = pointer
        {
            let hit = self.hit(document, items, view, at).map(|h| h.0);
            if hit.is_some() {
                document.selection = hit;
            }
            self.menu = Some((hit, clamp(view.time(at.x))));
        }
        if let Some((hit, time)) = self.menu {
            response.context_menu(|ui| {
                apply(ui);
                ui.set_min_width(150.0);
                match hit {
                    Some(selection) => item_menu(ui, document, selection, &mut requests),
                    None => add_menu(ui, time, &mut requests),
                }
            });
        }
        requests
    }

    /// Scrolls while something is dragged past the edge of the view.
    fn autoscroll(&mut self, ui: &Ui, view: &View, at: Pos2) -> bool {
        let area = view.area;
        let past = if at.x < area.left() + 12.0 {
            (at.x - area.left() - 12.0).max(-32.0)
        } else if at.x > area.right() - 12.0 {
            (at.x - area.right() + 12.0).min(32.0)
        } else {
            return false;
        };
        if self.scale <= 0.0 {
            return false;
        }
        self.scroll.x += past;
        ui.ctx().request_repaint();
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn drag_to(
        &mut self,
        drag: Drag,
        time: f64,
        unclamped: f64,
        document: &mut Document,
        items: &[Item],
        view: &View,
        playhead: f64,
        requests: &mut Vec<Request>,
    ) {
        let duration = document.duration();
        let p = &document.project;
        let excluded = if let Drag::Item { selection, .. } = drag {
            Some(selection)
        } else {
            None
        };
        let mut candidates = vec![playhead, 0.0, duration];
        if !matches!(drag, Drag::TrimStart) {
            candidates.push(p.trim_start);
        }
        if !matches!(drag, Drag::TrimEnd) {
            candidates.push(p.trim_end);
        }
        candidates.extend(
            items
                .iter()
                .filter(|i| Some(i.selection) != excluded)
                .flat_map(|i| [i.start, i.end]),
        );
        // The playhead follows a trim handle, so snapping to it would hold the handle in place.
        if matches!(drag, Drag::TrimStart | Drag::TrimEnd) {
            candidates.remove(0);
        }
        let snap = |t: f64| snap(t, view.scale, &candidates);
        match drag {
            Drag::Scrub => requests.push(Request::Seek(time)),
            Drag::TrimStart => {
                document.set_trim(Some(snap(time)), None);
                requests.push(Request::Seek(document.project.trim_start));
            }
            Drag::TrimEnd => {
                document.set_trim(None, Some(snap(time)));
                requests.push(Request::Seek(document.project.trim_end));
            }
            Drag::Item {
                selection,
                edge,
                grab,
            } => {
                let Some((start, end)) = document.range(selection) else {
                    return;
                };
                let (start, end) = match edge {
                    Edge::Start => (snap(time).min(end - 0.1), end),
                    Edge::End => (start, snap(time).max(start + 0.1)),
                    Edge::Body => {
                        let length = end - start;
                        let wanted = unclamped - grab;
                        let (by_start, by_end) = (snap(wanted), snap(wanted + length) - length);
                        let closer = |a: f64, b: f64| {
                            if a != wanted
                                && ((a - wanted).abs() <= (b - wanted).abs() || b == wanted)
                            {
                                a
                            } else {
                                b
                            }
                        };
                        let room = if matches!(selection, Selection::Freeze(_)) {
                            0.01
                        } else {
                            length
                        };
                        let start = closer(by_start, by_end).clamp(0.0, (duration - room).max(0.0));
                        (start, start + length)
                    }
                };
                document.set_range(selection, start, end, edge);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &Ui,
        area: Rect,
        document: &Document,
        items: &[Item],
        view: &View,
        playhead: f64,
        hover: Option<Pos2>,
    ) {
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0, PANEL);
        let project = &document.project;
        let duration = document.duration();

        let mut gutter = vec![
            (Lane::Clip, Icon::Film, "Clip"),
            (Lane::Zoom, Icon::ZoomIn, "Zoom"),
            (Lane::Edits, Icon::Scissors, "Edits"),
            (Lane::Overlays, Icon::Letters, "Overlays"),
        ];
        if !project.captions.is_empty() {
            gutter.push((Lane::Captions, Icon::Bubble, "Captions"));
        }
        let below_ruler = Rect::from_min_max(area.min + vec2(0.0, RULER), area.max);
        for &(lane, icon, label) in &gutter {
            let at = pos2(
                area.left() + GUTTER / 2.0,
                view.lane(lane, 0).top() + LANE_HEIGHT / 2.0,
            );
            let hit = Rect::from_center_size(at, vec2(GUTTER, LANE_HEIGHT)).intersect(below_ruler);
            if hit.is_positive() {
                let response = ui.interact(hit, ui.id().with(("lane", label)), Sense::hover());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tr(label))
                });
                response.on_hover_text(tr(label));
            }
            icons::draw(
                &painter.with_clip_rect(below_ruler),
                icon,
                Rect::from_center_size(at, Vec2::splat(14.0)),
                TERTIARY,
            );
        }

        let painter = painter.with_clip_rect(view.area);
        self.paint_ruler(&painter, view, duration);
        let lanes = painter.with_clip_rect(below_ruler.intersect(view.area));
        for &(lane, _, _) in &gutter[1..] {
            let rows = if lane == Lane::Overlays { view.rows } else { 1 };
            let all = view.lane(lane, 0).union(view.lane(lane, rows - 1));
            lanes.rect_filled(view.range(0.0, duration, all), 7, LANE);
        }
        self.paint_clip(&lanes, view, document);
        for item in items {
            let rect = view.item(item);
            if rect.intersects(view.area) {
                paint_item(
                    &lanes,
                    item,
                    rect,
                    document.selection == Some(item.selection),
                    view.area.left(),
                );
            }
        }
        let pointer = document.source.telemetry.has_pointer();
        let hints = [
            (
                Lane::Zoom,
                if pointer {
                    "Double-click to add a zoom, or use Auto Zoom"
                } else {
                    "Double-click to add a zoom"
                },
            ),
            (Lane::Edits, "Cuts, speed and freeze frames"),
            (Lane::Overlays, "Text and blur"),
        ];
        for (lane, hint) in hints {
            if !items.iter().any(|i| i.lane == lane) {
                let bounds = view
                    .range(0.0, duration, view.lane(lane, 0))
                    .intersect(view.area);
                let room = bounds.width() - 22.;
                if room > 12. {
                    let text = line(&lanes, &tr(hint), font(11.), TERTIARY, room);
                    lanes.galley(
                        bounds.left_center() + vec2(11., -text.size().y / 2.),
                        text,
                        TERTIARY,
                    );
                }
            }
        }

        if let Some(at) = hover.filter(|_| self.drag.is_none())
            && (view.x(0.0)..=view.x(duration)).contains(&at.x)
        {
            painter.vline(
                at.x.round(),
                area.y_range(),
                Stroke::new(1.0_f32, Color32::from_white_alpha(60)),
            );
        }
        let x = view.x(playhead);
        let top = area.top();
        painter.vline(
            x,
            top + 12.0..=area.bottom(),
            Stroke::new(2.0_f32, Color32::WHITE),
        );
        let knob = [
            (-6.5, 4.0),
            (6.5, 4.0),
            (6.5, 12.0),
            (0.0, 18.5),
            (-6.5, 12.0),
        ];
        let knob = knob.map(|(dx, y)| pos2(x + dx, top + y)).to_vec();
        painter.add(Shape::convex_polygon(knob, Color32::WHITE, Stroke::NONE));

        let content = LEADING + duration as f32 * view.scale + TRAILING;
        if content > view.area.width() + 1.0 {
            let part = view.area.width() / content;
            let left = view.area.left() + view.scroll.x / content * view.area.width();
            let bar = Rect::from_min_size(
                pos2(left, area.bottom() - 5.0),
                vec2(part * view.area.width(), 3.0),
            );
            painter.rect_filled(bar, 1, Color32::from_white_alpha(50));
        }
    }

    fn paint_ruler(&self, painter: &egui::Painter, view: &View, duration: f64) {
        const STEPS: [f64; 15] = [
            0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0,
            3600.0,
        ];
        let step = STEPS
            .into_iter()
            .find(|s| *s as f32 * view.scale >= 80.0)
            .unwrap_or(3600.0);
        let minor = step / 5.0;
        let bottom = view.area.top() + RULER;
        let first = (view.time(view.area.left() - 90.0) / minor)
            .floor()
            .max(0.0) as i64;
        let last = (duration.min(view.time(view.area.right())) / minor + 1e-6) as i64;
        for i in first..=last {
            let time = i as f64 * minor;
            let x = view.x(time).round() + 0.5;
            let major = i % 5 == 0;
            let tick = if major { 8.0 } else { 4.0 };
            painter.vline(
                x,
                bottom - tick..=bottom,
                Stroke::new(1.0_f32, Color32::from_white_alpha(46)),
            );
            if major {
                painter.text(
                    pos2(x + 4.0, view.area.top() + 4.0),
                    Align2::LEFT_TOP,
                    ruler_label(time, step),
                    mono(10.0),
                    TERTIARY,
                );
            }
        }
    }

    fn paint_clip(&self, painter: &egui::Painter, view: &View, document: &Document) {
        let project = &document.project;
        let duration = document.duration();
        let lane = view.lane(Lane::Clip, 0);
        let clip = view.range(0.0, duration, lane);
        let visible = clip.intersect(view.area);
        painter.rect_filled(clip, 8, Color32::from_gray(41));
        let inside = painter.with_clip_rect(clip.intersect(painter.clip_rect()));
        let (w, h) = document.source.media.size();
        let width = (CLIP * (w / h) as f32).max(20.0);
        if !self.thumbnails.is_empty() {
            let mut x = clip.left() + ((visible.left() - clip.left()) / width).floor() * width;
            while x < visible.right() {
                let middle = view.time(x + width / 2.0).clamp(0.0, duration);
                let index = ((middle / duration * self.thumbnails.len() as f64) as usize)
                    .min(self.thumbnails.len() - 1);
                // Pictures arrive one by one, so show the nearest earlier one meanwhile.
                if let Some(texture) = self.thumbnails[..=index].iter().rev().flatten().next() {
                    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                    inside.image(
                        texture.id(),
                        Rect::from_min_size(pos2(x, clip.top()), vec2(width, CLIP)),
                        uv,
                        Color32::from_gray(210),
                    );
                }
                x += width;
            }
        }
        if !self.waveform.is_empty() && !project.muted {
            let base = clip.bottom() - 3.0;
            let mut x = visible.left();
            while x < visible.right() {
                let bucket =
                    (view.time(x) / duration * self.waveform.len() as f64).max(0.0) as usize;
                let peak = self.waveform[bucket.min(self.waveform.len() - 1)];
                inside.vline(
                    x + 1.0,
                    base - peak * 18.0..=base,
                    Stroke::new(2.0_f32, Color32::from_white_alpha(92)),
                );
                x += 2.0;
            }
        }
        for speed in &project.speeds {
            inside.rect_filled(
                view.range(speed.start_time, speed.end_time, lane),
                0,
                SPEED.gamma_multiply(0.24),
            );
        }
        for cut in &project.cuts {
            let rect = view.range(cut.start_time, cut.end_time, lane);
            inside.rect_filled(rect, 0, Color32::from_black_alpha(158));
            hatch(
                &inside.with_clip_rect(rect.intersect(inside.clip_rect())),
                rect,
                CUT.gamma_multiply(0.6),
            );
        }
        let (start, end) = (view.x(project.trim_start), view.x(project.trim_end));
        let shade = Color32::from_black_alpha(163);
        for outside in [clip.left()..=start, end..=clip.right()] {
            if outside.end() > outside.start() {
                inside.rect_filled(Rect::from_x_y_ranges(outside, clip.y_range()), 0, shade);
            }
        }
        let trim = Rect::from_x_y_ranges(start..=end, clip.y_range());
        painter.rect_stroke(trim, 8, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
        for (x, left) in [(start, true), (end - 10.0, false)] {
            let handle = Rect::from_min_size(pos2(x, clip.top()), vec2(10.0, CLIP));
            let radius = if left {
                egui::CornerRadius {
                    nw: 8,
                    sw: 8,
                    ..Default::default()
                }
            } else {
                egui::CornerRadius {
                    ne: 8,
                    se: 8,
                    ..Default::default()
                }
            };
            painter.rect_filled(handle, radius, ACCENT);
            painter.rect_filled(
                Rect::from_center_size(handle.center(), vec2(2.0, 16.0)),
                1,
                Color32::from_white_alpha(217),
            );
        }
    }
}

fn paint_item(painter: &egui::Painter, item: &Item, rect: Rect, selected: bool, view_left: f32) {
    painter.rect_filled(
        rect,
        6,
        item.color
            .gamma_multiply(if selected { 0.92 } else { 0.36 }),
    );
    if matches!(item.selection, Selection::Cut(_)) {
        hatch(painter, rect.shrink(2.0), Color32::from_white_alpha(46));
    }
    let stroke = if selected {
        Stroke::new(1.5_f32, Color32::from_white_alpha(230))
    } else {
        Stroke::new(1.0_f32, item.color.gamma_multiply(0.85))
    };
    painter.rect_stroke(rect, 6, stroke, StrokeKind::Inside);
    let color = Color32::from_white_alpha(if selected { 255 } else { 230 });
    // The label stays readable while the start of a long item is scrolled away.
    let mut x = rect.left().max(view_left.min(rect.right() - 60.0)) + 8.0;
    if let Some(icon) = item.icon.filter(|_| rect.width() > 30.0) {
        icons::draw(
            painter,
            icon,
            Rect::from_center_size(pos2(x + 6.0, rect.center().y), Vec2::splat(12.0)),
            color,
        );
        x += 17.0;
    }
    let room = rect.right() - x - 7.0;
    if room > 12.0 {
        let mut job = egui::text::LayoutJob::single_section(
            item.title.clone(),
            egui::TextFormat::simple(font(11.5), color),
        );
        if !item.detail.is_empty() {
            job.append(
                &tr(item.detail),
                7.0,
                egui::TextFormat::simple(font(10.5), color.gamma_multiply(0.72)),
            );
        }
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        painter.galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
    }
    if selected && !item.is_point() {
        for x in [rect.left() + 4.0, rect.right() - 4.0] {
            painter.rect_filled(
                Rect::from_center_size(pos2(x, rect.center().y), vec2(2.0, 12.0)),
                1,
                Color32::WHITE,
            );
        }
    }
}

fn ruler_label(time: f64, step: f64) -> String {
    let total = (time + 0.0005) as u64;
    let (minutes, seconds) = (total / 60, total % 60);
    if step < 1.0 {
        let digits = if step == 0.25 { 2 } else { 1 };
        let fraction = format!("{:.digits$}", time - total as f64);
        return format!("{minutes}:{seconds:02}{}", fraction.trim_start_matches('0'));
    }
    if minutes >= 60 {
        format!("{}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn add_menu(ui: &mut Ui, time: f64, requests: &mut Vec<Request>) {
    let entries = [
        ("Add Zoom Here", Request::Add(Lane::Zoom, time)),
        ("Add Cut Here", Request::Add(Lane::Edits, time)),
        ("Add Speed", Request::AddSpeed(time)),
        ("Add Freeze", Request::AddFreeze(time)),
        ("Add Text Here", Request::Add(Lane::Overlays, time)),
        ("Add Censor", Request::AddBlur(time)),
        ("Caption", Request::Add(Lane::Captions, time)),
    ];
    for (label, request) in entries {
        if ui.button(tr(label)).clicked() {
            requests.push(request);
        }
    }
}

fn item_menu(
    ui: &mut Ui,
    document: &mut Document,
    selection: Selection,
    requests: &mut Vec<Request>,
) {
    let pointer = document.source.telemetry.has_pointer();
    let p = &mut document.project;
    match selection {
        Selection::Zoom(id) => {
            if let Some(zoom) = p.zooms.iter_mut().find(|z| z.id == id) {
                for level in [1.25, 1.5, 1.8, 2.2, 3.0] {
                    ui.selectable_value(&mut zoom.zoom_level, level, speed_label(level));
                }
                if pointer
                    && ui
                        .button(tr(if zoom.follows_cursor {
                            "Hold Focus"
                        } else {
                            "Follow Pointer"
                        }))
                        .clicked()
                {
                    zoom.follows_cursor = !zoom.follows_cursor;
                    zoom.is_automatic = false;
                }
            }
        }
        Selection::Speed(id) => {
            if let Some(speed) = p.speeds.iter_mut().find(|s| s.id == id) {
                for factor in [0.25, 0.5, 0.75, 2.0, 3.0, 5.0, 10.0] {
                    ui.selectable_value(&mut speed.speed_factor, factor, speed_label(factor));
                }
            }
        }
        Selection::Freeze(id) => {
            if let Some(freeze) = p.freezes.iter_mut().find(|f| f.id == id) {
                for hold in [0.25, 0.5, 1.0, 2.0, 3.0, 5.0] {
                    ui.selectable_value(&mut freeze.hold_duration, hold, format!("{hold}s"));
                }
            }
        }
        Selection::Censor(id) => {
            if let Some(censor) = p.censors.iter_mut().find(|c| c.id == id) {
                for &style in crate::model::CensorStyle::ALL {
                    ui.selectable_value(&mut censor.style, style, tr(style.label()));
                }
            }
        }
        Selection::Text(_) | Selection::Caption(_) => {
            if ui.button(tr("Edit Text")).clicked() {
                requests.push(Request::EditText);
            }
        }
        Selection::Cut(_) => {}
    }
    if !matches!(selection, Selection::Cut(_)) {
        ui.separator();
    }
    if ui
        .button(egui::RichText::new(tr("Delete")).color(DANGER))
        .clicked()
    {
        document.selection = Some(selection);
        document.delete_selection();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_are_grabbable_without_swallowing_small_items() {
        let rect = Rect::from_min_size(pos2(100.0, 0.0), vec2(100.0, 26.0));
        let hit = |x: f32| hit_edge(rect, false, pos2(x, 10.0));
        assert_eq!(
            (hit(97.0), hit(103.0), hit(150.0), hit(198.0)),
            (
                Some(Edge::Start),
                Some(Edge::Start),
                Some(Edge::Body),
                Some(Edge::End)
            )
        );
        assert_eq!(hit(210.0), None);
        let small = Rect::from_min_size(pos2(100.0, 0.0), vec2(9.0, 26.0));
        assert_eq!(hit_edge(small, false, pos2(104.5, 10.0)), Some(Edge::Body));
    }

    #[test]
    fn snapping_picks_the_nearest_candidate_in_reach() {
        assert_eq!(snap(1.04, 100.0, &[0.0, 1.0, 1.1]), 1.0);
        assert_eq!(snap(1.5, 100.0, &[0.0, 1.0]), 1.5);
        assert_eq!(
            (
                ruler_label(3725.0, 5.0).as_str(),
                ruler_label(1.25, 0.25).as_str()
            ),
            ("1:02:05", "0:01.25")
        );
        assert_eq!(
            (
                ruler_label(0.3, 0.1).as_str(),
                speed_label(0.25).as_str(),
                speed_label(2.0).as_str()
            ),
            ("0:00.3", "0.25×", "2×")
        );
    }
}
