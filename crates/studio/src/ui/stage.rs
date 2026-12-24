//! The preview, with handles to place zooms, blurs, titles, the camera and the crop on it.

use super::style::*;
use crate::document::{Document, Selection};
use crate::model::{self, MAX_ZOOM, MIN_ZOOM, Point, Position};
use crate::render::{self, Options};
use crate::scene::{Camera, Layout};
use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use winshot_resources::{tr, tr_format};

#[derive(Clone, Copy, PartialEq, Debug)]
struct Handle {
    /// Which side moves on each axis: -1 the near one, 1 the far one, 0 neither.
    x: i8,
    y: i8,
}

const BODY: Handle = Handle { x: 0, y: 0 };

#[derive(Clone, Copy)]
enum Drag {
    Item {
        handle: Handle,
        start: model::Rect,
        from: Pos2,
    },
    Camera,
}

#[derive(Default)]
pub struct Stage {
    pub cropping: bool,
    drag: Option<Drag>,
    editor: Option<InlineTitle>,
}

/// Keep the draft separate from the project so Escape cancels without an
/// undo entry. The renderer hides the original while the editor has focus.
struct InlineTitle {
    id: model::Id,
    draft: String,
    focus: bool,
}

/// What a click on the stage means to the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Pause,
    EditText,
}

/// The largest rectangle of the canvas's shape that fits with some room around it.
pub fn fit(area: Rect, layout: &Layout) -> Rect {
    let room = (area.size() - Vec2::splat(56.0)).max(Vec2::splat(32.0));
    let scale = (room.x / layout.width as f32).min(room.y / layout.height as f32);
    let size = (vec2(layout.width as f32, layout.height as f32) * scale).floor();
    Rect::from_min_size((area.center() - size / 2.0).floor(), size)
}

/// Whether the selection is something placed on the canvas, which needs the whole canvas in view.
pub fn is_spatial(selection: Option<Selection>) -> bool {
    matches!(
        selection,
        Some(Selection::Zoom(_) | Selection::Censor(_) | Selection::Text(_))
    )
}

fn resized(r: model::Rect, handle: Handle, dx: f64, dy: f64) -> model::Rect {
    const LEAST: f64 = 0.03;
    let (mut left, mut top, mut right, mut bottom) = (r.x, r.y, r.right(), r.bottom());
    match handle.x {
        -1 => left = (left + dx).clamp(0.0, (right - LEAST).max(0.0)),
        1 => right = (right + dx).clamp((left + LEAST).min(1.0), 1.0),
        _ => {}
    }
    match handle.y {
        -1 => top = (top + dy).clamp(0.0, (bottom - LEAST).max(0.0)),
        1 => bottom = (bottom + dy).clamp((top + LEAST).min(1.0), 1.0),
        _ => {}
    }
    model::Rect::new(left, top, right - left, bottom - top)
}

/// A zoom's frame keeps the canvas's shape, so it is square in 0..1 coordinates.
fn resized_zoom(r: model::Rect, handle: Handle, dx: f64, dy: f64) -> model::Rect {
    let (west, north) = (handle.x < 0, handle.y < 0);
    let width = r.w + if west { -dx } else { dx };
    let height = r.h + if north { -dy } else { dy };
    let limit = (1.0 / MIN_ZOOM)
        .min(if west { r.right() } else { 1.0 - r.x })
        .min(if north { r.bottom() } else { 1.0 - r.y });
    let side = width.max(height).min(limit).max(1.0 / MAX_ZOOM);
    model::Rect::new(
        if west { r.right() - side } else { r.x },
        if north { r.bottom() - side } else { r.y },
        side,
        side,
    )
}

impl Stage {
    pub fn editing(&self) -> Option<model::Id> {
        self.editor.as_ref().map(|editor| editor.id)
    }

