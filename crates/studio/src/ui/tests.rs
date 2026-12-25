//! Drives the editor in an egui context of its own, with made-up input. No window is opened.

use super::*;
use crate::document::Selection;
use crate::document::testing::Fixture;
use egui::{Event as Input, Pos2, RawInput};

struct Harness {
    ctx: egui::Context,
    studio: Studio,
    size: egui::Vec2,
    time: f64,
    screen: snapshot::Screen,
    command: Option<WindowCommand>,
    viewport: Vec<egui::ViewportCommand>,
}

impl Harness {
    fn new(fixture: &Fixture) -> Self {
        Self::open(fixture.video.0.clone(), &fixture.root)
    }

    fn open(video: PathBuf, root: &Path) -> Self {
        let studio = Studio::open_in(video, root).unwrap();
        let mut harness = Self {
            ctx: egui::Context::default(),
            studio,
            size: vec2(1400.0, 900.0),
            time: 0.0,
            screen: Default::default(),
            command: None,
            viewport: vec![],
        };
        harness.wait("the first picture", |s| s.picture.is_some());
        harness
    }

    fn frame(&mut self, events: Vec<Input>) -> Vec<egui::ClippedPrimitive> {
        let modifiers = events
            .iter()
            .find_map(|e| {
                if let Input::Key { modifiers, .. } = e {
                    Some(*modifiers)
                } else {
                    None
                }
            })
            .unwrap_or_default();
        self.frame_with_modifiers(events, modifiers)
    }

    fn frame_with_modifiers(
        &mut self,
        events: Vec<Input>,
        modifiers: Modifiers,
    ) -> Vec<egui::ClippedPrimitive> {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            modifiers,
            events,
            ..Default::default()
        };
        let studio = &mut self.studio;
        let output = self.ctx.run(input, |ctx| {
            let command = egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| studio.show_window(ui))
                .inner;
            if command.is_some() {
                self.command = command;
            }
        });
        if let Some(viewport) = output.viewport_output.get(&egui::ViewportId::ROOT) {
            self.viewport.extend(viewport.commands.clone());
        }
        self.screen.update(&output.textures_delta);
        self.ctx.tessellate(output.shapes, output.pixels_per_point)
    }

    fn wait(&mut self, what: &str, ready: impl Fn(&Studio) -> bool) {
        let start = Instant::now();
        while !ready(&self.studio) {
            assert!(
                start.elapsed().as_secs() < 30,
                "timed out waiting for {what}"
            );
            self.frame(vec![]);
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn pointer(&mut self, at: Pos2, pressed: bool) {
        let button = egui::PointerButton::Primary;
        self.frame(vec![
            Input::PointerMoved(at),
            Input::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }

    fn click(&mut self, at: Pos2) {
        // Far enough from the last click not to count as a double click.
        self.time += 1.0;
        self.frame(vec![Input::PointerMoved(at)]);
        self.pointer(at, true);
        self.pointer(at, false);
        self.frame(vec![]);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.time += 1.0;
        self.frame(vec![Input::PointerMoved(from)]);
        self.pointer(from, true);
        for i in 1..=4 {
            self.frame(vec![Input::PointerMoved(
                from + (to - from) * (i as f32 / 4.0),
            )]);
        }
        self.pointer(to, false);
        self.frame(vec![]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let press = |pressed| Input::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![press(true)]);
        self.frame(vec![press(false)]);
    }

    /// A point on the timeline: a time on the clip, zoom, edit or overlay lane.
    fn on_timeline(&self, time: f64, lane: f32) -> Pos2 {
        let left = 38.0 + 14.0;
        let scale = (self.size.x - 38.0 - 14.0 - 24.0) / self.studio.doc.duration() as f32;
        let top = self.size.y - 230.0 + 26.0 + 6.0;
        let y = if lane == 0.0 {
            29.0
        } else {
            58.0 + 6.0 + (lane - 1.0) * 36.0 + 15.0
        };
        pos2(left + time as f32 * scale, top + y)
    }

    fn project(&self) -> &Project {
        &self.studio.doc.project
    }
}

#[test]
fn edits_from_the_keyboard_and_the_timeline_can_be_undone() {
    let fixture = Fixture::new(4);
    let mut h = Harness::new(&fixture);
    assert!(!h.studio.is_dirty() && !h.studio.is_busy());

    // Scrub to two seconds, cut there, then drag the cut's right edge.
    let at = h.on_timeline(2.0, 0.0);
    h.click(at);
    assert!((h.studio.time() - 2.0).abs() < 0.02, "{}", h.studio.time());
    h.key(Key::C, Modifiers::NONE);
    let cut = h.project().cuts[0].clone();
    assert!((cut.start_time - 1.5).abs() < 0.02 && (cut.end_time - 2.5).abs() < 0.02);
    assert_eq!(h.studio.doc.selection, Some(Selection::Cut(cut.id)));
    let (from, to) = (
        h.on_timeline(cut.end_time, 2.0) - vec2(2.0, 0.0),
        h.on_timeline(3.2, 2.0),
    );
    h.drag(from, to);
    assert!(
        (h.project().cuts[0].end_time - 3.2).abs() < 0.03,
        "{:?}",
        h.project().cuts
    );
    assert!(h.studio.is_dirty());

    // One step back undoes the whole drag, another removes the cut.
    h.key(Key::Z, Modifiers::COMMAND);
    assert!((h.project().cuts[0].end_time - 2.5).abs() < 0.02);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.project().cuts.is_empty() && !h.studio.is_dirty());
    h.key(Key::Y, Modifiers::COMMAND);
    assert_eq!(h.project().cuts.len(), 1);

    // The trim handle.
    let (from, to) = (
        h.on_timeline(0.0, 0.0) + vec2(4.0, 0.0),
        h.on_timeline(1.0, 0.0),
    );
    h.drag(from, to);
    assert!(
        (h.project().trim_start - 1.0).abs() < 0.03,
        "{}",
        h.project().trim_start
    );

    // A double click on the zoom lane adds a zoom, and Delete removes it.
    let at = h.on_timeline(3.4, 1.0);
    h.click(at);
    h.pointer(at, true);
    h.pointer(at, false);
    h.pointer(at, true);
    h.pointer(at, false);
    h.frame(vec![]);
    assert_eq!(h.project().zooms.len(), 1);
    h.key(Key::Delete, Modifiers::NONE);
    assert!(h.project().zooms.is_empty());
}

#[test]
fn a_title_is_typed_and_placed_on_the_preview() {
    let fixture = Fixture::new(4);
    let mut h = Harness::new(&fixture);
    h.key(Key::T, Modifiers::NONE);
    h.frame(vec![]);
    assert!(
        h.studio.typing,
        "the new title can be typed over right away"
    );
    h.frame(vec![Input::Text("Hello c z".into())]);
    h.frame(vec![]);
    assert_eq!(h.project().texts[0].text, "Hello c z");
    assert!(
        h.project().cuts.is_empty() && h.project().zooms.is_empty(),
        "letters do not act as shortcuts"
    );

    let canvas = {
        let layout = h.studio.stage.layout(&h.studio.doc);
        let area = Rect::from_min_max(
            pos2(360.0, TOP_BAR + STAGE_BAR),
            pos2(1400.0, 900.0 - 230.0 - TRANSPORT),
        );
        stage::fit(area, &layout)
    };
    let before = h.project().texts[0].rect;
    let from = canvas.min + vec2(canvas.width() * 0.5, canvas.height() * 0.85);
    h.drag(from, from - vec2(0.0, canvas.height() * 0.4));
    let after = h.project().texts[0].rect;
    assert!(
        (before.y - after.y - 0.4).abs() < 0.02 && (before.w - after.w).abs() < 1e-9,
        "{before:?} {after:?}"
    );
    // Typing was one undo step and the move another.
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.project().texts[0].rect, before);
}

#[test]
fn window_caption_dispatches_native_controls_and_leaves_editor_commands_clickable() {
    let fixture = Fixture::new(2);
    let mut h = Harness::new(&fixture);
    h.click(pos2(1400. - 23., 26.));
    assert_eq!(h.command.take(), Some(WindowCommand::Close));
    h.click(pos2(1400. - 69., 26.));
    h.click(pos2(1400. - 115., 26.));
    assert!(
        h.viewport
            .iter()
            .any(|v| matches!(v, egui::ViewportCommand::Maximized(true)))
    );
    assert!(
        h.viewport
            .iter()
            .any(|v| matches!(v, egui::ViewportCommand::Minimized(true)))
    );
    h.drag(pos2(700., 25.), pos2(750., 70.));
    assert!(
        h.viewport
            .iter()
            .any(|v| matches!(v, egui::ViewportCommand::StartDrag))
    );
    h.click(pos2(1400. - 185., 26.));
    assert!(h.studio.export_panel);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.studio.export_panel);
    h.click(pos2(1400. - 268., 26.));
    h.wait("copy from the title bar", |s| s.action.is_some());
    assert!(matches!(
        h.studio.take_action(),
        Some(StudioAction::Copy(_))
    ));
}

