use super::*;
use crate::preferences::Paths;
use image::Rgba;
use std::time::Instant;
use winshot_canvas::{Annotation, CensorMode, Color, Tool, pt};

fn marked_document() -> Result<Document> {
    let image = RgbaImage::from_pixel(160, 108, Rgba([40, 140, 210, 255]));
    let mut doc = Document::capture(image, 1.5, Source::default(), &Prefs::default())?;
    doc.canvas.add(Annotation::new(
        Tool::Arrow,
        pt(8., 10.),
        pt(60., 20.),
        Color::RED,
        4.,
    ));
    let mut mask = Annotation::new(Tool::Pixelate, pt(10., 35.), pt(80., 60.), Color::BLACK, 3.);
    mask.censor_mode = CensorMode::Solid;
    doc.canvas.add(mask);
    doc.effects.saturation = 0.;
    doc.adjust()?;
    Ok(doc)
}

#[test]
fn document_copy_and_paste_require_control_without_shift_or_alt() -> Result<()> {
    use egui::{Context, Event, Modifiers, RawInput};
    let mut prefs = Prefs::default();
    ToolAction::Copy.set_key(&mut prefs, "c");
    let mut doc = marked_document()?;
    for overlay in [false, true] {
        let ctx = Context::default();
        let control = Modifiers::CTRL | Modifiers::COMMAND;
        for (key, modifiers, expected) in [
            (Key::C, control, Some(Edit::Output(Output::Copy))),
            (Key::V, control, Some(Edit::Paste)),
            (Key::C, control | Modifiers::SHIFT, None),
            (Key::V, control | Modifiers::ALT, None),
            (Key::Insert, control, None),
            (Key::Insert, Modifiers::SHIFT, None),
            (Key::Delete, Modifiers::SHIFT, None),
        ] {
            let mut command = None;
            let _ = ctx.run(
                RawInput {
                    events: vec![Event::Key {
                        key,
                        physical_key: Some(key),
                        modifiers,
                        pressed: true,
                        repeat: false,
                    }],
                    // A key and modifier release can arrive in the same frame.
                    modifiers: Modifiers::NONE,
                    ..Default::default()
                },
                |ctx| command = doc.keys(ctx, overlay, &prefs),
            );
            assert_eq!(command, expected, "{key:?} {modifiers:?}");
        }
    }
    Ok(())
}

#[test]
fn escape_during_ocr_closes_the_capture_but_only_stops_ocr_in_the_editor() -> Result<()> {
    let prefs = Prefs::default();
    let mut doc = marked_document()?;
    doc.pending = Some(Pending {
        key: doc.canvas.base_id(),
        message: RECOGNIZING_TEXT,
        task: Task::start(|| anyhow::bail!("OCR input is simulated")),
    });
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        assert_eq!(doc.keys(ctx, true, &prefs), Some(Edit::Close));
        assert!(doc.recognizing_text());
        assert_eq!(doc.keys(ctx, false, &prefs), None);
        assert!(!doc.busy());
    });
    Ok(())
}

#[test]
fn copy_guard_uses_a_tracked_primary_release_in_event_order() {
    let mut guard = CopyGuard::default();
    let p = egui::Pos2::ZERO;
    guard.track(&[CopyInput::Primary(p, false), CopyInput::Copy], 0., |_| {
        true
    });
    assert!(!guard.blocked);
    guard.track(
        &[
            CopyInput::Primary(p, true),
            CopyInput::Copy,
            CopyInput::Primary(p, false),
        ],
        1.,
        |_| true,
    );
    assert!(!guard.blocked, "copy preceded the release");
    guard.track(&[CopyInput::Copy], 1.249, |_| true);
    assert!(guard.blocked);
    guard.track(&[CopyInput::Copy], 1.25, |_| true);
    assert!(!guard.blocked);
    guard.track(
        &[
            CopyInput::Primary(p, true),
            CopyInput::Primary(p, false),
            CopyInput::Copy,
        ],
        2.,
        |_| false,
    );
    assert!(!guard.blocked, "the canvas did not own the press");
}

#[test]
fn output_adjusts_the_complete_selection_once_and_ocr_still_sees_censors() -> Result<()> {
    let mut doc = marked_document()?;
    let raw = doc.raw_composite();
    assert_ne!(raw[(56, 66)], doc.canvas.base()[(56, 66)]);
    assert!(raw.pixels().any(|p| p[0] > 200 && p[1] < 100));
    let project = doc.project()?;
    assert_eq!(project.composite(), &doc.effects.adjust(&raw));
    assert!(
        project
            .composite()
            .pixels()
            .all(|p| p[0] == p[1] && p[1] == p[2])
    );
    assert_eq!(project.image, *doc.canvas.base());
    let mut reopened = Document::from_project(
        Project::from_bytes(&project.to_bytes()?)?,
        &Prefs::default(),
        true,
    )?;
    assert_eq!(reopened.raw_composite(), raw);
    assert_eq!(reopened.project()?.composite(), project.composite());
    doc.effects.beautify = Some(Beautify::default());
    assert_eq!(doc.removal_input(false)?, raw);
    assert_eq!(&doc.removal_input(true)?, doc.project()?.composite());
    assert_ne!(doc.removal_input(true)?.dimensions(), raw.dimensions());
    Ok(())
}

fn finish(doc: &mut Document, host: &mut Host, task: Task<Change>) -> Result<Option<Completion>> {
    doc.pending = Some(Pending {
        key: doc.canvas.base_id(),
        task,
        message: "Remove Background",
    });
    let ctx = egui::Context::default();
    let until = Instant::now() + Duration::from_secs(5);
    let mut result = Ok(None);
    while doc.busy() {
        let _ = ctx.run(Default::default(), |ctx| {
            result = doc.update(ctx, host, true)
        });
        if result.is_err() || !doc.busy() {
            break;
        }
        ensure!(Instant::now() < until, "Task did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    result
}

#[test]
fn removal_creates_an_independent_flat_result_and_ocr_failure_preserves_edits() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let mut host = Host::create(Paths::isolated(folder.path()), Prefs::default(), true)?;
    let mut doc = marked_document()?;
    doc.saved();
    let original = doc.project()?;
    let cutout = RgbaImage::from_pixel(90, 80, Rgba([153, 72, 90, 219]));
    let worker = cutout.clone();
    let done = finish(
        &mut doc,
        &mut host,
        Task::start(move || Ok(Change::Background(worker))),
    )?;
    let Some(Completion::Background(result)) = done else {
        panic!("Missing cutout");
    };
    assert_eq!(result.composite(), &cutout);
    assert_eq!(result.scale, 1.5);
    assert!(!result.has_edits() && result.flattened.is_none());
    assert!(
        finish(
            &mut doc,
            &mut host,
            Task::start(|| anyhow::bail!("OCR failed"))
        )
        .is_err()
    );
    assert!(!doc.busy() && !doc.dirty());
    assert_eq!(doc.project()?.composite(), original.composite());
    assert_eq!(doc.project()?.annotations, original.annotations);
    assert_eq!(*doc.canvas.base(), original.image);
    Ok(())
}
