//! Offline regression checks. All input is synthetic. This path bypasses the
//! tray, hotkeys, network, login registration and the user's app data.
use crate::host::raster;
#[cfg(test)]
mod parity;
#[cfg(test)]
mod sidecar;
use crate::{
    capture::Overlay,
    document::Document,
    editor::Editor,
    host::{Flow, Host, Layout, Role, View},
    platform::desktop::Region,
    preferences::{Paths, Prefs},
    settings::Settings,
    style,
};
use anyhow::{Context, Result, ensure};
use egui::{self, Event, Key, Modifiers, Pos2, Rect, pos2, vec2};
use image::{Rgba, RgbaImage};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use winshot_canvas::{Annotation, CensorMode, Color, Tool, pt};
use winshot_storage::Project;

fn example(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        let u = x as f32 / w as f32;
        let v = y as f32 / h as f32;
        let dist = ((u - 0.72).powi(2) + (v - 0.27).powi(2)).sqrt();
        let glow = (1. - dist * 1.7).max(0.);
        Rgba([
            (32. + 128. * u + 72. * glow) as u8,
            (66. + 75. * (1. - v) + 70. * glow) as u8,
            (104. + 128. * (1. - u) + 38. * glow) as u8,
            255,
        ])
    })
}

fn sample(prefs: &Prefs) -> Result<Project> {
    let img = example(720, 420);
    let mut doc = Document::from_project(Project::new(img), prefs, true)?;
    doc.canvas.add(Annotation::new(
        Tool::Arrow,
        pt(140., 132.),
        pt(316., 208.),
        Color::RED,
        5.,
    ));
    let mut redaction = Annotation::new(
        Tool::Pixelate,
        pt(320., 178.),
        pt(493., 235.),
        Color::BLACK,
        3.,
    );
    redaction.censor_mode = CensorMode::Solid;
    doc.canvas.add(redaction);
    let mut number = Annotation::new(Tool::Number, pt(115., 120.), pt(115., 120.), Color::RED, 4.);
    number.number = Some(1);
    doc.canvas.add(number);
    doc.project()
}
fn inputs(size: [u32; 2], frame: u32, events: Vec<Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(size[0] as f32, size[1] as f32),
        )),
        time: Some(frame as f64 / 60.),
        max_texture_side: Some(8192),
        events,
        ..Default::default()
    }
}
fn drag(a: Pos2, b: Pos2) -> Vec<Vec<Event>> {
    let mouse = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    vec![
        vec![Event::PointerMoved(a)],
        vec![mouse(a, true)],
        vec![Event::PointerMoved(b)],
        vec![mouse(b, false)],
        vec![],
    ]
}
fn key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}
fn scene(
    app: &mut Host,
    view: &mut dyn View,
    size: [u32; 2],
    file: &Path,
    events: Vec<Vec<Event>>,
) -> Result<()> {
    let ctx = egui::Context::default();
    style::apply(&ctx);
    let mut frames = vec![vec![]; 3];
    frames.extend(events);
    frames.extend([vec![], vec![]]);
    let n = frames.len();
    let mut renderer = raster::Raster::default();
    for (idx, events) in frames.into_iter().enumerate() {
        let mut flow = Ok(Flow::Keep);
        let output = ctx.run(inputs(size, idx as u32, events), |ctx| {
            flow = view.show(ctx, app);
        });
        ensure!(flow? == Flow::Keep, "The view exited before rendering");
        ensure!(
            !output.shapes.is_empty(),
            "The view did not draw any content"
        );
        if let Some(image) = renderer.frame(&ctx, output, size, idx + 1 == n)? {
            image.save(file)?;
        }
    }
    Ok(())
}

