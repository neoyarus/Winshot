//! The window itself, drawn without a screen on an isolated host.
use super::*;
use crate::preferences::{Paths, Prefs};

struct Bench {
    ctx: Context,
    host: Host,
    view: Settings,
    _folder: tempfile::TempDir,
}

impl Bench {
    fn new(prefs: Prefs) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let host = Host::create(Paths::isolated(folder.path()), prefs, true).unwrap();
        let ctx = Context::default();
        style::apply(&ctx);
        Self {
            ctx,
            host,
            view: Settings::default(),
            _folder: folder,
        }
    }

    fn frame(&mut self, size: Vec2, events: Vec<Event>) -> (Flow, FullOutput) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut flow = Flow::Keep;
        let output = self.ctx.clone().run(input, |ctx| {
            flow = self.view.show(ctx, &mut self.host).unwrap()
        });
        (flow, output)
    }

    /// Every text on screen, with its place.
    fn texts(&mut self, size: Vec2) -> Vec<(String, Rect)> {
        fn collect(shape: &Shape, texts: &mut Vec<(String, Rect)>) {
            match shape {
                Shape::Text(text) if text.galley.text().is_empty() => {}
                Shape::Text(text) => {
                    texts.push((text.galley.text().into(), text.visual_bounding_rect()))
                }
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, texts)),
                _ => {}
            }
        }
        self.frame(size, vec![]);
        let (_, output) = self.frame(size, vec![]);
        let mut texts = vec![];
        output
            .shapes
            .iter()
            .for_each(|shape| collect(&shape.shape, &mut texts));
        texts
    }

    fn click(&mut self, label: &str) {
        let size = vec2(700., 4000.);
        let texts = self.texts(size);
        let at = texts
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label:?} in {texts:?}"))
            .1;
        let pos = at.center();
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(size, vec![Event::PointerMoved(pos)]);
        self.frame(size, vec![button(true)]);
        self.frame(size, vec![button(false)]);
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) -> Flow {
        let event = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        self.frame(vec2(700., 4000.), vec![event]).0
    }
}

/// Text that egui had no room for lands outside the window.
#[test]
fn every_pane_fits_the_window() {
    let mut p = Prefs::default();
    p.merge(serde_json::json!({
        "statusBarIconMode": "symbol", "recordMicAudio": true, "recordWebcam": true, "scrollAutoScrollEnabled": true,
        "saveDirectory": "C:\\A very long folder name\\with several levels\\that does not fit\\into the field",
        "imgbbUploads": [{"link": format!("https://i.ibb.co/{}", "x".repeat(200)), "deleteURL": "https://ibb.co/d"}]
    }));
    let mut bench = Bench::new(p);
    for tab in Tab::ALL {
        bench.view.tab = tab;
        for width in [700., 620., 560.] {
            for (text, place) in bench.texts(vec2(width, 4000.)) {
                assert!(
                    place.left() >= -1. && place.right() <= width + 1.,
                    "{tab:?} at {width}: {text:?} at {place:?}"
                );
            }
        }
    }
}

#[test]
fn original_window_size_tracks_windows_theme_on_every_pane() {
    let mut bench = Bench::new(Prefs::default());
    let before = bench.host.prefs.clone();
    let mut renderer = crate::host::raster::Raster::default();
    let output_dir = std::env::var_os("WINSHOT_SETTINGS_TEST_RENDER_DIR").map(PathBuf::from);
    if let Some(dir) = &output_dir {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (theme, gray) in [(Theme::Dark, 0x27), (Theme::Light, 0xec)] {
        for tab in Tab::ALL {
            bench.view.tab = tab;
            for frame in 0..3 {
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(620., 578.))),
                    system_theme: Some(theme),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(2.);
                let out = bench.ctx.clone().run(input, |ctx| {
                    assert_eq!(bench.view.show(ctx, &mut bench.host).unwrap(), Flow::Keep);
                });
                assert_eq!(
                    bench.ctx.style().visuals.panel_fill,
                    Color32::from_gray(gray)
                );
                assert!(out.shapes.len() > 20);
                assert_eq!(bench.host.settings_session.tab, tab);
                if let Some(dir) = &output_dir
                    && let Some(image) = renderer
                        .frame(&bench.ctx, out, [1240, 1156], frame == 2)
                        .unwrap()
                {
                    image
                        .save(dir.join(format!("{tab:?}-{theme:?}.png").to_lowercase()))
                        .unwrap();
                }
            }
        }
    }
    assert_eq!(bench.host.prefs, before);
}

