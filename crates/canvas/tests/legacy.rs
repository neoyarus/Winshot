//! Durable edit operations shared by captures, old projects and history.
use anyhow::Result;
use image::{Rgba, RgbaImage};
use serde_json::json;
use winshot_canvas::{Annotation, Canvas, CensorMode, Color, Rect, Tool, pt};

fn layer(tool: Tool) -> Annotation {
    Annotation::new(tool, pt(15., 10.), pt(35., 30.), Color::RED, 2.)
}

#[test]
fn inversion_is_source_only_undoable_and_survives_reselect() -> Result<()> {
    let raw = RgbaImage::from_pixel(70, 60, Rgba([0, 71, 255, 129]));
    let mut c = Canvas::new(raw.clone());
    c.add(layer(Tool::Arrow));
    let source = c.source_id();
    let changes = c.annotations_json()?;
    c.invert_colors();
    assert!(c.is_inverted());
    assert_ne!(c.base_id(), source);
    assert_eq!(c.source_id(), source);
    assert_eq!(c.base()[(0, 0)], Rgba([255, 184, 0, 129]));
    assert_eq!(c.annotations_json()?, changes);
    c.undo();
    assert_eq!(c.base(), &raw);
    assert!(!c.is_inverted());
    c.redo();
    c.add(layer(Tool::Ellipse));
    let next = RgbaImage::from_pixel(75, 90, Rgba([81, 144, 190, 77]));
    c.reselect(next.clone(), 5, 8);
    let next_id = c.source_id();
    assert_eq!(c.base()[(0, 0)], Rgba([174, 111, 65, 77]));
    c.undo();
    assert!(c.is_inverted());
    assert_eq!(c.source_id(), next_id);
    c.undo();
    assert_eq!(c.base(), &next);
    assert_eq!(c.source_id(), next_id);
    assert!(!c.is_inverted());
    c.redo();
    assert!(c.is_inverted());
    c.invert_colors();
    assert_eq!(c.base(), &next);
    assert_eq!(c.source_id(), next_id);
    c.replace_base(raw);
    assert_ne!(c.source_id(), next_id);
    Ok(())
}

#[test]
fn clipboard_images_fit_the_page_but_added_captures_can_expand_it() {
    let mut c = Canvas::with_scale(RgbaImage::new(160, 80), 2.);
    c.config.grow_to_fit = true;
    c.set_tool(Tool::Pencil);
    c.paste_image(RgbaImage::new(200, 200));
    assert_eq!(c.size(), [160, 80]);
    assert_eq!(c.tool(), Tool::Pencil);
    assert_eq!(c.annotations().next().unwrap().bounds(), Rect::new(20., 0., 40., 40.));
    c.undo();
    c.add_image(RgbaImage::new(200, 200));
    assert_eq!(c.size(), [200, 200]);
    assert_eq!(c.tool(), Tool::Select);
    c.undo();
    assert_eq!(c.size(), [160, 80]);
}

#[test]
fn fresh_masks_use_the_wpf_sampling_grid_and_resolution() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    // Pairs of dark scan lines exercise the two successive WPF reductions.
    let image = RgbaImage::from_fn(120, 80, |_, y| {
        let level = if matches!(y % 8, 4 | 5) { 47 } else { 255 };
        Rgba([level, level, level, 255])
    });
    for (mode, size) in [
        (CensorMode::Pixelate, (184, 100)),
        (CensorMode::Blur, (92, 50)),
        (CensorMode::Solid, (1, 1)),
        (CensorMode::Erase, (92, 50)),
    ] {
        let mut c = Canvas::new(image.clone());
        let mut a = Annotation::new(Tool::Pixelate, pt(8., 8.), pt(100., 58.), Color::BLACK, 2.);
        a.censor_mode = mode;
        c.add(a);
        let mask = c.annotations().next().unwrap().baked.as_ref().unwrap().image();
        assert_eq!(mask.dimensions(), size, "{mode:?}");
        if mode == CensorMode::Pixelate {
            for (y, expected) in [(0, 82), (50, 47), (99, 82)] {
                assert!(mask[(10, y)][0].abs_diff(expected) <= 1, "row {y}");
            }
            let bytes = STANDARD.decode(c.annotations_json()?[0]["bakedBlurPNG"].as_str().unwrap())?;
            assert_eq!(&bytes[37..50], b"pHYs\0\0\x1d\x87\0\0\x1d\x87\x01");
        }
    }
    Ok(())
}