/// Use our own Settings window as a repeatable capture target. This also
/// checks that switching tools preserves existing marks on a nonuniform base.
fn walkthrough(host: &mut Host, dir: &Path) -> Result<()> {
    let settings = image::open(dir.join("settings.png"))?.into_rgba8();
    let mut desktop = example(1280, 862);
    let bounds = Region::new(290, 84, settings.width(), settings.height());
    image::imageops::overlay(&mut desktop, &settings, bounds.x.into(), bounds.y.into());
    let mut overlay = Overlay::fixture(desktop, Some(bounds), &host.prefs);
    let mut events = vec![vec![key(Key::A)]];
    events.extend(drag(pos2(821., 308.), pos2(630., 275.)));
    events.extend(drag(pos2(831., 603.), pos2(661., 650.)));
    events.push(vec![key(Key::N)]);
    events.extend(drag(pos2(836., 311.), pos2(836., 311.)));
    events.extend(drag(pos2(846., 599.), pos2(846., 599.)));
    scene(
        host,
        &mut overlay,
        [1280, 862],
        &dir.join("walkthrough.png"),
        events,
    )?;
    let project = overlay.fixture_result()?;
    ensure!(
        project.image == settings,
        "Selection changed the captured pixels"
    );
    ensure!(
        project.annotations.as_array().is_some_and(|a| a.len() == 4),
        "Tool switching lost a mark"
    );
    Ok(())
}

