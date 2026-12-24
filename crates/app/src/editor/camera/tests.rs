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
        let dir = tempfile::tempdir().unwrap();
        let host = Host::create(Paths::isolated(dir.path()), Prefs::default(), true).unwrap();
        let project = Project::new(image::RgbaImage::from_pixel(
            680,
            340,
            image::Rgba([30, 55, 130, 255]),
        ));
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
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(920., 590.))),
            events,
            ..Default::default()
        };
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