#[test]
fn double_click_edits_a_title_in_place_and_commits_only_once() {
    let fixture = Fixture::new(4);
    let mut h = Harness::new(&fixture);
    h.key(Key::T, Modifiers::NONE);
    h.frame(vec![Input::Text("Original title".into())]);
    let canvas = stage::fit(
        Rect::from_min_max(
            pos2(360.0, TOP_BAR + STAGE_BAR),
            pos2(1400.0, 900.0 - 230.0 - TRANSPORT),
        ),
        &h.studio.stage.layout(&h.studio.doc),
    );
    let at = canvas.min + vec2(canvas.width() * 0.5, canvas.height() * 0.85);
    h.click(at);
    h.pointer(at, true);
    h.pointer(at, false);
    h.frame(vec![]);
    let id = h.project().texts[0].id;
    assert_eq!(h.studio.stage.editing(), Some(id));
    assert_eq!(h.studio.shown.as_ref().unwrap().1.hidden_text, Some(id));
    h.frame(vec![Input::Text("Discard me".into())]);
    h.frame(vec![Input::Copy]);
    assert!(!h.studio.is_busy());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.studio.stage.editing().is_none());
    assert_eq!(h.project().texts[0].text, "Original title");

    h.studio.edit_text();
    h.frame(vec![]);
    h.frame(vec![Input::Text("First".into())]);
    h.key(Key::Enter, Modifiers::SHIFT);
    h.frame(vec![Input::Text("Second".into())]);
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.project().texts[0].text, "First\nSecond");
    assert!(h.studio.shown.as_ref().unwrap().1.hidden_text.is_none());
    assert!(h.studio.save_at.is_some());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.project().texts[0].text, "Original title");
    h.studio.edit_text();
    h.frame(vec![]);
    h.frame(vec![Input::Text("Save on close".into())]);
    drop(h);
    assert_eq!(fixture.open().project.texts[0].text, "Save on close");
}

