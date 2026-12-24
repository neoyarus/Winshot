//! Exercise the same coordinates and source images as the Windows 1.0.14
//! render checks. Check geometry independently from the font rasterizer.
use super::*;

fn fixture() -> Result<(tempfile::TempDir, PathBuf, Host)> {
    let temp = tempfile::tempdir()?;
    let mut prefs = Prefs::default();
    prefs.set("appLanguage", "en");
    prefs.set("boundarySnapEnabled", false);
    let host = Host::create(Paths::isolated(temp.path()), prefs, true)?;
    let dir = std::env::var_os("WINSHOT_PARITY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp.path().to_owned());
    std::fs::create_dir_all(&dir)?;
    Ok((temp, dir, host))
}

fn dark(img: &RgbaImage, x: u32, y: u32) -> bool {
    img.get_pixel(x, y).0[..3].iter().all(|c| *c < 40)
}

#[test]
fn same_wpf_selection_keeps_the_tool_strip_above_and_all_outputs_visible() -> Result<()> {
    let (_temp, dir, mut host) = fixture()?;
    let desktop =
        image::load_from_memory(include_bytes!("../../tests/fixtures/wpf-desktop.png"))?.to_rgba8();
    let mut idle = Overlay::fixture(desktop.clone(), None, &host.prefs);
    scene(
        &mut host,
        &mut idle,
        [1280, 800],
        &dir.join("idle.png"),
        vec![],
    )?;
    let bounds = Region::new(271, 217, 682, 320);
    let mut capture = Overlay::fixture(desktop.clone(), Some(bounds), &host.prefs);
    let doc = capture.fixture_document(&mut host)?;
    let mut layers: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../tests/fixtures/wpf-layers.json"))?;
    for layer in layers.as_array_mut().unwrap() {
        for (field, origin) in [
            ("startX", bounds.x),
            ("startY", bounds.y),
            ("endX", bounds.x),
            ("endY", bounds.y),
        ] {
            layer[field] = serde_json::json!(layer[field].as_f64().unwrap() - f64::from(origin));
        }
    }
    doc.canvas.load_annotations(layers)?;
    let selected = doc.canvas.annotations().nth(1).unwrap().id();
    doc.canvas.select(&[selected]);
    let path = dir.join("overlay.png");
    scene(&mut host, &mut capture, [1280, 800], &path, vec![])?;
    let shown = image::open(path)?.to_rgba8();
    assert_eq!(shown.get_pixel(601, 528), desktop.get_pixel(601, 528));
    for (x, y) in [(241, 148), (244, 181), (963, 225), (963, 622), (545, 561)] {
        assert!(dark(&shown, x, y), "Missing controls at ({x}, {y})");
    }
    let result = capture.fixture_result()?;
    assert_eq!(result.image, bounds.crop(&desktop)?);
    assert_eq!(result.annotations.as_array().unwrap().len(), 3);
    Ok(())
}

#[test]
fn detached_editor_uses_the_wpf_stage_insets_and_restores_measurements() -> Result<()> {
    let (_temp, dir, mut host) = fixture()?;
    let sample =
        image::load_from_memory(include_bytes!("../../tests/fixtures/wpf-sample.png"))?.to_rgba8();
    let mut project = Project::new(sample.clone());
    project.annotations =
        serde_json::from_slice(include_bytes!("../../tests/fixtures/wpf-measure.json"))?;
    project.edit = serde_json::json!({"measureCalibration":{"pointsPerUnit":7,"unit":"in"}});
    let doc = Document::from_project(project, &host.prefs, true)?;
    assert!(!doc.fallback);
    assert_ne!(
        doc.canvas.annotations().next().unwrap().calibration,
        doc.canvas.calibration()
    );
    let mut editor = Editor::new(doc, None, None, true);
    let path = dir.join("editor.png");
    scene(&mut host, &mut editor, [920, 590], &path, vec![])?;
    let shown = image::open(path)?.to_rgba8();
    assert_eq!(shown.get_pixel(95, 99), sample.get_pixel(0, 0));
    assert_eq!(shown.get_pixel(774, 438), sample.get_pixel(679, 339));
    assert!(dark(&shown, 864, 273));
    assert!(dark(&shown, 90, 499));
    Ok(())
}

fn toolbar_scene(
    name: &str,
    points: &[(f32, f32)],
    keys: Vec<Key>,
) -> Result<(tempfile::TempDir, Host, Overlay)> {
    let (temp, dir, mut host) = fixture()?;
    let desktop =
        image::load_from_memory(include_bytes!("../../tests/fixtures/wpf-desktop.png"))?.to_rgba8();
    let mut overlay = Overlay::fixture(desktop, Some(Region::new(271, 217, 682, 320)), &host.prefs);
    let mut events = vec![];
    for &(x, y) in points {
        events.extend(drag(pos2(x, y), pos2(x, y)));
        events.extend([vec![], vec![]]);
    }
    for k in keys {
        events.push(vec![key(k)]);
    }
    scene(
        &mut host,
        &mut overlay,
        [1280, 800],
        &dir.join(format!("{name}.png")),
        events,
    )?;
    Ok((temp, host, overlay))
}

#[test]
fn opening_beautify_does_not_change_the_image() -> Result<()> {
    let (_temp, mut host, mut overlay) = toolbar_scene("beautify-off", &[(935., 153.)], vec![])?;
    let doc = overlay.fixture_document(&mut host)?;
    assert!(doc.frame_options && doc.effects.beautify.is_none());
    assert!(!doc.dirty());
    assert!(!host.prefs.flag("beautifyEnabled", false));
    Ok(())
}

#[test]
fn checking_beautify_changes_the_frame_and_remembers_it() -> Result<()> {
    let (_temp, mut host, mut overlay) =
        toolbar_scene("beautify", &[(935., 153.), (250., 192.)], vec![])?;
    let doc = overlay.fixture_document(&mut host)?;
    assert!(doc.frame_options && doc.effects.beautify.is_some());
    assert!(doc.dirty() && doc.size().0 > 682);
    assert!(host.prefs.flag("beautifyEnabled", false));
    Ok(())
}

#[test]
fn picking_the_same_tool_dismisses_the_frame_controls() -> Result<()> {
    let (_temp, mut host, mut overlay) =
        toolbar_scene("arrow", &[(935., 153.), (357., 153.)], vec![])?;
    let doc = overlay.fixture_document(&mut host)?;
    assert_eq!(doc.canvas.tool(), Tool::Arrow);
    assert!(!doc.frame_options && !doc.dirty());
    Ok(())
}

#[test]
fn toolbar_inversion_is_undoable_and_does_not_become_a_default() -> Result<()> {
    let (_temp, mut host, mut overlay) = toolbar_scene("inverted", &[(867., 153.)], vec![])?;
    let doc = overlay.fixture_document(&mut host)?;
    assert!(doc.canvas.is_inverted() && doc.canvas.can_undo());
    assert!(!doc.effects.invert && doc.dirty());
    doc.canvas.undo();
    assert!(!doc.canvas.is_inverted());
    assert!(host.prefs.get::<bool>("effectsInvert").is_none());
    Ok(())
}

#[test]
fn adjustment_popup_does_not_also_draw_or_close_the_overlay() -> Result<()> {
    for (name, keys) in [
        ("adjustments", vec![]),
        ("adjustments-dismissed", vec![Key::Escape]),
    ] {
        let (_temp, mut host, mut overlay) = toolbar_scene(name, &[(901., 153.)], keys)?;
        let doc = overlay.fixture_document(&mut host)?;
        assert_eq!(doc.effect_swatches.len(), 8);
        assert!(!doc.dirty());
    }
    Ok(())
}

#[test]
fn preset_and_manual_sliders_update_the_image_without_drawing_under_the_popup() -> Result<()> {
    use winshot_imaging::Preset;
    let mut points = vec![(901., 153.), (986., 231.)];
    let (_temp, mut host, mut overlay) = toolbar_scene("sepia", &points, vec![])?;
    let doc = overlay.fixture_document(&mut host)?;
    assert_eq!(doc.effects.preset, Preset::Sepia);
    assert_eq!(doc.canvas.annotations().count(), 0);
    assert_eq!(host.prefs.int("effectsPreset", -1), 3);
    points.push((964., 372.));
    let (_temp, mut host, mut overlay) = toolbar_scene("brightness", &points, vec![])?;
    let doc = overlay.fixture_document(&mut host)?;
    assert_eq!(doc.effects.preset, Preset::None);
    assert!(doc.effects.brightness > 0.1);
    assert_eq!(doc.canvas.annotations().count(), 0);
    assert_eq!(host.prefs.int("effectsPreset", -1), 0);
    Ok(())
}

#[test]
fn frame_gradient_grid_opens_above_the_bottom_toolbar() -> Result<()> {
    let (_temp, mut host, mut overlay) = toolbar_scene(
        "gradients",
        &[(935., 153.), (250., 192.), (795., 650.)],
        vec![],
    )?;
    let doc = overlay.fixture_document(&mut host)?;
    assert_eq!(doc.swatches.len(), 48);
    assert!(doc.frame_options);
    assert_eq!(doc.canvas.annotations().count(), 0);
    Ok(())
}

#[test]
fn zooming_then_panning_leaves_the_selection_and_export_pixels_intact() -> Result<()> {
    let (_temp, dir, mut host) = fixture()?;
    let desktop =
        image::load_from_memory(include_bytes!("../../tests/fixtures/wpf-desktop.png"))?.to_rgba8();
    let bounds = Region::new(271, 217, 682, 320);
    let mut overlay = Overlay::fixture(desktop.clone(), Some(bounds), &host.prefs);
    let point = pos2(544., 379.);
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0., 5.),
        modifiers: Modifiers::NONE,
    };
    let mut events = vec![
        vec![Event::PointerMoved(point)],
        vec![wheel],
        vec![key(Key::Space)],
    ];
    events.extend(drag(point, point + vec2(66., 55.)));
    let mut up = key(Key::Space);
    if let Event::Key { pressed, .. } = &mut up {
        *pressed = false;
    }
    events.push(vec![up]);
    let file = dir.join("zoom-pan.png");
    scene(&mut host, &mut overlay, [1280, 800], &file, events)?;
    let shown = image::open(file)?.to_rgba8();
    let result = overlay.fixture_result()?;
    assert_eq!(result.image, bounds.crop(&desktop)?);
    assert!(result.annotations.as_array().unwrap().is_empty());
    assert_ne!(shown[(503, 342)], desktop[(503, 342)]);
    assert!(dark(&shown, 241, 148));
    Ok(())
}