#[test]
fn restored_preferences_can_be_set_before_starting_a_capture_or_enabling_webcam() {
    let mut bench = Bench::new(Prefs::default());
    for (tab, label, key, default) in [
        (
            Tab::Shortcuts,
            "Show shortcuts in tooltips",
            "showToolShortcutsInTooltips",
            false,
        ),
        (
            Tab::Recording,
            "Snap webcam to corners when moved",
            "webcamSnapToCorners",
            true,
        ),
        (
            Tab::Capture,
            "Enhance browser and Electron element snapping",
            "browserElementSnapEnabled",
            true,
        ),
    ] {
        bench.view.tab = tab;
        bench.click(&tr(label));
        assert_eq!(bench.host.prefs.get::<bool>(key), Some(!default), "{key}");
        bench.click(&tr(label));
        assert_eq!(bench.host.prefs.get::<bool>(key), Some(default), "{key}");
    }
}

#[test]
fn empty_palette_can_be_refilled_then_reset() {
    let mut bench = Bench::new(Prefs::default());
    bench.host.prefs.set("presetColors", Vec::<String>::new());
    bench.view.tab = Tab::Tools;
    assert!(
        bench
            .texts(vec2(620., 4000.))
            .iter()
            .any(|(text, _)| text == &tr("No default colors."))
    );
    bench.click(&tr("Add Color"));
    assert_eq!(
        bench.host.prefs.json()["presetColors"],
        serde_json::json!(["FF453A"])
    );
    bench.click(&tr("Reset to default"));
    assert!(bench.host.prefs.json().get("presetColors").is_none());
}

#[test]
fn relaunch_after_import_respects_the_host_quit_path() {
    let mut bench = Bench::new(Prefs::default());
    bench.view.dialog = Some(Dialog::Imported(1));
    bench.click(&tr("Relaunch Now"));
    assert!(bench.host.is_quitting() && bench.host.restart_requested);
}

#[test]
fn looking_at_the_settings_changes_nothing() {
    let mut bench = Bench::new(Prefs::default());
    let before = bench.host.prefs.clone();
    for tab in Tab::ALL {
        bench.view.tab = tab;
        bench.texts(vec2(700., 4000.));
    }
    bench.view.finish(&mut bench.host);
    assert_eq!(bench.host.prefs, before);
}

#[test]
fn general_hides_an_unsupported_administrator_helper_and_preserves_legacy_settings() {
    let mut prefs = Prefs::default();
    prefs.set("runAsAdministrator", true);
    let mut bench = Bench::new(prefs);
    let before = bench.host.prefs.clone();
    let texts = bench.texts(vec2(700., 4000.));
    assert!(!bench.host.admin.supported());
    assert!(!bench.host.admin.enabled());
    assert!(texts.iter().any(|(text, _)| text == &tr("Launch at login")));
    assert!(
        !texts
            .iter()
            .any(|(text, _)| text == &tr("Run as administrator"))
    );
    assert!(bench.host.prefs.flag("runAsAdministrator", false));
    assert_eq!(bench.host.prefs, before);
}

#[test]
fn a_click_switches_a_setting_and_a_tab() {
    let mut bench = Bench::new(Prefs::default());
    bench.click(&tr("Capture"));
    assert_eq!(bench.view.tab, Tab::Capture);
    bench.click(&tr("Capture mouse cursor in screenshot"));
    assert!(bench.host.prefs.flag("captureCursor", false));
    bench.click(&tr("Capture mouse cursor in screenshot"));
    assert!(!bench.host.prefs.flag("captureCursor", true));
}

#[test]
fn a_tool_key_is_recorded_through_the_window() {
    let mut bench = Bench::new(Prefs::default());
    bench.view.tab = Tab::Shortcuts;
    // The pencil's default. Nothing else in the pane is a lone P.
    bench.click("P");
    assert!(bench.view.recorder.is_some());
    // Ctrl+W closes the window otherwise.
    assert_eq!(bench.press(Key::W, Modifiers::COMMAND), Flow::Keep);
    assert!(bench.view.recorder.is_some());
    bench.press(Key::J, Modifiers::NONE);
    assert!(bench.view.recorder.is_none());
    assert_eq!(
        tool_action(&bench.host.prefs, Key::J),
        Some(ToolAction::Tool(winshot_canvas::Tool::Pencil))
    );
    assert_eq!(bench.press(Key::W, Modifiers::COMMAND), Flow::Close);
}