#[test]
fn remapped_commands_and_timeline_zoom_work_from_the_keyboard() {
    let fixture = Fixture::new(8);
    let mut h = Harness::new(&fixture);
    h.studio.set_command_keys(
        vec![egui::KeyboardShortcut::new(Modifiers::ALT, Key::U)],
        vec![egui::KeyboardShortcut::new(Modifiers::ALT, Key::R)],
    );
    h.key(Key::C, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.project().cuts.len(), 1);
    h.key(Key::U, Modifiers::ALT);
    assert!(h.project().cuts.is_empty());
    h.key(Key::R, Modifiers::ALT);
    assert_eq!(h.project().cuts.len(), 1);
    h.key(Key::U, Modifiers::ALT);
    h.key(Key::Home, Modifiers::NONE);
    h.key(Key::Plus, Modifiers::SHIFT);
    h.click(h.on_timeline(4., 0.));
    assert!((h.studio.time() - 2.5).abs() < 0.02);
    h.key(Key::Minus, Modifiers::NONE);
    h.click(h.on_timeline(4., 0.));
    assert!((h.studio.time() - 4.).abs() < 0.02);
    h.studio.add_blur(8.);
    assert!((h.studio.time() - 5.3).abs() < 0.02);
}

#[test]
fn direct_copy_and_upload_keep_temporary_renders_out_of_the_recordings_folder() {
    let fixture = Fixture::new(2);
    let mut h = Harness::new(&fixture);
    let folder = fixture.root.join("Recordings");
    std::fs::create_dir_all(&folder).unwrap();
    h.studio.configure(&serde_json::json!({}), folder.clone());
    assert!(
        h.studio.default_destination().is_none(),
        "without a folder Save opens Save As"
    );
    h.studio.configure(
        &serde_json::json!({"recordingSaveDirectory": folder}),
        folder.clone(),
    );
    let existing = folder.join(format!("{}.mp4", h.studio.title));
    let expected = folder.join(format!("{} 2.mp4", h.studio.title));
    std::fs::write(&existing, b"keep").unwrap();
    h.key(Key::C, Modifiers::NONE);
    h.frame(vec![Input::Copy]);
    h.wait("temporary copy", |studio| studio.action.is_some());
    let Some(StudioAction::Copy(copy)) = h.studio.take_action() else {
        panic!("Copy should queue the rendered file")
    };
    let temporary = copy.path().to_owned();
    assert!(temporary.is_file() && !temporary.starts_with(&folder));
    assert!(h.studio.is_dirty() && h.studio.take_export().is_none());
    assert!(!expected.exists());
    drop(copy);
    assert!(!temporary.exists());
    h.studio.request_upload();
    assert!(matches!(
        h.studio.take_action(),
        Some(StudioAction::RequestUpload)
    ));
    assert!(!h.studio.is_busy());
    h.studio
        .prepare_upload(&h.ctx, Err(tr("Video upload requires Google Drive or S3")));
    assert!(h.studio.status.as_ref().unwrap().error);
    assert!(!h.studio.is_busy() && h.studio.take_action().is_none());
    h.studio.request_upload();
    assert!(matches!(
        h.studio.take_action(),
        Some(StudioAction::RequestUpload)
    ));
    h.studio.prepare_upload(&h.ctx, Ok(()));
    h.wait("temporary upload", |studio| studio.action.is_some());
    let Some(StudioAction::Upload(upload)) = h.studio.take_action() else {
        panic!("Upload should queue the rendered file")
    };
    let temporary = upload.path().to_owned();
    assert!(temporary.is_file() && !expected.exists());
    drop(upload);
    assert!(!temporary.exists());
    h.key(Key::S, Modifiers::COMMAND);
    h.wait("saving to the recordings folder", |studio| {
        studio.exported.is_some()
    });
    assert_eq!(h.studio.take_export(), Some(expected.clone()));
    assert_eq!(std::fs::read(existing).unwrap(), b"keep");
    h.key(Key::C, Modifiers::COMMAND);
    assert!(!h.studio.is_busy(), "copy should reuse a saved render");
    let Some(StudioAction::Copy(saved)) = h.studio.take_action() else {
        panic!("saved file should be available")
    };
    assert_eq!(saved.path(), expected);
    #[cfg(windows)]
    assert!(std::fs::write(&expected, b"external replacement").is_err());
    drop(saved);
    assert!(expected.exists());
    std::fs::write(&expected, b"other private content").unwrap();
    assert!(h.studio.current_export().is_none());
    h.studio.prepare_upload(&h.ctx, Ok(()));
    assert!(h.studio.take_action().is_none());
    h.wait("rerender after external replacement", |s| {
        s.action.is_some()
    });
    let Some(StudioAction::Upload(copy)) = h.studio.take_action() else {
        panic!("expected re-render")
    };
    assert_ne!(copy.path(), expected);
    assert!(Media::open(copy.path()).is_ok());
    assert_eq!(std::fs::read(&expected).unwrap(), b"other private content");
    h.key(Key::S, Modifiers::COMMAND);
    h.wait("save after external replacement", |s| s.exported.is_some());
    assert_ne!(h.studio.take_export().unwrap(), expected);
}

