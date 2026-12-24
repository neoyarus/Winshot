use super::*;
use crate::{
    document::Document,
    editor::Editor,
    host::{Flow, Host, View},
    preferences::{Paths, Prefs},
};
use egui::{Context, Event, Modifiers, Pos2, RawInput, pos2};
use winshot_canvas::Tool;
use winshot_storage::Project;

struct Test {
    ctx: Context,
    editor: Editor,
    host: Host,
    _dir: tempfile::TempDir,
}
impl Test {
    fn new() -> Self {
        Self::with_project(Project::new(image::RgbaImage::from_pixel(
            680,
            340,
            image::Rgba([30, 55, 130, 255]),
        )))
    }
    fn with_project(project: Project) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::create(Paths::isolated(dir.path()), Prefs::default(), true).unwrap();
        let mut doc = Document::from_project(project, &host.prefs, true).unwrap();
        doc.canvas.set_tool(Tool::Rectangle);
        let editor = Editor::new(doc, None, None, false);
        let ctx = Context::default();
        crate::style::apply(&ctx);
        let mut s = Self {
            ctx,
            editor,
            host,
            _dir: dir,
        };
        s.frame(vec![]);
        s.frame(vec![]);
        s
    }
    fn frame(&mut self, events: Vec<Event>) {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 590.))),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&input.viewport_id)
            .unwrap()
            .native_pixels_per_point = Some(self.editor.doc.canvas.scale() as f32);
        let _ = self.ctx.run(input, |ctx| {
            assert_eq!(self.editor.show(ctx, &mut self.host).unwrap(), Flow::Keep)
        });
    }
    fn key(&mut self, pressed: bool) {
        self.frame(vec![Event::Key {
            key: Key::Space,
            physical_key: Some(Key::Space),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
    }
    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    fn mouse(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
    }
}

#[test]
fn editor_crop_uses_source_pixels_at_fractional_dpi_and_zoom_with_or_without_beautify() {
    use image::{Rgba, RgbaImage};
    use winshot_imaging::Beautify;
    let source = RgbaImage::from_fn(260, 160, |x, y| {
        Rgba([x as u8, y as u8, (x >> 8) as u8, 255])
    });
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(920., 590.));
    let bounds = Editor::viewport(screen);
    for (dpi, zoom) in [(1.25, 0.8), (1.5, 1.25), (1.75, 2.1)] {
        for framed in [false, true] {
            let mut project = Project::new(source.clone());
            project.scale = dpi;
            let mut s = Test::with_project(project);
            s.editor.doc.effects.beautify = framed.then(|| Beautify {
                padding: 29.5,
                ..Default::default()
            });
            s.editor.camera.zoom = Some(zoom);
            let rect = s.editor.camera.map(bounds, s.editor.doc.size(), dpi);
            let origin = if framed {
                vec2(
                    (29.5_f32 * dpi).round_ties_even(),
                    (57.5_f32 * dpi).round_ties_even(),
                )
            } else {
                Vec2::ZERO
            };
            let at = |x, y| rect.min + (origin + vec2(x, y)) * (zoom / dpi);
            s.editor
                .action(&mut s.host, crate::document::Edit::Crop)
                .unwrap();
            s.frame(vec![]);
            for (start, end, [x, y, w, h]) in [
                (at(61.2, 47.6), at(157.8, 109.8), [61, 48, 97, 62]),
                (at(120., 100.), at(267., 171.), [120, 100, 140, 60]),
                (at(80., 64.), at(-9., -21.), [0, 0, 80, 64]),
            ] {
                s.editor.camera.zoom = Some(zoom);
                s.mouse(start);
                s.button(start, true);
                s.mouse(end);
                assert_eq!(s.editor.doc.canvas.base(), &source);
                s.button(end, false);
                let expected = image::imageops::crop_imm(&source, x, y, w, h).to_image();
                assert_eq!(
                    s.editor.doc.canvas.base(),
                    &expected,
                    "{dpi} {zoom} framed={framed}"
                );
                assert_eq!(s.editor.doc.effects.beautify.is_some(), framed);
                s.editor.doc.canvas.undo();
                assert_eq!(s.editor.doc.canvas.base(), &source);
            }
        }
    }
}

#[test]
fn crop_captures_an_image_press_when_the_entire_drag_arrives_in_one_frame() {
    let mut s = Test::new();
    s.editor
        .action(&mut s.host, crate::document::Edit::Crop)
        .unwrap();
    let start = pos2(120., 140.);
    let end = pos2(790., 220.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.frame(vec![
        Event::PointerMoved(start),
        button(start, true),
        Event::PointerMoved(end),
        button(end, false),
    ]);
    assert_eq!(s.editor.doc.size(), (655, 80));
}

#[test]
fn crop_commits_an_interior_drag_on_release_and_undo_restores_the_source() {
    let mut s = Test::new();
    s.editor
        .action(&mut s.host, crate::document::Edit::Crop)
        .unwrap();
    assert_eq!(s.editor.doc.canvas.tool(), Tool::Crop);
    let a = pos2(115., 119.);
    let b = pos2(165., 159.);
    s.mouse(a);
    s.button(a, true);
    s.mouse(b);
    assert_eq!(s.editor.doc.size(), (680, 340));
    s.button(b, false);
    assert_eq!(s.editor.doc.size(), (50, 40));
    assert_eq!(s.editor.doc.canvas.annotations().count(), 0);
    s.editor.doc.canvas.undo();
    assert_eq!(s.editor.doc.size(), (680, 340));
    s.mouse(a);
    s.button(a, true);
    let tiny = a + vec2(5., 20.);
    s.mouse(tiny);
    s.button(tiny, false);
    assert_eq!(s.editor.doc.size(), (680, 340));
}

#[test]
fn space_pressed_during_a_stroke_repositions_the_rectangle_in_place() {
    let mut s = Test::new();
    let a = pos2(330., 180.);
    let b = pos2(510., 290.);
    let shift = vec2(31., 26.);
    s.mouse(a);
    s.button(a, true);
    s.mouse(b);
    s.key(true);
    s.mouse(b + shift);
    s.key(false);
    s.button(b + shift, false);
    let annotation = s.editor.doc.canvas.annotations().next().expect("rectangle");
    assert_eq!(annotation.tool, Tool::Rectangle);
    let moved = pos2(annotation.start.x as f32, annotation.start.y as f32);
    assert!(
        moved.distance(a - vec2(95., 99.) + shift) < 1.1,
        "{moved:?}"
    );
    assert_eq!(s.editor.camera.offset, Vec2::ZERO);
}

#[test]
fn space_before_drag_latches_pan_until_button_up_without_drawing() {
    let mut s = Test::new();
    s.editor.camera.zoom = Some(2.);
    let a = pos2(390., 196.);
    let delta = vec2(35., 44.);
    s.mouse(a);
    s.key(true);
    s.button(a, true);
    s.key(false);
    s.mouse(a + delta);
    s.button(a + delta, false);
    assert_eq!(s.editor.camera.offset, delta);
    assert!(s.editor.camera.drag.is_none());
    assert_eq!(s.editor.doc.canvas.annotations().count(), 0);
}

#[test]
fn overlay_scrollbars_follow_the_padded_canvas_and_drag_to_both_limits() {
    let mut s = Test::new();
    s.editor.camera.zoom = Some(2.);
    let viewport = Rect::from_min_max(pos2(0., 32.), pos2(920., 590.));
    let bounds = Editor::viewport(Rect::from_min_size(Pos2::ZERO, vec2(920., 590.)));
    let limit = s.editor.camera.limits(bounds, (680, 340), 1.);
    assert_eq!(limit, vec2(325., 183.));
    for axis in [0, 1] {
        let bar = s.editor.camera.bars(viewport, limit)[axis].unwrap();
        let a = bar.thumb.center();
        let mut end = a;
        end[axis] = bar.track.max[axis];
        s.mouse(a);
        s.button(a, true);
        s.mouse(end);
        s.button(end, false);
        assert_eq!(s.editor.camera.offset[axis], -limit[axis]);
    }
    assert_eq!(s.editor.doc.canvas.annotations().count(), 0);
}