#[test]
fn source_export_keeps_fresh_censors_unadjusted_and_reopened_masks_intact() -> Result<()> {
    let raw = RgbaImage::from_pixel(100, 80, Rgba([21, 86, 62, 255]));
    let adjusted = RgbaImage::from_pixel(100, 80, Rgba([53, 118, 94, 255]));
    let snapped = RgbaImage::from_pixel(100, 80, Rgba([188, 75, 126, 255]));
    let mut canvas = Canvas::new(raw.clone());
    canvas.set_display_base(Some(adjusted.clone()))?;
    canvas.redact(15, 10, 24, 25);
    canvas.add(Annotation::new(Tool::FilledRectangle, pt(50., 20.), pt(80., 40.), Color::RED, 2.));
    let preview = canvas.render();
    assert_eq!(preview[(20, 20)], adjusted[(20, 20)]);
    for replacement in [None, Some(&snapped)] {
        let source = replacement.unwrap_or(&raw);
        let exported = canvas.render_source(replacement);
        assert_eq!(exported[(8, 8)], source[(8, 8)]);
        assert_eq!(exported[(20, 20)], source[(20, 20)]);
        assert_eq!(exported[(60, 30)], preview[(60, 30)]);
        assert_ne!(exported[(60, 30)], source[(60, 30)]);
        let json = canvas.annotations_json_for_source(replacement)?;
        let mut reloaded = Canvas::new(source.clone());
        reloaded.load_annotations(json.clone())?;
        reloaded.set_display_base(Some(adjusted.clone()))?;
        assert_eq!(reloaded.render_source(None), exported);
        assert_eq!(reloaded.render_source(Some(&snapped))[(20, 20)], source[(20, 20)]);
        assert_eq!(reloaded.annotations_json()?, json);
        assert_eq!(canvas.render(), preview);
    }
    Ok(())
}

#[test]
fn restored_censors_survive_adjustments_and_undo_until_moved() -> Result<()> {
    let mut c = Canvas::new(RgbaImage::new(100, 80));
    let mut original = layer(Tool::Stamp);
    original.stamp = Some(RgbaImage::from_pixel(40, 40, Rgba([10, 150, 50, 255])).into());
    c.add(original);
    let image = c.annotations_json()?[0]["stampImagePNG"].clone();
    c.load_annotations(json!([{
        "tool":Tool::Pixelate,"startX":15,"startY":10,"endX":35,"endY":30,"bakedBlurPNG":image
    }]))?;
    let saved = c.annotations_json()?;
    c.set_display_base(Some(RgbaImage::from_pixel(100, 80, Rgba([90, 90, 90, 255]))))?;
    assert_eq!(c.annotations_json()?, saved);
    c.add(layer(Tool::Arrow));
    c.undo();
    assert_eq!(c.annotations_json()?, saved);
    c.undo();
    c.redo();
    assert_eq!(c.annotations_json()?, saved);
    let id = c.annotations().next().unwrap().id();
    c.select(&[id]);
    c.duplicate_selection();
    let copy = c.annotations().last().unwrap().baked.as_ref().unwrap().image();
    assert_eq!(copy[(0, 0)], Rgba([90, 90, 90, 255]));
    c.undo();
    c.set_display_base(None)?;
    assert_eq!(c.annotations_json()?, saved);
    Ok(())
}

#[test]
fn saved_text_keeps_its_glyph_image_until_edited() -> Result<()> {
    let mut c = Canvas::new(RgbaImage::new(100, 80));
    let mut a = layer(Tool::Text);
    a.text_rect = Some(Rect::new(15., 10., 20., 20.));
    a.text = Some("hi".into());
    a.text_image = Some(RgbaImage::from_pixel(40, 40, Rgba([10, 150, 50, 255])).into());
    c.add(a);
    let saved = c.annotations_json()?;
    c.load_annotations(saved.clone())?;
    let original = c.render();
    assert_eq!(original[(20, 20)], Rgba([10, 150, 50, 255]));
    let id = c.annotations().next().unwrap().id();
    c.select(&[id]);
    c.set_color(Color::BLACK);
    let generated = c.annotations_json()?;
    assert!(generated[0]["textImagePNG"].is_string());
    assert_ne!(generated[0]["textImagePNG"], saved[0]["textImagePNG"]);
    assert_ne!(c.render(), original);
    c.undo();
    assert_eq!(c.render(), original);
    Ok(())
}

#[test]
fn reselect_moves_the_loupe_root_and_keeps_the_selected_tool_and_history() {
    let mut c = Canvas::with_scale(RgbaImage::new(100, 100), 2.);
    let mut a = layer(Tool::Loupe);
    a.loupe_source = Some(Rect::new(4., 6., 10., 10.));
    let id = c.add(a);
    c.set_tool(Tool::Select);
    c.select(&[id]);
    c.redact(10, 16, 40, 30);
    c.undo();
    let new = RgbaImage::from_pixel(120, 80, Rgba([25, 20, 150, 255]));
    c.reselect(new.clone(), 8, -6);
    let revised = c.revision();
    assert_eq!(c.selection(), &[id]);
    assert_eq!(c.tool(), Tool::Select);
    c.redo();
    let loupe = c.annotations().next().unwrap();
    assert_eq!(loupe.start, pt(19., 7.));
    assert_eq!(loupe.loupe_source.unwrap().min(), pt(8., 3.));
    let censor = c.annotations().last().unwrap();
    assert_eq!(censor.start, pt(9., 5.));
    assert_eq!(censor.baked.as_ref().unwrap().image()[(0, 0)], new[(0, 0)]);
    c.undo();
    assert_eq!(c.revision(), revised);
    c.undo();
    assert_eq!(c.annotations().count(), 0);
    assert_eq!(c.base(), &new);
    c.redo();
    assert_eq!(c.annotations().next().unwrap().start, pt(19., 7.));
}