#[test]
fn save_uses_the_current_recording_folder_even_after_save_as() {
    let fixture = Fixture::new(2);
    let mut h = Harness::new(&fixture);
    let old_folder = fixture.root.join("Old");
    let folder = fixture.root.join("Recordings");
    std::fs::create_dir_all(&old_folder).unwrap();
    std::fs::create_dir(&folder).unwrap();
    let old = old_folder.join("Chosen.mp4");
    h.studio.start_export(
        &h.ctx,
        old.clone(),
        None,
        Publication::confirmed(&old).unwrap(),
    );
    h.wait("Save As elsewhere", |s| s.exported.is_some());
    assert_eq!(h.studio.take_export(), Some(old.clone()));
    let original = std::fs::read(&old).unwrap();

    h.studio.set_save_location(Some(folder.clone()), old_folder);
    let expected = folder.join(format!("{}.mp4", h.studio.title));
    h.key(Key::S, Modifiers::COMMAND);
    h.wait("save to current recording folder", |s| s.exported.is_some());
    assert_eq!(h.studio.take_export(), Some(expected.clone()));
    h.studio.doc.project.muted = true;
    h.key(Key::S, Modifiers::COMMAND);
    h.wait("save the new revision to the same path", |s| {
        s.exported.is_some()
    });
    assert_eq!(h.studio.take_export(), Some(expected.clone()));
    assert_eq!(Media::open(&expected).unwrap().audio_streams, 0);
    assert_eq!(std::fs::read(&old).unwrap(), original);

    h.studio
        .set_save_location(Some(folder.join("missing")), folder);
    assert!(h.studio.default_destination().is_none());
}

#[test]
fn alt_wheel_zooms_the_timeline_at_the_pointer() {
    let fixture = Fixture::new(10);
    let mut h = Harness::new(&fixture);
    let anchor = h.on_timeline(4., 0.);
    let wheel = |delta| Input::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0., delta),
        modifiers: Modifiers::ALT,
    };
    h.frame_with_modifiers(vec![Input::PointerMoved(anchor), wheel(3.)], Modifiers::ALT);
    h.click(anchor);
    assert!((h.studio.time() - 4.).abs() < 0.02);
    h.click(h.on_timeline(7., 0.));
    assert!((h.studio.time() - (4. + 3. / 1.1_f64.powi(3))).abs() < 0.02);
    h.frame_with_modifiers(
        vec![Input::PointerMoved(anchor), wheel(-3.)],
        Modifiers::ALT,
    );
    h.click(h.on_timeline(7., 0.));
    assert!((h.studio.time() - 7.).abs() < 0.02);
}

#[test]
fn clipboard_shortcuts_override_copy_with_exact_modifiers_and_consume_duplicates_once() {
    let fixture = Fixture::new(8);
    let mut h = Harness::new(&fixture);
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let bind = |key| egui::KeyboardShortcut::new(Modifiers::COMMAND, key);
    h.studio
        .set_command_keys(vec![bind(Key::C), bind(Key::V)], vec![bind(Key::X)]);
    h.key(Key::C, Modifiers::NONE);
    h.key(Key::Z, Modifiers::NONE);
    assert_eq!((h.project().cuts.len(), h.project().zooms.len()), (1, 1));
    h.frame_with_modifiers(vec![Input::Copy], ctrl | Modifiers::SHIFT);
    assert!(!h.studio.is_busy() && h.studio.take_action().is_none());
    assert_eq!(h.project().zooms.len(), 1);
    let duplicate = |key| Input::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: ctrl,
    };
    h.frame_with_modifiers(vec![Input::Copy, duplicate(Key::C)], ctrl);
    assert_eq!((h.project().cuts.len(), h.project().zooms.len()), (1, 0));
    assert!(!h.studio.is_busy() && h.studio.take_action().is_none());
    h.frame_with_modifiers(vec![Input::Cut], ctrl);
    assert_eq!(h.project().zooms.len(), 1);
    h.frame_with_modifiers(vec![Input::Paste(String::new()), duplicate(Key::V)], ctrl);
    assert_eq!((h.project().cuts.len(), h.project().zooms.len()), (1, 0));
    h.frame_with_modifiers(vec![Input::Copy], ctrl);
    assert!(h.project().cuts.is_empty());
    assert!(!h.studio.is_busy() && h.studio.take_action().is_none());
}

#[test]
fn a_pending_native_picker_blocks_edits_and_a_stale_or_misnamed_export() {
    let fixture = Fixture::new(3);
    let mut h = Harness::new(&fixture);
    h.studio.dialog = Some(Picker {
        kind: Dialog::Export,
        settings: h.studio.settings,
        project: h.studio.doc.project.clone(),
    });
    assert!(h.studio.is_busy());
    h.key(Key::C, Modifiers::NONE);
    h.key(Key::E, Modifiers::COMMAND);
    h.click(pos2(1400. - 185., 26.));
    assert!(!h.studio.export_panel && h.project().cuts.is_empty());
    assert!(h.studio.export.is_none());
    std::fs::create_dir_all(&fixture.root).unwrap();
    let chosen = fixture.root.join("chosen.mp4");
    h.studio.settings.format = Format::Gif;
    h.studio
        .post(&h.ctx)
        .send(Event::Picked(Dialog::Export, Some(chosen.clone())));
    h.frame(vec![]);
    assert!(!h.studio.is_busy() && !chosen.exists());
    assert!(h.studio.status.as_ref().unwrap().error);
    h.studio.picked(&h.ctx, Dialog::Export, chosen.clone());
    h.wait("bad output extension", |s| s.export.is_none());
    assert!(h.studio.status.as_ref().unwrap().error);
    assert!(!chosen.exists());
}

