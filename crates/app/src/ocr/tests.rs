use super::*;
use crate::preferences::Paths;
use egui::{Event, RawInput, Rect, vec2};
use winshot_vision::Scan;

fn isolated() -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::create(Paths::isolated(dir.path()), Prefs::default(), true).unwrap();
    (dir, host)
}

fn preview(text: &str, codes: &[&str]) -> Preview {
    Preview::new(
        RgbaImage::from_pixel(250, 96, image::Rgba([245, 240, 235, 255])),
        Scan {
            text: text.to_owned(),
            codes: codes.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        },
    )
}

#[test]
fn actions_match_legacy_preferences_and_translation_never_auto_copies() {
    let mut prefs = Prefs::default();
    assert_eq!(
        Delivery::from_prefs(&prefs, false),
        Delivery {
            copy: true,
            show: true
        }
    );
    prefs.set("autoCopyOCRText", false);
    assert_eq!(
        Delivery::from_prefs(&prefs, false),
        Delivery {
            copy: false,
            show: true
        }
    );
    for (action, copy, show) in [
        (0, true, true),
        (1, false, true),
        (2, true, false),
        (49, false, true),
    ] {
        prefs.set("ocrAction", action);
        assert_eq!(Delivery::from_prefs(&prefs, false), Delivery { copy, show });
        assert_eq!(
            Delivery::from_prefs(&prefs, true),
            Delivery {
                copy: false,
                show: true
            }
        );
    }
}

#[test]
fn google_query_is_one_encoded_parameter() {
    let query = "Москва & ?q=second\n#✓";
    let url = search_url(query).unwrap();
    assert_eq!(url.host_str(), Some("www.google.com"));
    assert_eq!(url.fragment(), None);
    let pairs = url.query_pairs().collect::<Vec<_>>();
    assert_eq!(pairs.len(), 3);
    assert_eq!(pairs[0].1, query);
    assert_eq!(pairs[1].1, "1");
    assert_eq!(pairs[2].1, "50");
}

#[test]
fn isolated_mode_prevents_translation_copy_and_link_side_effects() {
    let (_dir, mut host) = isolated();
    let mut view = Results::new(
        preview("Hello", &["https://example.test"]),
        &host,
        Some("fr".into()),
    );
    assert!(view.translation.is_none());
    assert_eq!(view.target, "fr");
    assert_eq!(
        view.execute(Command::CopyCode(0), &mut host).unwrap(),
        Flow::Keep
    );
    assert!(view.copied.is_some());
    assert_eq!(
        view.execute(Command::OpenCode(0), &mut host).unwrap(),
        Flow::Keep
    );
    assert_eq!(view.execute(Command::Copy, &mut host).unwrap(), Flow::Close);
    assert_eq!(
        view.execute(Command::Search, &mut host).unwrap(),
        Flow::Close
    );
    let mut blank = Results::new(preview("", &[]), &host, None);
    assert_eq!(blank.execute(Command::Copy, &mut host).unwrap(), Flow::Keep);
    assert_eq!(
        blank.execute(Command::Search, &mut host).unwrap(),
        Flow::Keep
    );
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn frame(ctx: &Context, view: &mut Results, host: &mut Host, events: Vec<Event>) -> Flow {
    frame_with_modifiers(ctx, view, host, events, Modifiers::NONE)
}

fn frame_with_modifiers(
    ctx: &Context,
    view: &mut Results,
    host: &mut Host,
    events: Vec<Event>,
    modifiers: Modifiers,
) -> Flow {
    let mut flow = Flow::Keep;
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(540., 360.))),
        events,
        modifiers,
        ..Default::default()
    };
    let output = ctx.run(raw, |ctx| {
        flow = view.show(ctx, host).unwrap();
    });
    if flow == Flow::Keep {
        assert!(!output.shapes.is_empty());
    }
    flow
}