    pub fn begin_edit(&mut self, document: &Document) {
        let Some(Selection::Text(id)) = document.selection else {
            return;
        };
        if let Some(text) = document.project.texts.iter().find(|t| t.id == id) {
            self.drag = None;
            self.cropping = false;
            self.editor = Some(InlineTitle {
                id,
                draft: text.text.clone(),
                focus: true,
            });
        }
    }

    pub fn commit_edit(&mut self, document: &mut Document) {
        if let Some(editor) = self.editor.take()
            && let Some(text) = document
                .project
                .texts
                .iter_mut()
                .find(|t| t.id == editor.id)
        {
            text.text = editor.draft;
        }
    }

    fn show_editor(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        canvas: Rect,
        layout: &Layout,
        document: &mut Document,
    ) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(text) = document.project.texts.iter().find(|t| t.id == editor.id) else {
            self.editor = None;
            return;
        };
        if document.selection != Some(Selection::Text(editor.id)) || self.cropping {
            self.commit_edit(document);
            return;
        }
        let r = layout.canvas_rect(text.rect);
        let scale = vec2(
            canvas.width() / layout.width as f32,
            canvas.height() / layout.height as f32,
        );
        let rect = Rect::from_min_size(
            canvas.min + vec2(r.x as f32, r.y as f32) * scale,
            vec2(r.w as f32, r.h as f32) * scale,
        );
        let video_height = layout.video.h / layout.crop.h.max(0.01) * scale.y as f64;
        let size = ((text.font_size * video_height / 1080.) as f32)
            .min(rect.height() * 0.78)
            .max(8.);
        let background = if text.bg_style == model::TextBackground::None {
            Color32::from_black_alpha(115)
        } else {
            color32(model::Rgba {
                a: text.bg_color.a.max(0.55),
                ..text.bg_color
            })
        };
        let align = match text.alignment {
            model::TextAlignment::Left => egui::Align::LEFT,
            model::TextAlignment::Right => egui::Align::RIGHT,
            model::TextAlignment::Center => egui::Align::Center,
        };
        let (cancel, commit) = ui.input_mut(|i| {
            let cancel = i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            let commit =
                !i.modifiers.shift && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            (cancel, commit)
        });
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .id_salt(("inline title", editor.id)),
        );
        child.set_clip_rect(rect.intersect(area).intersect(ui.clip_rect()));
        child.painter().rect_filled(rect, 0, background);
        let mut output = egui::TextEdit::multiline(&mut editor.draft)
            .frame(false)
            .font(font(size))
            .text_color(color32(text.text_color))
            .horizontal_align(align)
            .vertical_align(egui::Align::Center)
            .desired_rows(1)
            .desired_width(rect.width())
            .min_size(rect.size())
            .margin(egui::Margin::symmetric((size * 0.18).max(2.) as i8, 0))
            .show(&mut child);
        if std::mem::take(&mut editor.focus) {
            output.response.request_focus();
            output
                .state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::select_all(&output.galley)));
            output.state.store(ui.ctx(), output.response.id);
        }
        if cancel || commit || !output.response.has_focus() {
            output.response.surrender_focus();
            if cancel {
                self.editor = None;
            } else {
                self.commit_edit(document);
            }
        }
    }

    /// The rectangle being edited, in 0..1 canvas coordinates.
    fn target(
        &self,
        document: &Document,
        layout: &Layout,
    ) -> Option<(model::Rect, Color32, String)> {
        let p = &document.project;
        if self.cropping {
            return Some((p.crop, ACCENT, tr("Crop")));
        }
        let scene = |r: model::Rect| {
            let r = layout.canvas_rect(r);
            model::Rect::new(
                r.x / layout.width,
                r.y / layout.height,
                r.w / layout.width,
                r.h / layout.height,
            )
        };
        match document.selection? {
            Selection::Zoom(id) => p.zooms.iter().find(|z| z.id == id).map(|z| {
                let focus = Camera::clamp_focus(layout.to_scene(z.center), z.zoom_level);
                let side = 1.0 / z.zoom_level;
                let label = if z.follows_cursor {
                    tr_format("%.1f× · follows pointer", &[z.zoom_level.into()])
                } else {
                    format!("{:.1}×", z.zoom_level)
                };
                (
                    model::Rect::new(focus.x - side / 2.0, focus.y - side / 2.0, side, side),
                    ZOOM,
                    label,
                )
            }),
            Selection::Censor(id) => p
                .censors
                .iter()
                .find(|c| c.id == id)
                .map(|c| (scene(c.rect), CENSOR, String::new())),
            Selection::Text(id) => p
                .texts
                .iter()
                .find(|t| t.id == id)
                .map(|t| (scene(t.rect), TITLE, String::new())),
            _ => None,
        }
    }

    fn apply(&self, document: &mut Document, layout: &Layout, r: model::Rect, moving: bool) {
        let content = |r: model::Rect| {
            let a = layout.to_content(Point::new(r.x, r.y));
            let b = layout.to_content(Point::new(r.right(), r.bottom()));
            model::Rect::new(a.x, a.y, b.x - a.x, b.y - a.y)
        };
        let p = &mut document.project;
        if self.cropping {
            p.crop = r.normalized(0.05);
            return;
        }
        match document.selection {
            Some(Selection::Zoom(id)) => {
                if let Some(zoom) = p.zooms.iter_mut().find(|z| z.id == id) {
                    zoom.zoom_level = (1.0 / r.w.max(1e-4)).clamp(MIN_ZOOM, MAX_ZOOM);
                    let center = layout.to_content(Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0));
                    zoom.center = Point::new(center.x.clamp(0.0, 1.0), center.y.clamp(0.0, 1.0));
                    if moving {
                        (zoom.follows_cursor, zoom.is_automatic) = (false, false);
                    }
                }
            }
            Some(Selection::Censor(id)) => {
                if let Some(censor) = p.censors.iter_mut().find(|c| c.id == id) {
                    censor.rect = content(r).normalized(0.02);
                }
            }
            Some(Selection::Text(id)) => {
                if let Some(text) = p.texts.iter_mut().find(|t| t.id == id) {
                    text.rect = content(r).normalized(0.04);
                }
            }
            _ => {}
        }
    }

    pub fn layout(&self, document: &Document) -> Layout {
        let options = Options {
            uncropped: self.cropping,
            ..Options::export(1.)
        };
        render::layout(&document.project, document.source.media.size(), options)
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        document: &mut Document,
        picture: Option<&egui::TextureHandle>,
        playing: bool,
        camera_time: Option<f64>,
    ) -> Option<Request> {
        ui.painter().rect_filled(area, 0, STAGE);
        let layout = self.layout(document);
        let canvas = fit(area, &layout);
        let painter = ui.painter_at(area);
        if let Some(texture) = picture {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            painter.add(
                egui::epaint::RectShape::filled(canvas, 3, Color32::WHITE)
                    .with_texture(texture.id(), uv),
            );
        } else {
            painter.rect_filled(canvas, 3, Color32::BLACK);
            ui.put(
                Rect::from_center_size(canvas.center(), Vec2::splat(28.0)),
                egui::Spinner::new().size(28.0),
            );
        }
        if playing {
            self.commit_edit(document);
        }
        let response = ui.interact(area, ui.id().with("stage"), Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Other, true, tr("Quick Look"))
        });
        if playing && !self.cropping {
            self.drag = None;
            return response.clicked().then_some(Request::Pause);
        }

        let to_view = |r: model::Rect| {
            let min = canvas.min + vec2(r.x as f32 * canvas.width(), r.y as f32 * canvas.height());
            Rect::from_min_size(
                min,
                vec2(r.w as f32 * canvas.width(), r.h as f32 * canvas.height()),
            )
        };
        let camera = &document.project.look.camera;
        let bubble = camera_time
            .filter(|&t| camera.show && !self.cropping && t >= document.project.camera_offset)
            .map(|time| {
                let track = document.source.telemetry.camera_track(&document.project);
                let r =
                    layout.camera_rect(camera, 1.0, track, time - document.project.camera_offset);
                to_view(model::Rect::new(
                    r.x / layout.width,
                    r.y / layout.height,
                    r.w / layout.width,
                    r.h / layout.height,
                ))
            });
        let target = self.target(document, &layout);
        let zooming = !self.cropping && matches!(document.selection, Some(Selection::Zoom(_)));
        let handles: Vec<Handle> = [
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
            (0, -1),
            (0, 1),
            (-1, 0),
            (1, 0),
        ]
        .into_iter()
        .filter(|(x, y)| !zooming || (*x != 0 && *y != 0))
        .map(|(x, y)| Handle { x, y })
        .collect();
        let place = |r: Rect, h: Handle| {
            r.center() + vec2(h.x as f32 * r.width() / 2.0, h.y as f32 * r.height() / 2.0)
        };
        let hit = |at: Pos2| -> Option<Handle> {
            let r = to_view(target.as_ref()?.0);
            let near = handles
                .iter()
                .copied()
                .find(|h| place(r, *h).distance(at) < 11.0);
            near.or_else(|| r.contains(at).then_some(BODY))
        };

        let (pressed, down, pointer) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
            )
        });
        let mut request = None;
        if let Some(at) = pointer
            && self.editor.is_none()
        {
            if response.double_clicked()
                && matches!(document.selection, Some(Selection::Text(_)))
                && hit(at).is_some()
            {
                request = Some(Request::EditText);
                self.drag = None;
            } else if pressed && response.is_pointer_button_down_on() {
                release_focus(ui);
                if let (Some(handle), Some((start, ..))) = (hit(at), &target) {
                    self.drag = Some(Drag::Item {
                        handle,
                        start: *start,
                        from: at,
                    });
                } else if bubble.is_some_and(|b| b.contains(at)) {
                    self.drag = Some(Drag::Camera);
                } else if !self.cropping {
                    document.selection = None;
                }
            }
            if !down {
                self.drag = None;
            }
            match self.drag {
                Some(Drag::Item {
                    handle,
                    start,
                    from,
                }) if at != from => {
                    let (dx, dy) = (
                        ((at.x - from.x) / canvas.width()) as f64,
                        ((at.y - from.y) / canvas.height()) as f64,
                    );
                    let r = if handle == BODY {
                        let x = (start.x + dx).clamp(0.0, (1.0 - start.w).max(0.0));
                        let y = (start.y + dy).clamp(0.0, (1.0 - start.h).max(0.0));
                        model::Rect { x, y, ..start }
                    } else if zooming {
                        resized_zoom(start, handle, dx, dy)
                    } else {
                        resized(start, handle, dx, dy)
                    };
                    self.apply(document, &layout, r, handle == BODY);
                }
                Some(Drag::Camera) if response.dragged() => {
                    let third = |v: f32| ((v * 3.0) as i32).clamp(0, 2) as usize;
                    let column = third((at.x - canvas.left()) / canvas.width());
                    let row = third((at.y - canvas.top()) / canvas.height());
                    document.project.look.camera.position = Position::ALL[row * 3 + column];
                    document.project.look.camera.follows_recording = false;
                }
                _ => {}
            }
            if response.hovered() || self.drag.is_some() {
                let handle = if let Some(Drag::Item { handle, .. }) = self.drag {
                    Some(handle)
                } else {
                    hit(at)
                };
                let icon = match handle {
                    Some(BODY) => CursorIcon::Move,
                    Some(Handle { x: 0, .. }) => CursorIcon::ResizeVertical,
                    Some(Handle { y: 0, .. }) => CursorIcon::ResizeHorizontal,
                    Some(h) if h.x == h.y => CursorIcon::ResizeNwSe,
                    Some(_) => CursorIcon::ResizeNeSw,
                    None if bubble.is_some_and(|b| b.contains(at)) => CursorIcon::Grab,
                    None => CursorIcon::Default,
                };
                ui.ctx().set_cursor_icon(icon);
            }
        }

        self.show_editor(ui, area, canvas, &layout, document);
        let Some((r, color, label)) = self.target(document, &layout) else {
            return request;
        };
        let r = to_view(r);
        if self.cropping || zooming {
            let shade = Color32::from_black_alpha(115);
            // One mesh without soft edges, which would show as seams where the parts meet.
            let mut mesh = egui::Mesh::default();
            for part in [
                Rect::from_min_max(canvas.min, pos2(canvas.right(), r.top())),
                Rect::from_min_max(pos2(canvas.left(), r.bottom()), canvas.max),
                Rect::from_min_max(pos2(canvas.left(), r.top()), pos2(r.left(), r.bottom())),
                Rect::from_min_max(pos2(r.right(), r.top()), pos2(canvas.right(), r.bottom())),
            ] {
                if part.is_positive() {
                    mesh.add_colored_rect(part, shade);
                }
            }
            painter.add(mesh);
        }
        painter.rect_stroke(r, 0, Stroke::new(2.0_f32, color), StrokeKind::Outside);
        if self.cropping {
            let thin = Stroke::new(1.0_f32, Color32::from_white_alpha(77));
            for i in 1..3 {
                let t = i as f32 / 3.0;
                painter.vline(r.left() + r.width() * t, r.y_range(), thin);
                painter.hline(r.x_range(), r.top() + r.height() * t, thin);
            }
        }
        for handle in &handles {
            painter.circle(
                place(r, *handle),
                5.0,
                Color32::WHITE,
                Stroke::new(1.5_f32, color),
            );
        }
        if !label.is_empty() {
            let galley = line(
                &painter,
                &label,
                font(11.),
                Color32::WHITE,
                canvas.width() - 14.,
            );
            let top = (r.top() - galley.size().y - 11.).max(canvas.top());
            let x = r
                .left()
                .min(canvas.right() - galley.size().x - 14.)
                .max(canvas.left());
            let tag = Rect::from_min_size(pos2(x, top), galley.size() + vec2(14., 6.));
            painter.rect_filled(tag, 5, color);
            painter.galley(tag.min + vec2(7.0, 3.0), galley, Color32::WHITE);
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_move_only_their_own_sides() {
        let r = model::Rect::new(0.25, 0.25, 0.5, 0.5);
        assert_eq!(
            resized(r, Handle { x: 1, y: 0 }, 0.1, 0.3),
            model::Rect::new(0.25, 0.25, 0.6, 0.5)
        );
        assert_eq!(
            resized(r, Handle { x: -1, y: -1 }, -1.0, 0.1),
            model::Rect::new(0.0, 0.35, 0.75, 0.4)
        );
        let tiny = resized(r, Handle { x: 1, y: 1 }, -1.0, -1.0);
        assert!((tiny.w - 0.03).abs() < 1e-9 && (tiny.h - 0.03).abs() < 1e-9);
    }

    #[test]
    fn a_zoom_frame_stays_square_and_in_range() {
        let r = model::Rect::new(0.25, 0.25, 0.5, 0.5);
        let grown = resized_zoom(r, Handle { x: 1, y: 1 }, 0.9, 0.0);
        assert!(
            (grown.w - 0.75).abs() < 1e-9 && grown.w == grown.h,
            "{grown:?}"
        );
        let small = resized_zoom(r, Handle { x: -1, y: -1 }, 0.9, 0.9);
        assert!((small.w - 0.2).abs() < 1e-9 && (small.right() - 0.75).abs() < 1e-9);
    }
}