#[test]
fn late_speech_results_preserve_edits_and_subtitles_are_published_by_a_worker() {
    let fixture = Fixture::new(3);
    let mut h = Harness::new(&fixture);
    h.studio.doc.add_caption(0.).unwrap();
    let original = h.project().captions.clone();
    h.studio.transcribing = Some(Task {
        id: 31,
        original: original.clone(),
        cancel: Default::default(),
    });
    h.studio.doc.project.captions[0].text = "A manual edit".to_owned();
    h.studio
        .post(&h.ctx)
        .send(Event::Captions(31, Ok(original)));
    h.frame(vec![]);
    assert_eq!(h.project().captions[0].text, "A manual edit");
    assert!(!h.studio.is_busy());
    assert!(h.studio.status.as_ref().unwrap().error);
    std::fs::create_dir_all(&fixture.root).unwrap();
    let path = fixture.root.join("export.SRT");
    std::fs::write(&path, b"old").unwrap();
    h.studio
        .picked(&h.ctx, Dialog::ExportSubtitles, path.clone());
    assert!(h.studio.is_busy());
    h.wait("subtitles", |s| !s.saving_subtitles);
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("A manual edit")
    );
}

#[test]
fn the_window_exports_and_reports_the_file() {
    let fixture = Fixture::new(2);
    let mut h = Harness::new(&fixture);
    h.studio.doc.project.cuts.push(Cut {
        end_time: 1.0,
        ..Default::default()
    });
    h.frame(vec![]);
    h.key(Key::S, Modifiers::COMMAND);
    assert!(h.studio.is_busy() && h.studio.take_export().is_none());
    h.wait("the export", |s| s.exported.is_some());
    let path = h.studio.take_export().unwrap();
    assert!(
        path.file_stem()
            .unwrap()
            .to_string_lossy()
            .ends_with(" edited")
    );
    let length = Media::open(&path).unwrap().duration;
    assert!(!h.studio.is_busy() && !h.studio.is_dirty() && h.studio.take_export().is_none());
    // Saving again without a change gives the same file instead of a second copy.
    h.key(Key::S, Modifiers::COMMAND);
    assert_eq!(h.studio.take_export().as_ref(), Some(&path));
    std::fs::remove_file(path).unwrap();
    assert!((length - 1.0).abs() < 0.06, "{length}");
}

#[test]
fn every_panel_draws_and_closing_saves() {
    let fixture = Fixture::new(3);
    let mut h = Harness::new(&fixture);
    for (i, (section, ..)) in Section::ALL.into_iter().enumerate() {
        h.click(pos2(28.0, TOP_BAR + 35.0 + i as f32 * 44.0));
        assert_eq!(h.studio.section, section);
    }
    for kind in BackgroundKind::ALL {
        h.studio.section = Section::Background;
        h.studio.doc.project.look.frame.background.kind = *kind;
        h.frame(vec![]);
    }
    let doc = &mut h.studio.doc;
    doc.add_zoom(1.0).unwrap();
    doc.add_cut(1.0).unwrap();
    doc.add_speed(1.0).unwrap();
    doc.add_freeze(1.0);
    doc.add_censor(0.0);
    doc.add_text(0.0);
    doc.add_caption(1.0).unwrap();
    let p = &doc.project;
    let all = [
        Selection::Zoom(p.zooms[0].id),
        Selection::Cut(p.cuts[0].id),
        Selection::Speed(p.speeds[0].id),
        Selection::Freeze(p.freezes[0].id),
        Selection::Censor(p.censors[0].id),
        Selection::Text(p.texts[0].id),
        Selection::Caption(p.captions[0].id),
    ];
    for selection in all {
        h.studio.doc.selection = Some(selection);
        h.frame(vec![]);
        h.frame(vec![]);
    }
    h.studio.stage.cropping = true;
    h.frame(vec![]);
    for size in [vec2(700.0, 420.0), vec2(150.0, 100.0), vec2(1400.0, 900.0)] {
        h.size = size;
        h.frame(vec![]);
    }
    let project = h.project().clone();
    assert!(
        h.studio.status.is_none(),
        "{:?}",
        h.studio.status.as_ref().map(|s| &s.text)
    );
    drop(h);
    assert_eq!(fixture.open().project, project);
}