#[test]
fn shortcuts_come_back_when_the_window_closes() {
    let mut bench = Bench::new(Prefs::default());
    bench.view.tab = Tab::Shortcuts;
    bench.click(&crate::action::Action::Screen.defaults()[0].label());
    assert!(bench.view.recorder.is_some());
    bench.view.finish(&mut bench.host);
    assert!(bench.view.recorder.is_none() && !bench.host.suspended);
}

#[test]
fn clipboard_chords_are_recorded_as_keys_without_retaining_the_clipboard() {
    for (event, key) in [
        (Event::Copy, Key::C),
        (Event::Cut, Key::X),
        (Event::Paste("private".into()), Key::V),
    ] {
        let mut bench = Bench::new(Prefs::default());
        bench.view.tab = Tab::Shortcuts;
        bench.click("Ctrl+Z");
        bench.frame(vec2(620., 4000.), vec![event]);
        assert!(bench.view.recorder.is_none());
        assert_eq!(
            canvas_shortcuts(&bench.host.prefs).undo,
            [KeyboardShortcut::new(Modifiers::COMMAND, key)]
        );
        assert!(!bench.host.prefs.as_json().to_string().contains("private"));
    }
}

#[test]
fn shifted_punctuation_records_the_base_tool_key() {
    let mut bench = Bench::new(Prefs::default());
    bench.view.tab = Tab::Shortcuts;
    bench.click("P");
    let event = Event::Key {
        key: Key::Questionmark,
        physical_key: Some(Key::Slash),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::SHIFT,
    };
    bench.frame(vec2(620., 4000.), vec![event]);
    assert_eq!(
        ToolAction::Tool(winshot_canvas::Tool::Pencil).key(&bench.host.prefs),
        "/"
    );
}

#[test]
fn importing_replaces_the_preferences_after_confirming() {
    let mut bench = Bench::new(Prefs::default());
    let file = bench.host.paths.settings.with_file_name("export.json");
    let mut other = Prefs::default();
    other.set("captureCursor", true);
    other.set("historySize", 2);
    other.set("quickModeCopyToClipboard", true);
    other.export(&file).unwrap();
    bench.host.prefs.set("saveDirectory", r"C:\Mine");
    bench.host.prefs.set("playCopySound", false);

    bench.view.dialog = Some(Dialog::ConfirmImport(Backup::load(&file).unwrap()));
    bench.click(&tr("Cancel"));
    assert!(bench.view.dialog.is_none() && !bench.host.prefs.flag("captureCursor", false));

    bench.view.dialog = Some(Dialog::ConfirmImport(Backup::load(&file).unwrap()));
    bench.click(&tr("Import"));
    let prefs = &bench.host.prefs;
    assert!(prefs.flag("captureCursor", false) && prefs.flag("playCopySound", true));
    assert_eq!(
        (
            prefs.text("saveDirectory", ""),
            prefs.int("quickCaptureMode", 0)
        ),
        (r"C:\Mine", 1)
    );
    assert!(matches!(bench.view.dialog, Some(Dialog::Imported(3))));
    bench.click(&tr("Later"));
    assert!(bench.view.dialog.is_none() && !bench.host.restart_requested);
    // The dialog promised to keep the history, so closing must not shorten it.
    assert_eq!(bench.view.history_limit, Some(2));
}

#[test]
fn an_error_is_returned_after_the_window_is_drawn() {
    let mut bench = Bench::new(Prefs::default());
    bench.texts(vec2(700., 640.));
    let failed = Task::start(|| Err(anyhow::anyhow!("no dialog")));
    bench.view.picker = Some((Purpose::SaveFolder, failed));
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(700., 640.))),
        ..Default::default()
    };
    // The worker may need a moment.
    for _ in 0..200 {
        let mut result = Ok(Flow::Keep);
        let output = bench.ctx.clone().run(input.clone(), |ctx| {
            result = bench.view.show(ctx, &mut bench.host);
        });
        assert!(output.shapes.len() > 20);
        if let Err(error) = result {
            assert_eq!(error.to_string(), "no dialog");
            return assert!(bench.view.picker.is_none());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the error was lost");
}