#[test]
fn translation_caret_and_reassigned_editor_shortcuts_follow_windows() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (_dir, mut host) = isolated();
    let ctx = Context::default();
    let mut view = Results::new(preview("hello", &[]), &host, None);
    frame(&ctx, &mut view, &mut host, vec![]);
    view.doc.replace("bonjour".into(), true);
    assert_eq!(view.doc.selection, 0..0);
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    for (action, character) in [("undo", "k"), ("redo", "v")] {
        let value = serde_json::json!([{"character": character, "modifiersRawValue": 2}]);
        host.prefs.set(
            &format!("editorCommandShortcuts.{action}"),
            STANDARD.encode(value.to_string()),
        );
    }
    view.preferences_changed(&host.prefs);
    frame(&ctx, &mut view, &mut host, vec![key(Key::Z, ctrl)]);
    assert!(view.doc.translated());
    assert_eq!(view.doc.text(), "bonjour");
    frame(&ctx, &mut view, &mut host, vec![key(Key::K, ctrl)]);
    assert!(!view.doc.translated());
    assert_eq!(view.doc.text(), "hello");
    frame_with_modifiers(
        &ctx,
        &mut view,
        &mut host,
        vec![Event::Paste("wrong".into())],
        ctrl,
    );
    assert!(view.doc.translated());
    assert_eq!(view.doc.text(), "bonjour");
    assert_eq!(
        frame(
            &ctx,
            &mut view,
            &mut host,
            vec![key(Key::Escape, Modifiers::NONE)]
        ),
        Flow::Keep
    );
}

#[test]
fn original_result_size_and_windows_theme_with_mixed_qr_rows() {
    let (_dir, mut host) = isolated();
    let ctx = Context::default();
    crate::style::apply(&ctx);
    let mut view = Results::new(
        preview(
            "alpha\nbeta\nALPHA\n東京 · 北京 · 서울\nहिन्दी · ไทย",
            &[
                "https://example.test/a-long-test-link-that-needs-abbreviation?answer=42",
                "café 👋🏽",
                "third",
                "fourth",
            ],
        ),
        &host,
        None,
    );
    let layout = view.layout();
    assert_eq!(layout.builder.inner_size, Some(vec2(720., 460.)));
    assert_eq!(layout.builder.min_inner_size, Some(vec2(480., 300.)));
    let output_dir = std::env::var_os("WINSHOT_OCR_TEST_RENDER_DIR").map(std::path::PathBuf::from);
    if let Some(dir) = &output_dir {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut raster = crate::host::raster::Raster::default();
    for (theme, gray) in [(egui::Theme::Dark, 38), (egui::Theme::Light, 246)] {
        for frame in 0..3 {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(720., 460.))),
                system_theme: Some(theme),
                ..Default::default()
            };
            let output = ctx.run(raw, |ctx| {
                assert_eq!(view.show(ctx, &mut host).unwrap(), Flow::Keep);
            });
            assert_eq!(ctx.style().visuals.panel_fill, Color32::from_gray(gray));
            if frame == 2 {
                let labels: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                        _ => None,
                    })
                    .collect();
                assert!(
                    labels.iter().any(|s| s.contains('…') && s.ends_with("42")),
                    "{labels:?}"
                );
            }
            if let Some(dir) = &output_dir
                && let Some(image) = raster.frame(&ctx, output, [720, 460], frame == 2).unwrap()
            {
                image
                    .save(dir.join(format!("{theme:?}.png").to_lowercase()))
                    .unwrap();
            }
        }
    }
}

#[test]
fn offscreen_find_navigation_and_keyboard_copy() {
    let (_dir, mut host) = isolated();
    let ctx = Context::default();
    let mut view = Results::new(
        preview(
            "alpha\nbeta\nALPHA",
            &[
                "https://example.test",
                "mailto:someone@example.test",
                "plain",
            ],
        ),
        &host,
        None,
    );
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    assert_eq!(view.layout().role, Role::OcrResult);
    assert_eq!(frame(&ctx, &mut view, &mut host, vec![]), Flow::Keep);
    assert_eq!(view.doc.selection, 0..16);
    frame(&ctx, &mut view, &mut host, vec![key(Key::F, ctrl)]);
    assert!(view.doc.find.visible);
    frame(
        &ctx,
        &mut view,
        &mut host,
        vec![Event::Text("alpha".into())],
    );
    assert_eq!(view.doc.find.ranges, vec![0..5, 11..16]);
    frame(
        &ctx,
        &mut view,
        &mut host,
        vec![key(Key::Enter, Modifiers::NONE)],
    );
    assert_eq!(view.doc.selection, 0..5);
    frame(
        &ctx,
        &mut view,
        &mut host,
        vec![key(Key::F3, Modifiers::SHIFT)],
    );
    assert_eq!(view.doc.selection, 11..16);
    frame(
        &ctx,
        &mut view,
        &mut host,
        vec![key(Key::Escape, Modifiers::NONE)],
    );
    assert!(!view.doc.find.visible);
    assert_eq!(
        frame(&ctx, &mut view, &mut host, vec![key(Key::Enter, ctrl)]),
        Flow::Close
    );
}