#[test]
fn wpf_group_ids_join_only_adjacent_members_of_the_same_action() -> Result<()> {
    let mut c = Canvas::new(RgbaImage::new(64, 48));
    let id = "ae76426e-129c-48a3-a649-5275d981c197";
    c.load_annotations(json!([
        {"tool": Tool::Number,"number":1,"groupID":id},
        {"tool": Tool::Number,"number":2},
        {"tool": Tool::Number,"number":3,"groupID":id},
        {"tool": Tool::Number,"number":4,"groupID":id.to_uppercase()}
    ]))?;
    let original = c.annotations_json()?;
    c.undo();
    assert_eq!(c.annotations().count(), 2);
    c.undo();
    assert_eq!(c.annotations().count(), 1);
    c.redo();
    c.redo();
    assert_eq!(c.annotations_json()?, original);
    Ok(())
}

#[test]
fn auto_redact_and_duplicate_form_separate_batches_after_reopening() -> Result<()> {
    let mut c = Canvas::new(RgbaImage::new(64, 48));
    c.redact_all(&[[8., 8., 10., 12.], [30., 8., 10., 12.]]);
    let ids = c.annotations().map(Annotation::id).collect::<Vec<_>>();
    c.select(&ids);
    c.duplicate_selection();
    c.select(&[ids[0]]);
    c.duplicate_selection();
    let saved = c.annotations_json()?;
    assert!(saved[0]["groupID"].is_string());
    assert_eq!(saved[0]["groupID"], saved[1]["groupID"]);
    assert_ne!(saved[0]["groupID"], saved[2]["groupID"]);
    assert!(saved[4].get("groupID").is_none());
    c.load_annotations(saved.clone())?;
    for count in [4, 2, 0] {
        c.undo();
        assert_eq!(c.annotations().count(), count);
    }
    for count in [2, 4, 5] {
        c.redo();
        assert_eq!(c.annotations().count(), count);
    }
    assert_eq!(c.annotations_json()?, saved);
    Ok(())
}

#[test]
fn translated_labels_clip_long_wrapped_text_to_the_inset() {
    let white = Rgba([255, 255, 255, 255]);
    let mut c = Canvas::new(RgbaImage::from_pixel(100, 100, white));
    let mut label = layer(Tool::TranslateOverlay);
    label.text = Some("A sentence that would cover several lines in this box".into());
    label.color = Color::WHITE;
    c.set_translation(vec![label]);
    let rendered = c.render();
    assert!(rendered.pixels().any(|p| p[0] < 200));
    for (x, y, p) in rendered.enumerate_pixels() {
        if !(18..32).contains(&x) || !(12..28).contains(&y) {
            assert_eq!(*p, white, "overflow at {x}, {y}");
        }
    }
}

#[test]
fn translation_toggle_does_not_discard_later_drawings() -> Result<()> {
    let line = |text: &str| {
        let mut a = layer(Tool::TranslateOverlay);
        a.text = Some(text.to_owned());
        a
    };
    let mut c = Canvas::new(RgbaImage::new(64, 48));
    c.set_translation(vec![]);
    assert!(!c.can_undo());
    let a = c.add(layer(Tool::Arrow));
    c.redact(0, 0, 11, 8);
    let redacted = c.render();
    c.set_translation(vec![line("One"), line("Two")]);
    assert_eq!(c.render_without_translation(), redacted);
    c.undo();
    c.undo();
    c.set_translation(vec![line("One"), line("Two")]);
    let b = c.add(layer(Tool::Ellipse));
    c.select(&[b]);
    let before = c.annotations_json()?;
    c.set_translation(vec![line("Uno"), line("Dos")]);
    assert!(c.has_translation());
    let replaced = c.annotations_json()?;
    assert_eq!(replaced.as_array().unwrap().len(), 4);
    assert_eq!(replaced[2]["text"], "Uno");
    assert_eq!(replaced[2]["groupID"], replaced[3]["groupID"]);
    c.set_translation(vec![]);
    assert!(!c.has_translation());
    assert_eq!(c.selection(), &[b]);
    assert_eq!(c.annotations().map(Annotation::id).collect::<Vec<_>>(), [a, b]);
    c.undo();
    assert_eq!(c.annotations_json()?, replaced);
    c.undo();
    assert_eq!(c.annotations_json()?, before);
    c.redo();
    c.redo();
    assert!(!c.has_translation());
    Ok(())
}
