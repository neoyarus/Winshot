use anyhow::Result;
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use winshot_canvas::{Canvas, Tool};

#[test]
fn large_load_keeps_the_last_500_undo_steps_and_paste_is_one_edit() -> Result<()> {
    const COUNT: usize = 10_000;
    let data = Value::Array((0..COUNT).map(|i| json!({"tool":Tool::Line,"startX":i})).collect());
    let mut canvas = Canvas::new(RgbaImage::new(32, 32));
    canvas.load_annotations(data.clone())?;
    let loaded = canvas.revision();
    for _ in 0..500 {
        assert!(canvas.can_undo());
        canvas.undo();
    }
    assert!(!canvas.can_undo());
    assert_eq!(canvas.annotations().count(), COUNT - 500);
    assert_eq!(canvas.annotations().last().unwrap().start.x, (COUNT - 501) as f64);
    for _ in 0..500 {
        assert!(canvas.can_redo());
        canvas.redo();
    }
    assert!(!canvas.can_redo());
    assert_eq!(canvas.revision(), loaded);
    assert_eq!(canvas.annotations().count(), COUNT);

    canvas.paste_annotations(&data)?;
    let pasted = canvas.revision();
    assert_eq!(canvas.selection().len(), COUNT);
    assert_eq!(canvas.annotations().count(), COUNT * 2);
    assert_eq!(canvas.annotations().last().unwrap().start.x, (COUNT + 9) as f64);
    canvas.undo();
    assert!(canvas.selection().is_empty());
    assert_eq!(canvas.annotations().count(), COUNT);
    assert_eq!(canvas.revision(), loaded);
    canvas.redo();
    assert_eq!(canvas.revision(), pasted);
    assert_eq!(canvas.annotations().count(), COUNT * 2);
    // Crossing from ordinary edits into restored layers and back must retain
    // the original layer identities and invalidate redo after a new branch.
    canvas.undo();
    canvas.undo();
    assert_eq!(canvas.annotations().count(), COUNT - 1);
    canvas.redo();
    assert_eq!(canvas.revision(), loaded);
    canvas.paste_annotations(&json!([{"tool":Tool::Rectangle}]))?;
    assert!(!canvas.can_redo());
    assert_eq!(canvas.annotations().count(), COUNT + 1);
    Ok(())
}

#[test]
fn restored_censors_follow_image_layers_across_undo_and_redo() -> Result<()> {
    let red = Rgba([255, 0, 0, 255]);
    let blue = Rgba([0, 0, 255, 255]);
    let mut canvas = Canvas::new(RgbaImage::from_pixel(32, 32, red));
    canvas.add_image(RgbaImage::from_pixel(32, 32, blue));
    let stamp = canvas.annotations_json()?[0].clone();
    let censor = json!({"tool":Tool::Pixelate, "startX":0, "startY":0, "endX":32, "endY":32});
    canvas.load_annotations(json!([censor, stamp]))?;
    let pixel = |c: &Canvas| c.annotations().next().unwrap().baked.as_ref().unwrap().image()[(0, 0)];
    assert_eq!(pixel(&canvas), blue);
    canvas.undo();
    assert_eq!(pixel(&canvas), red);
    canvas.redo();
    assert_eq!(pixel(&canvas), blue);
    Ok(())
}

#[test]
fn rejected_loads_and_pastes_do_not_change_the_canvas_or_history() -> Result<()> {
    let mut canvas = Canvas::new(RgbaImage::new(16, 16));
    canvas.load_annotations(json!([{"tool":Tool::Line}]))?;
    let initial = canvas.annotations_json()?;
    let revision = canvas.revision();
    let invalid = json!([
        {"tool": Tool::Line},
        {"tool": Tool::Blur, "endX": 100_000, "endY": 100_000},
    ]);
    assert!(canvas.paste_annotations(&invalid).is_err());
    assert!(canvas.load_annotations(invalid).is_err());
    assert_eq!(canvas.revision(), revision);
    assert_eq!(canvas.annotations_json()?, initial);
    canvas.undo();
    assert_eq!(canvas.annotations().count(), 0);
    Ok(())
}