#[test]
fn camera_placement_stage_drag_and_inspector_overrides_survive_undo_and_reopen() {
    let fixture = Fixture::recorded_camera();
    let mut studio = Studio::open_in(fixture.video.0.clone(), &fixture.root).unwrap();
    studio.section = Section::Camera;
    let ctx = egui::Context::default();
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1100., 800.));
    let stage = Rect::from_min_max(pos2(360., 0.), area.max);
    let canvas = stage::fit(stage, &studio.stage.layout(&studio.doc));
    // Show just the two camera controls. The playhead is after the move.
    let draw = |studio: &mut Studio, events| {
        ctx.run(
            RawInput {
                screen_rect: Some(area),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        studio
                            .show_inspector(ui, Rect::from_min_size(Pos2::ZERO, vec2(360., 800.)));
                        studio
                            .stage
                            .show(ui, stage, &mut studio.doc, None, false, Some(1.2));
                    });
            },
        )
    };
    let gesture = |studio: &mut Studio, from, to| {
        let mouse = |pos, pressed| Input::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        draw(studio, vec![Input::PointerMoved(from)]);
        draw(studio, vec![mouse(from, true)]);
        draw(studio, vec![Input::PointerMoved(to)]);
        draw(studio, vec![mouse(to, false)]);
        studio.doc.settle();
    };
    draw(&mut studio, vec![]);
    let response = draw(&mut studio, vec![]);
    let label = |name: &str| {
        response
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t.pos),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing control {name}"))
    };
    let original = label(&tr("Original")) + vec2(10., 7.);
    let slider = label(&tr("Size")) + vec2(190., 29.);
    let grid = response
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.size() == vec2(171., 96.) => Some(r.rect),
            _ => None,
        })
        .unwrap();
    assert!(studio.doc.project.look.camera.follows_recording);
    let current = canvas.min + canvas.size() * vec2(0.8, 0.75);
    let old = canvas.min + canvas.size() * vec2(0.2, 0.25);
    let new = canvas.min + canvas.size() * vec2(0.8, 0.2);
    gesture(&mut studio, old, new);
    gesture(&mut studio, current, current);
    assert!(
        studio.doc.project.look.camera.follows_recording,
        "a click keeps recorded motion"
    );
    gesture(&mut studio, current, new);
    assert!(!studio.doc.project.look.camera.follows_recording);
    assert_eq!(studio.doc.project.look.camera.position, Position::TopRight);
    studio.doc.undo();
    assert!(studio.doc.project.look.camera.follows_recording);

    gesture(&mut studio, slider, slider);
    assert!(!studio.doc.project.look.camera.follows_recording);
    assert!(studio.doc.project.look.camera.size > 0.4);
    gesture(&mut studio, original, original);
    assert!(studio.doc.project.look.camera.follows_recording);
    gesture(&mut studio, grid.center(), grid.center());
    assert!(!studio.doc.project.look.camera.follows_recording);
    assert_eq!(studio.doc.project.look.camera.position, Position::Center);
    let camera = studio.doc.project.look.camera.clone();
    drop(studio);
    let restored = fixture.open();
    assert_eq!(restored.project.look.camera, camera);
    assert!(
        restored
            .source
            .telemetry
            .camera_track(&restored.project)
            .is_some()
    );
}

#[test]
fn studio_localizes_controls_and_preserves_user_content() {
    // Language selection is process-wide. Keep every other Studio test on
    // its original system language while exercising all supported catalogs.
    const ISOLATED: &str = "WINSHOT_TEST_STUDIO_LOCALES";
    if std::env::var_os(ISOLATED).is_none() {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let run = command
            .env(ISOLATED, "1")
            .args([
                "--exact",
                "ui::tests::studio_localizes_controls_and_preserves_user_content",
                "--nocapture",
            ])
            .output()
            .unwrap();
        assert!(
            run.status.success() && String::from_utf8_lossy(&run.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        return;
    }

    let fixture = Fixture::recorded_camera();
    let mut studio = Studio::open_in(fixture.video.0.clone(), &fixture.root).unwrap();
    studio.title = "Finder · macshot · ⌘C".into();
    studio.section = Section::Camera;
    studio.doc.project.texts.push(Text {
        text: "Save".into(),
        end_time: 2.,
        ..Default::default()
    });
    studio.doc.project.captions.push(Caption {
        text: "Delete".into(),
        end_time: 2.,
        ..Default::default()
    });
    let saved = studio.doc.project.clone();
    let path = Path::new("Finder · macshot · ⌘C.mp4");
    for &(locale, _) in winshot_resources::LANGUAGES {
        winshot_resources::select_language(locale);
        let ctx = egui::Context::default();
        let status = saved_to(path);
        assert!(
            status.contains("Finder · macshot · ⌘C.mp4"),
            "{locale}: {status}"
        );
        for key in [
            "Captions are transcribed on this Mac. Nothing is uploaded.",
            "On-device speech recognition isn't available for your language on this Mac.",
        ] {
            let detail = crate::captions::device_text(key);
            assert!(
                !detail.contains("Mac") && !detail.contains("במק הזה"),
                "{locale}: {detail}"
            );
        }
        if locale == "de" {
            assert_eq!(tr("Camera"), "Kamera");
            assert_eq!(
                tr_format("Added %d captions", &[3.into()]),
                "3 Untertitel hinzugefügt"
            );
            assert_eq!(status, "Gesichert in Finder · macshot · ⌘C.mp4");
        }
        studio.say(status);
        studio.export_panel = true;
        let mut draw = || {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 1040.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            apply(ui);
                            studio.show_inspector(
                                ui,
                                Rect::from_min_max(pos2(0., 52.), pos2(360., 690.)),
                            );
                            studio.show_stage_bar(
                                ui,
                                Rect::from_min_max(pos2(360., 52.), pos2(1200., 96.)),
                            );
                            studio.show_transport(
                                ui,
                                Rect::from_min_max(pos2(0., 690.), pos2(1200., 740.)),
                            );
                            studio.show_timeline(
                                ui,
                                Rect::from_min_max(pos2(0., 740.), pos2(1200., 1040.)),
                                None,
                            );
                            studio.show_top_bar(
                                ui,
                                Rect::from_min_max(Pos2::ZERO, pos2(1200., 52.)),
                                true,
                            );
                        });
                },
            )
        };
        draw();
        let output = draw();
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| {
                let egui::Shape::Text(t) = &s.shape else {
                    return None;
                };
                Some((t.galley.text(), t.galley.rect.translate(t.pos.to_vec2())))
            })
            .collect();
        for key in [
            "Camera",
            "Show camera",
            "Export",
            "Resolution",
            "Save",
            "Double-click to add a zoom",
        ] {
            let expected = tr(key);
            assert!(
                texts.iter().any(|(label, _)| *label == expected),
                "{locale}: missing {key}: {texts:?}"
            );
        }
        for value in ["Save", "Delete"] {
            assert!(
                texts.iter().any(|(s, r)| *s == value && r.top() > 740.),
                "{locale}: {value}"
            );
        }
        let header: Vec<_> = texts.iter().filter(|(_, r)| r.top() < 52.).collect();
        assert!(
            header.iter().any(|(s, _)| *s == studio.title),
            "{locale}: {header:?}"
        );
        for (i, (name, r)) in header.iter().enumerate() {
            for (other, t) in &header[i + 1..] {
                assert!(
                    !r.shrink(1.).intersects(t.shrink(1.)),
                    "{locale}: {name} overlaps {other}"
                );
            }
        }
        assert_eq!(studio.doc.project, saved);
    }
}