fn check(dir: &Path, windows: bool) -> Result<()> {
    let data = tempfile::tempdir()?;
    let mut prefs = Prefs::default();
    prefs.set("appLanguage", "en");
    prefs.set("boundarySnapEnabled", false);
    prefs.set("playCopySound", false);
    prefs.set("showFloatingThumbnail", false);
    let mut host = Host::create(Paths::isolated(data.path()), prefs, true)?;
    let project = sample(&host.prefs)?;
    ensure!(
        project.image.get_pixel(350, 200) != project.composite().get_pixel(350, 200),
        "Redaction had no effect"
    );
    let path = dir.join("editable.winshot");
    project.save(&path)?;
    let loaded = Project::open(path)?;
    let mut document = Document::from_project(loaded, &host.prefs, true)?;
    ensure!(
        !document.fallback && document.canvas.annotations().count() == 3,
        "Annotations did not survive the project round trip"
    );
    let saved = document.project()?;
    ensure!(
        saved.composite() == project.composite(),
        "The exported content changed on reopen"
    );
    saved.composite().save(dir.join("export.png"))?;
    let id = host.history.save(&saved, None, 5, true)?;
    ensure!(
        host.history.load(&id)?.composite() == saved.composite(),
        "History preview mismatch"
    );
    let mut selection = Overlay::fixture(example(1280, 800), None, &host.prefs);
    scene(
        &mut host,
        &mut selection,
        [1280, 800],
        &dir.join("selection.png"),
        vec![],
    )?;
    let mut overlay = Overlay::fixture(example(1280, 800), None, &host.prefs);
    let mut events = drag(pos2(214., 119.), pos2(1020., 618.));
    events.extend([vec![], vec![key(Key::A)]]);
    events.extend(drag(pos2(470., 295.), pos2(714., 414.)));
    scene(
        &mut host,
        &mut overlay,
        [1280, 800],
        &dir.join("capture.png"),
        events,
    )?;
    let snapshot = image::open(dir.join("capture.png"))?.into_rgba8();
    ensure!(
        snapshot.get_pixel(40, 40)[2] > 80,
        "Frozen desktop texture was lost"
    );
    let annotated = overlay.fixture_result()?;
    ensure!(
        annotated.image.dimensions() == (806, 499),
        "The selected pixel bounds changed"
    );
    ensure!(
        annotated
            .annotations
            .as_array()
            .is_some_and(|a| a.len() == 1)
            && annotated.flattened.is_some(),
        "The arrow tool did not create an editable annotation"
    );
    // A camera-enabled preference must never start a stream on its own.
    host.prefs.set("recordWebcam", true);
    let mut recording = Overlay::fixture(
        example(1060, 720),
        Some(Region::new(135, 72, 790, 515)),
        &host.prefs,
    );
    recording.fixture_recording();
    scene(
        &mut host,
        &mut recording,
        [1060, 720],
        &dir.join("recording.png"),
        vec![],
    )?;
    host.prefs.remove("recordWebcam");
    let mut styled = Document::from_project(annotated, &host.prefs, true)?;
    styled.effects.beautify = Some(winshot_imaging::Beautify {
        corner_radius: 32.,
        ..Default::default()
    });
    styled.effects.invert = true;
    let mut framed = Editor::new(styled, None, None, false);
    scene(
        &mut host,
        &mut framed,
        [1024, 670],
        &dir.join("frame.png"),
        vec![],
    )?;
    let compact = Document::from_project(saved, &host.prefs, true)?;
    scene(
        &mut host,
        &mut Editor::new(compact, None, None, false),
        [600, 400],
        &dir.join("editor-compact.png"),
        vec![],
    )?;
    let mut editor = Editor::new(document, Some(id), None, false);
    scene(
        &mut host,
        &mut editor,
        [1120, 730],
        &dir.join("editor.png"),
        vec![],
    )?;
    let mut settings = Settings::default();
    scene(
        &mut host,
        &mut settings,
        [700, 640],
        &dir.join("settings.png"),
        vec![],
    )?;
    walkthrough(&mut host, dir)?;
    if windows {
        native_windows(&mut host)?;
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    let output = args
        .first()
        .filter(|s| !s.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("Winshot/selftest"));
    fs::create_dir_all(&output)?;
    let windows = args.iter().any(|s| s == "--windows");
    let result = check(&output, windows);
    let status = serde_json::json!({
        "passed":result.is_ok(),"windows":windows,
        "error":result.as_ref().err().map(|e|format!("{e:#}")),
        "version":crate::host::VERSION
    });
    fs::write(
        output.join("result.json"),
        serde_json::to_vec_pretty(&status)?,
    )?;
    result
}

/// Exercise repeated native event loop sessions on Windows without
/// bringing a window to the foreground or creating any tray shortcuts.
fn native_windows(host: &mut Host) -> Result<()> {
    use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsWindow};
    struct Probe {
        frames: Rc<Cell<u32>>,
        hwnd: Rc<Cell<HWND>>,
        inner: Box<dyn View>,
    }
    impl View for Probe {
        fn layout(&self) -> Layout {
            let mut layout = Layout::float(
                Role::Editor,
                "Winshot · Self-test",
                Region::new(-16000, -16000, 800, 600),
                false,
            );
            layout.builder = layout.builder.with_mouse_passthrough(true);
            layout
        }
        fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
            if !host.current_hwnd.is_null() {
                self.hwnd.set(host.current_hwnd);
            }
            self.frames.set(self.frames.get() + 1);
            self.inner.show(ctx, host)?;
            ctx.request_repaint_after(Duration::from_millis(20));
            Ok(if self.frames.get() >= 6 {
                Flow::Close
            } else {
                Flow::Keep
            })
        }
    }
    for i in 0..2 {
        let frames = Rc::new(Cell::new(0));
        let hwnd = Rc::new(Cell::new(std::ptr::null_mut()));
        let inner: Box<dyn View> = if i == 0 {
            Box::new(Settings::default())
        } else {
            Box::new(Overlay::fixture(
                example(800, 600),
                Some(Region::new(120, 90, 490, 330)),
                &host.prefs,
            ))
        };
        host.open(Probe {
            frames: frames.clone(),
            hwnd: hwnd.clone(),
            inner,
        });
        host.session().context("Native UI session failed")?;
        ensure!(
            !hwnd.get().is_null() && frames.get() >= 6 && !host.has(Role::Editor),
            "Native view lifecycle failed in session {i}"
        );
        ensure!(
            unsafe { IsWindow(hwnd.get()) } == 0,
            "A closed window is still open after session {i}"
        );
    }
    // Verify that the native presenter accepts both interactive HUDs and
    // click-through countdowns, including positions updated after first draw.
    struct AlphaProbe {
        pass_through: bool,
        frames: Rc<Cell<u32>>,
        verified: Rc<Cell<bool>>,
    }
    impl View for AlphaProbe {
        fn layout(&self) -> Layout {
            let mut spec = crate::capture::countdown_layout(
                Region::new(-16000, -16000, 140, 140),
                1.,
                self.pass_through,
            );
            spec.active = false;
            spec.builder = spec.builder.with_active(false);
            spec
        }
        fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
            use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::*};
            self.frames.set(self.frames.get() + 1);
            let hwnd = host.current_hwnd;
            let desired = Region::new(-15850, -15850, 140, 140);
            if self.frames.get() == 2 {
                crate::platform::position(hwnd, desired, false, true);
            }
            if self.frames.get() >= 5 {
                let mut rect = RECT::default();
                let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
                self.verified.set(
                    style & WS_EX_LAYERED != 0
                        && (style & WS_EX_TRANSPARENT != 0) == self.pass_through
                        && unsafe { GetWindowRect(hwnd, &mut rect) } != 0
                        && Region::from_rect(rect) == desired,
                );
                return Ok(Flow::Close);
            }
            ctx.layer_painter(egui::LayerId::background())
                .circle_filled(
                    ctx.content_rect().center(),
                    60.,
                    egui::Color32::from_black_alpha(179),
                );
            ctx.request_repaint_after(Duration::from_millis(20));
            Ok(Flow::Keep)
        }
    }
    for pass_through in [true, false] {
        let frames = Rc::new(Cell::new(0));
        let verified = Rc::new(Cell::new(false));
        host.open(AlphaProbe {
            pass_through,
            frames: frames.clone(),
            verified: verified.clone(),
        });
        host.session()
            .context("Native layered window session failed")?;
        ensure!(
            verified.get() && frames.get() >= 5 && !host.has(Role::Countdown),
            "Layered window did not preserve its position or input mode (passthrough={pass_through})"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wpf_project_and_history_remain_editable_after_a_rust_save() -> Result<()> {
        let prefs = Prefs::default();
        let project =
            Project::from_bytes(include_bytes!("../tests/fixtures/wpf-annotations.winshot"))?;
        let raw = project.image.clone();
        let mut doc = Document::from_project(project, &prefs, true)?;
        ensure!(
            !doc.fallback && doc.canvas.annotations().count() == 30,
            "WPF layers were flattened"
        );
        assert!(doc.canvas.calibration().is_some());
        assert!(doc.canvas.has_translation());
        assert!((doc.effects.brightness - 0.07).abs() < 0.0001);
        let original = doc.canvas.annotations_json()?;
        doc.canvas.add(Annotation::new(
            Tool::Arrow,
            pt(11., 22.),
            pt(36., 47.),
            Color::RED,
            2.,
        ));
        let edited = doc.project()?;
        let folder = tempfile::tempdir()?;
        let history = winshot_storage::History::open(folder.path())?;
        let id = history.save(&edited, None, 4, true)?;
        for saved in [
            history.load(&id)?,
            Project::from_bytes(&edited.to_bytes()?)?,
        ] {
            let mut reopened = Document::from_project(saved, &prefs, true)?;
            assert!(!reopened.fallback);
            assert_eq!(reopened.canvas.annotations().count(), 31);
            assert_eq!(reopened.canvas.base(), &raw);
            assert_eq!(reopened.canvas.calibration(), doc.canvas.calibration());
            assert_eq!(reopened.project()?.composite(), edited.composite());
            reopened.canvas.undo();
            let undone = reopened.canvas.annotations_json()?;
            for i in 0..30 {
                assert!(
                    undone[i] == original[i],
                    "Layer {i} changed during save and undo"
                );
            }
            assert_eq!(reopened.canvas.annotations().count(), 30);
        }
        Ok(())
    }

    #[test]
    fn project_shortcuts_are_specific_to_the_editor() {
        use crate::{document::Edit, output::Output};
        let prefs = Prefs::default();
        let mut doc =
            Document::from_project(Project::new(example(120, 100)), &prefs, true).unwrap();
        let mut press = |key, overlay, alt, shift, ctrl| {
            let ctx = egui::Context::default();
            let modifiers = Modifiers {
                ctrl,
                command: ctrl,
                shift,
                alt,
                ..Default::default()
            };
            let mut raw = inputs(
                [420, 300],
                0,
                vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
            );
            raw.modifiers = modifiers;
            let mut result = None;
            let _ = ctx.run(raw, |ctx| result = doc.keys(ctx, overlay, &prefs));
            result
        };
        assert_eq!(
            press(Key::S, true, false, true, true),
            Some(Edit::Output(Output::SaveAs))
        );
        assert_eq!(press(Key::S, false, false, true, true), Some(Edit::Project));
        assert_eq!(
            press(Key::S, false, true, true, true),
            Some(Edit::ProjectAs)
        );
        assert_eq!(
            press(Key::S, false, false, false, true),
            Some(Edit::Output(Output::Save))
        );
        assert_eq!(press(Key::Q, false, false, false, true), Some(Edit::Close));
        assert_eq!(press(Key::S, false, false, false, false), None);
        assert_eq!(press(Key::S, true, false, false, false), Some(Edit::Adjust));
    }

    #[test]
    fn future_edit_fields_survive_without_stale_backgrounds() {
        let mut p = Project::new(example(100, 90));
        p.edit = serde_json::json!({"effectsInvert":true,"nextVersion":{"strength":0.2}});
        let mut doc = Document::from_project(p, &Prefs::default(), true).unwrap();
        doc.effects.invert = false;
        doc.background = Some(std::sync::Arc::new(example(110, 40)));
        let result = doc.project().unwrap();
        assert_eq!(result.edit["nextVersion"]["strength"], 0.2);
        assert_eq!(result.edit["effectsInvert"], false);
        assert!(result.edit.get("customBeautifyBackgroundPNG").is_none());
        assert!(result.flattened.is_some());
        let mut doc =
            Document::from_project(Project::new(example(40, 40)), &Prefs::default(), true).unwrap();
        doc.background = Some(std::sync::Arc::new(example(40, 90)));
        let result = doc.project().unwrap();
        assert!(result.edit.is_null() && !result.has_edits());
    }
    #[test]
    fn bad_background_recovers_only_rendered_pixels() {
        let mut p = Project::new(example(100, 90));
        p.edit = serde_json::json!({"beautifyEnabled":true,"customBeautifyBackgroundPNG":"eHh4","extra":true});
        let rendered = example(120, 120);
        p.flattened = Some(rendered.clone());
        let mut doc = Document::from_project(p, &Prefs::default(), true).unwrap();
        assert!(doc.fallback);
        let next = doc.project().unwrap();
        assert_eq!(next.image, rendered);
        assert!(next.edit.is_null() && !next.has_edits());
    }
    #[test]
    fn detach_transfers_edits_to_a_fresh_render_context() {
        fn paint(doc: &mut Document) -> RgbaImage {
            let ctx = egui::Context::default();
            style::apply(&ctx);
            let out = ctx.run(inputs([430, 280], 1, vec![]), |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        doc.show(ui, ui.max_rect(), true).unwrap();
                    });
            });
            raster::Raster::default()
                .frame(&ctx, out, [430, 280], true)
                .unwrap()
                .unwrap()
        }
        let prefs = Prefs::default();
        let mut doc = Document::from_project(sample(&prefs).unwrap(), &prefs, false).unwrap();
        doc.effects.beautify = Some(Default::default());
        let expected = paint(&mut doc);
        doc.detach();
        assert_eq!(doc.canvas.annotations().count(), 3);
        let result = paint(&mut doc);
        assert!(
            result == expected,
            "The detached edit changed when its window changed"
        );
    }
    #[test]
    fn redacted_images_stay_redacted_after_reopening() {
        let prefs = Prefs::default();
        let p = sample(&prefs).unwrap();
        let x = (350, 200);
        assert_ne!(p.composite()[x], p.image[x]);
        let back = Project::from_bytes(&p.to_bytes().unwrap()).unwrap();
        let mut doc = Document::from_project(back, &prefs, true).unwrap();
        assert!(!doc.fallback);
        let result = doc.project().unwrap();
        assert_eq!(result.composite(), p.composite());
        assert_eq!(result.image, p.image);
    }
}