#[test]
fn offscreen_edit_and_undo_restore_recognized_text() {
    let (_dir, mut host) = isolated();
    let ctx = Context::default();
    let mut view = Results::new(preview("hello", &[]), &host, None);
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    frame(&ctx, &mut view, &mut host, vec![]);
    frame(&ctx, &mut view, &mut host, vec![Event::Text("new".into())]);
    assert_eq!(view.doc.text(), "new");
    frame(&ctx, &mut view, &mut host, vec![key(Key::Z, ctrl)]);
    assert_eq!(view.doc.text(), "hello");
    frame(&ctx, &mut view, &mut host, vec![key(Key::Y, ctrl)]);
    assert_eq!(view.doc.text(), "new");
}

#[test]
fn offscreen_qr_only_uses_payloads_and_empty_scan_stays_open() {
    let (_dir, mut host) = isolated();
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    let ctx = Context::default();
    let mut view = Results::new(
        preview("", &["file:///C:/not-a-link", "plain"]),
        &host,
        None,
    );
    assert_eq!(view.layout().title, tr("Text & QR Recognition"));
    frame(&ctx, &mut view, &mut host, vec![]);
    assert!(view.doc.text().is_empty());
    assert_eq!(
        frame(&ctx, &mut view, &mut host, vec![key(Key::Enter, ctrl)]),
        Flow::Close
    );
    let mut blank = Results::new(preview("", &[]), &host, None);
    assert_eq!(
        frame(&ctx, &mut blank, &mut host, vec![key(Key::Enter, ctrl)]),
        Flow::Keep
    );
    assert_eq!(
        frame(&ctx, &mut blank, &mut host, vec![key(Key::W, ctrl)]),
        Flow::Close
    );
}

#[test]
fn qr_rows_validate_links_and_track_the_hovered_code() {
    use egui::epaint::Shape;
    use winshot_vision::{Barcode, Rect as PixelRect};

    let (_dir, mut host) = isolated();
    let ctx = Context::default();
    let codes = vec![
        "file:///C:/example".to_owned(),
        "https://example.test".to_owned(),
    ];
    let scan = Scan {
        barcodes: codes
            .iter()
            .enumerate()
            .map(|(i, value)| Barcode {
                value: value.clone(),
                bounds: Some(PixelRect::new(20 + 42 * i as u32, 40, 30, 30)),
                format: "QR".into(),
            })
            .collect(),
        codes,
        ..Default::default()
    };
    let mut view = Results::new(Preview::new(RgbaImage::new(200, 120), scan), &host, None);
    let mut draw = |view: &mut Results, events: Vec<Event>| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(780., 492.))),
                events,
                ..Default::default()
            },
            |ctx| {
                view.show(ctx, &mut host).unwrap();
            },
        )
    };
    let _ = draw(&mut view, vec![]);
    let output = draw(&mut view, vec![]);
    let actions = |key: &str| {
        let text = tr(key);
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(label) if label.galley.text() == text => {
                    Some(label.pos + label.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(actions("Open Link").len(), 1);
    let buttons = actions("Copy");
    assert_eq!(buttons.len(), 2);
    let pos = buttons[1];
    let _ = draw(&mut view, vec![Event::PointerMoved(pos)]);
    assert_eq!(view.hovered_code, Some(1));
    for pressed in [true, false] {
        let _ = draw(
            &mut view,
            vec![Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }],
        );
    }
    assert_eq!(view.copied.map(|(index, _)| index), Some(1));
}