#[test]
fn a_message_is_beside_the_buttons() {
    let fixture = Fixture::new(1);
    let mut studio = Studio::open_in(fixture.video.0.clone(), &fixture.root).unwrap();
    for message in ["Copied to clipboard!", &"A long message. ".repeat(20)] {
        for width in [900., 1209., 1900.] {
            studio.say(message);
            let ctx = egui::Context::default();
            let mut draw = || {
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, 52.));
                let input = RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                ctx.run(input, |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            apply(ui);
                            studio.show_top_bar(ui, screen, true);
                        });
                })
            };
            draw();
            let output = draw();
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        let text = t
                            .galley
                            .rows
                            .iter()
                            .map(|row| row.text())
                            .collect::<String>();
                        Some((text, t.galley.rect.translate(t.pos.to_vec2())))
                    }
                    _ => None,
                })
                .collect();
            let find = |start: &str| {
                let found = texts.iter().find(|(text, _)| text.starts_with(start));
                found.unwrap_or_else(|| panic!("no {start} in {texts:?}")).1
            };
            let (shown, copy) = (find(&message[..5]), find("Copy"));
            assert!(
                shown.right() < copy.left() - 20. && shown.left() > 84.,
                "{width}: {shown:?} {copy:?}"
            );
        }
    }
}

