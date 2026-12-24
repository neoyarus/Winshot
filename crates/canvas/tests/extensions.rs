use anyhow::Result;
use image::RgbaImage;
use serde_json::{Value, json};
use winshot_canvas::{Canvas, Tool};

fn canvas() -> Canvas {
    Canvas::new(RgbaImage::new(210, 130))
}

#[test]
fn unknown_settings_follow_each_layer_across_edits_clipboard_history_and_save() -> Result<()> {
    let mut original = canvas();
    let first = json!({"blendMode":"darken", "curve":[1,2,3]});
    let second = json!({"blendMode":"screen", "opacity":0.4});
    original.load_annotations(json!([
        {"tool":Tool::Line, "startX":14, "startY":25, "endX":75, "endY":42, "futureStyle":first},
        {"tool":Tool::Rectangle, "startX":110, "startY":45, "endX":135, "endY":90, "futureStyle":second},
    ]))?;
    let ids: Vec<_> = original.annotations().map(|layer| layer.id()).collect();
    original.crop(4, 5, 200, 120);
    let moved = original.annotations_json()?;
    assert_eq!(moved[0]["startX"], 10.);
    assert_eq!(moved[0]["futureStyle"], first);
    assert_eq!(moved[1]["futureStyle"], second);

    // Change the stacking order in the copy, using just the public clipboard
    // representation. No system clipboard or desktop data is involved.
    original.select(&[ids[1], ids[0]]);
    let clipboard = original.copy_selection().unwrap();
    let mut destination = canvas();
    destination.paste_annotations(&clipboard)?;
    let pasted = destination.annotations_json()?;
    assert_eq!(pasted[0]["tool"], json!(Tool::Rectangle));
    assert_eq!(pasted[0]["futureStyle"], second);
    assert_eq!(pasted[1]["tool"], json!(Tool::Line));
    assert_eq!(pasted[1]["startX"], 20.);
    assert_eq!(pasted[1]["futureStyle"], first);

    let first_pasted = destination.selection()[0];
    destination.select(&[first_pasted]);
    destination.delete_selection();
    let remaining = destination.annotations_json()?;
    assert_eq!(remaining.as_array().unwrap().len(), 1);
    assert_eq!(remaining[0]["futureStyle"], first);
    destination.undo();
    assert_eq!(destination.annotations_json()?, pasted);
    destination.redo();
    assert_eq!(destination.annotations_json()?, remaining);
    let line = destination.annotations().next().unwrap().id();
    destination.select(&[line]);
    destination.duplicate_selection();
    let saved = destination.annotations_json()?;
    assert_eq!(saved[1]["futureStyle"], first);
    assert_eq!(saved[1]["startX"], 30.);
    let mut reopened = canvas();
    let bytes = serde_json::to_vec(&saved)?;
    reopened.load_annotations(serde_json::from_slice::<Value>(&bytes)?)?;
    assert_eq!(reopened.annotations_json()?, saved);
    Ok(())
}