/// Writes pictures of the editor to the directory in WINSHOT_STUDIO_SNAPSHOTS, to look at.
#[test]
#[ignore = "only writes pictures"]
fn snapshots() {
    let Some(to) = std::env::var_os("WINSHOT_STUDIO_SNAPSHOTS").map(PathBuf::from) else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("winshot-studio-shots-{}", Id::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let started = Instant::now();
    let video = folder.join("Recording 2026-11-01 at 21-37-52.mp4");
    let make = |source: &str, seconds: &str, path: &Path| {
        let mut command = crate::media::ffmpeg();
        command
            .args([
                "-f",
                "lavfi",
                "-i",
                source,
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo",
            ])
            .args([
                "-t",
                seconds,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(crate::media::file_arg(path));
        crate::media::Process::spawn(command)
            .unwrap()
            .finish(&crate::media::testing::NEVER)
            .unwrap();
    };
    make("testsrc2=s=1556x942:r=30", "16.43", &video);
    make(
        "mandelbrot=s=320x240:r=30",
        "16.43",
        &video.with_extension("camera.mp4"),
    );
    let cursor: Vec<_> = (0..160)
        .map(|i| {
            let a = i as f64 / 14.0;
            serde_json::json!({ "ms": i * 100, "x": 700.0 + 420.0 * a.cos(), "y": 460.0 + 260.0 * (a * 1.7).sin(), "click": i % 27 == 20 })
        })
        .collect();
    let keys = serde_json::json!([{ "ms": 1500, "label": "Ctrl+Shift+S" }]);
    let sidecar = serde_json::json!({ "cursor": cursor, "keys": keys });
    std::fs::write(
        crate::telemetry::Telemetry::path(&video),
        sidecar.to_string(),
    )
    .unwrap();

    let mut h = Harness::open(video, &folder.join("projects"));
    h.size = vec2(1680.0, 1080.0);
    // Exercise the very same nine segments used by the original Windows
    // RenderStudio fixture. The source picture and camera remain synthetic.
    h.studio.doc.project =
        Project::decode(include_bytes!("../../tests/fixtures/wpf-v1.project.json")).unwrap();
    h.wait("everything to load", |s| {
        s.track.is_some()
            && s.families.len() > 1
            && s.timeline.thumbnails.iter().filter(|t| t.is_some()).count() > 14
    });
    let shoot = |h: &mut Harness, name: &str| {
        let start = Instant::now();
        // Time for the preview to settle, animations to finish and swatches to load.
        while start.elapsed().as_millis() < 700 {
            h.frame(vec![]);
            std::thread::sleep(Duration::from_millis(5));
        }
        // A software decode can take longer than the UI animation on a busy
        // machine. Wait for this edit's frame before painting its handles.
        h.studio.player.as_ref().unwrap().wait_for_picture();
        let shapes = h.frame(vec![]);
        h.screen
            .paint(&shapes, h.size)
            .save(&to.join(format!("{name}.png")));
    };
    h.studio.seek(1.96);
    shoot(&mut h, "background");
    for (section, _, name) in &Section::ALL[1..] {
        h.studio.section = *section;
        shoot(&mut h, &name.to_lowercase());
    }
    h.studio.seek(6.5);
    h.studio.doc.selection = Some(Selection::Text(h.project().texts[0].id));
    shoot(&mut h, "text");
    h.studio.seek(12.0);
    h.studio.doc.selection = Some(Selection::Zoom(h.project().zooms[1].id));
    shoot(&mut h, "zoom-item");
    h.studio.doc.selection = Some(Selection::Censor(h.project().censors[0].id));
    shoot(&mut h, "blur");
    for (selected, label) in [
        (Selection::Cut(h.project().cuts[0].id), "selected-cut"),
        (Selection::Speed(h.project().speeds[0].id), "selected-speed"),
        (
            Selection::Freeze(h.project().freezes[0].id),
            "selected-freeze",
        ),
        (
            Selection::Caption(h.project().captions[0].id),
            "selected-caption",
        ),
    ] {
        h.studio.doc.selection = Some(selected);
        shoot(&mut h, label);
    }
    h.studio.doc.selection = None;
    shoot(&mut h, "zoomed");
    h.studio.export_panel = true;
    h.studio.timeline.fit();
    h.key(Key::Home, Modifiers::NONE);
    shoot(&mut h, "export");
    h.studio.export_panel = false;
    h.studio.stage.cropping = true;
    shoot(&mut h, "crop");
    h.size = vec2(980.0, 640.0);
    shoot(&mut h, "crop-small");
    drop(h);
    // The preview's thread can hold its files for a moment longer.
    while std::fs::remove_dir_all(&folder).is_err() && started.elapsed().as_secs() < 60 {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A small software renderer for egui's triangles.
mod snapshot {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    pub struct Screen {
        textures: HashMap<egui::TextureId, egui::ColorImage>,
    }

    impl Screen {
        pub fn update(&mut self, delta: &egui::TexturesDelta) {
            for (id, change) in &delta.set {
                let egui::ImageData::Color(image) = &change.image;
                match (change.pos, self.textures.get_mut(id)) {
                    (Some([x, y]), Some(texture)) => {
                        for row in 0..image.height() {
                            let to = (y + row) * texture.width() + x;
                            let from = row * image.width();
                            texture.pixels[to..to + image.width()]
                                .copy_from_slice(&image.pixels[from..from + image.width()]);
                        }
                    }
                    _ => {
                        self.textures.insert(*id, (**image).clone());
                    }
                }
            }
        }

        pub fn paint(&self, shapes: &[egui::ClippedPrimitive], size: egui::Vec2) -> Image {
            let (w, h) = (size.x as usize, size.y as usize);
            let mut out = Image::new(w, h);
            for shape in shapes {
                let egui::epaint::Primitive::Mesh(mesh) = &shape.primitive else {
                    continue;
                };
                let Some(texture) = self.textures.get(&mesh.texture_id) else {
                    continue;
                };
                for t in mesh.indices.chunks_exact(3) {
                    let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
                    let cross = |p: Pos2, q: Pos2, r: Pos2| {
                        (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x)
                    };
                    let whole = cross(a.pos, b.pos, c.pos);
                    let bounds =
                        Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(shape.clip_rect);
                    if whole == 0.0 || !bounds.is_positive() {
                        continue;
                    }
                    for y in bounds.top().floor() as usize..(bounds.bottom().ceil() as usize).min(h)
                    {
                        for x in
                            bounds.left().floor() as usize..(bounds.right().ceil() as usize).min(w)
                        {
                            let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
                            let k = [
                                cross(b.pos, c.pos, p),
                                cross(c.pos, a.pos, p),
                                cross(a.pos, b.pos, p),
                            ]
                            .map(|v| v / whole);
                            // Shared edges belong to one triangle only, or they would show as lines.
                            if k[0] < 0.0
                                || k[1] < 0.0
                                || k[2] <= 0.0
                                || !shape.clip_rect.contains(p)
                            {
                                continue;
                            }
                            let blend = |f: fn(&egui::epaint::Vertex) -> f32| {
                                f(&a) * k[0] + f(&b) * k[1] + f(&c) * k[2]
                            };
                            let [tw, th] = texture.size.map(|v| v as f32);
                            let texel =
                                sample(texture, blend(|v| v.uv.x) * tw, blend(|v| v.uv.y) * th);
                            let tint = [
                                blend(|v| v.color.r() as f32),
                                blend(|v| v.color.g() as f32),
                                blend(|v| v.color.b() as f32),
                                blend(|v| v.color.a() as f32),
                            ];
                            let i = (y * w + x) * 4;
                            let keep = 1.0 - texel[3] * tint[3] / 255.0 / 255.0;
                            for c in 0..4 {
                                let value =
                                    texel[c] * tint[c] / 255.0 + out.px[i + c] as f32 * keep;
                                out.px[i + c] = (value + 0.5).min(255.0) as u8;
                            }
                        }
                    }
                }
            }
            out
        }
    }

    fn sample(texture: &egui::ColorImage, x: f32, y: f32) -> [f32; 4] {
        let [w, h] = texture.size;
        let (x, y) = (
            (x - 0.5).clamp(0.0, (w - 1) as f32),
            (y - 0.5).clamp(0.0, (h - 1) as f32),
        );
        let (x0, y0) = (x as usize, y as usize);
        let at = |x: usize, y: usize| {
            texture.pixels[y.min(h - 1) * w + x.min(w - 1)]
                .to_array()
                .map(|v| v as f32)
        };
        let (a, b, c, d) = (
            at(x0, y0),
            at(x0 + 1, y0),
            at(x0, y0 + 1),
            at(x0 + 1, y0 + 1),
        );
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            top + (c[i] + (d[i] - c[i]) * fx - top) * fy
        })
    }
}
