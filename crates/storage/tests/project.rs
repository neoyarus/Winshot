use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Read, Write};
use tempfile::tempdir;
use winshot_storage::{Export, Project, encode_image};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

fn pixels(color: u8) -> RgbaImage {
    RgbaImage::from_pixel(72, 48, Rgba([color, 50, 150, 236]))
}

fn png(color: u8) -> Vec<u8> {
    encode_image(&pixels(color), &Export::default()).unwrap()
}

#[test]
fn opens_the_original_wpf_snapshot_writer_output() -> Result<()> {
    // Created with Winshot 1.0.14's MacshotProjectFile.Snapshot.Encoded from
    // synthetic RGBA bitmaps and text, without any desktop or user content.
    let project = Project::from_bytes(include_bytes!("fixtures/wpf-v1.winshot"))?;
    assert_eq!(project.scale, 1.5);
    assert_eq!(project.image.dimensions(), (96, 58));
    assert_eq!(project.image[(0, 0)].0, [244, 71, 20, 255]);
    assert_eq!(project.composite()[(0, 0)][3], 0);
    assert_eq!(project.annotations.as_array().unwrap().len(), 3);
    assert!(project.annotations[0]["stampImagePNG"].is_string());
    assert_eq!(project.annotations[1]["tool"], 9);
    assert_eq!(project.annotations[1]["startX"], 1.25);
    assert!(project.annotations[1]["bakedBlurPNG"].is_string());
    let rtf = STANDARD.decode(
        project.annotations[2]["attributedTextRTF"]
            .as_str()
            .unwrap(),
    )?;
    assert!(rtf.starts_with(br"{\rtf1"));
    assert_eq!(project.edit["effectsBrightness"], 0.125);
    let saved = Project::from_bytes(&project.to_bytes()?)?;
    assert_eq!(saved.annotations, project.annotations);
    assert_eq!(saved.edit, project.edit);
    Ok(())
}

fn archive(raw: &[u8], flattened: Option<&[u8]>, entries: &[(&str, &[u8])]) -> Vec<u8> {
    // Independent wire fixture with a forward-compatible manifest and no
    // extra flags, matching the layout written by the WPF version.
    let manifest = json!({
        "format": "com.sw33tlie.winshot.project",
        "version": 90210, "unknown": true, "imagePointWidth": 0.125, "imagePointHeight": 999999
    });
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, bytes: &[u8]| {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(name, options).unwrap();
        zip.write_all(bytes).unwrap();
    };
    add("manifest.json", &serde_json::to_vec(&manifest).unwrap());
    add("image.png", raw);
    if let Some(data) = flattened {
        add("flattened.png", data);
    }
    for (name, data) in entries {
        add(name, data);
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn editable_project_round_trips_and_writes_windows_point_coordinates() -> Result<()> {
    let directory = tempdir()?;
    let path = directory.path().join("save.WINSHOT");
    let mut project = Project::new(pixels(12));
    project.scale = 2.;
    project.flattened = Some(RgbaImage::from_pixel(100, 76, Rgba([75, 64, 120, 255])));
    project.annotations = json!([
        {
            "tool": 9, "startX": 10., "startY": 22., "endX": 70., "endY": 32.,
            "rotation": 0.87, "strokeWidth": 3., "bakedBlurPNG": STANDARD.encode(png(0)),
            "points": [[4., 8.], [12., 20.]], "controlPointXY": [4., 6.], "pressures": [0.1, 0.8],
            "measureCalibration": {"pointsPerUnit": 31., "unit": "mm"}
        }
    ]);
    project.edit = json!({"effectsBrightness": 0.2, "beautifyPadding": 40, "customBeautifyBackgroundPNG": STANDARD.encode(png(45))});
    project.save(&path)?;
    let (saved, recovered) = Project::open_with_recovery(&path)?;
    assert!(!recovered);
    assert_eq!(saved.image, project.image);
    assert_eq!(saved.flattened, project.flattened);
    assert_eq!(saved.scale, 2.);
    assert_eq!(saved.annotations, project.annotations);
    assert_eq!(saved.edit, project.edit);

    let mut zip = ZipArchive::new(fs::File::open(path)?)?;
    assert_eq!(zip.len(), 5);
    let mut read_json = |name: &str| -> Result<Value> {
        let mut bytes = Vec::new();
        zip.by_name(name)?.read_to_end(&mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    };
    let manifest = read_json("manifest.json")?;
    assert_eq!(manifest["format"], "com.sw33tlie.winshot.project");
    assert_eq!(manifest["version"], 1);
    assert_eq!(manifest["imagePointWidth"], 36.);
    assert_eq!(manifest["imagePointHeight"], 24.);
    let layers = read_json("annotations.json")?;
    assert_eq!(layers[0]["startY"], 22.);
    assert_eq!(layers[0]["points"][1][1], 20.);
    assert_eq!(layers[0]["strokeWidth"], 3.);
    assert_eq!(layers[0]["measureCalibration"]["pointsPerUnit"], 31.);
    assert_eq!(layers[0]["pressures"][1], 0.8);
    assert_eq!(read_json("edit.json")?["beautifyPadding"], 40);
    Ok(())
}

#[test]
fn recovery_distinguishes_damaged_edits_from_an_unedited_project() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("capture.winshot");
    let raw = png(181);
    let flat = png(0);
    fs::write(&path, archive(&raw, Some(&flat), &[]))?;
    let (plain, recovered) = Project::open_with_recovery(&path)?;
    assert!(!recovered);
    assert!(!plain.has_edits());
    assert_eq!(plain.image, pixels(181));

    let broken = [("annotations.json", b"{broken".as_slice())];
    let source = archive(&raw, Some(&flat), &broken);
    fs::write(&path, &source)?;
    let (copy, recovered) = Project::open_with_recovery(&path)?;
    assert!(recovered);
    assert!(!copy.has_edits());
    assert_eq!(copy.image, pixels(0));
    assert_eq!(Project::open(&path)?.image, copy.image);
    assert_eq!(fs::read(&path)?, source);

    fs::write(&path, archive(&raw, None, &broken))?;
    assert!(Project::open_with_recovery(&path).is_err());
    Ok(())
}

#[test]
fn unusable_edits_never_reveal_original_pixels() -> Result<()> {
    let raw = png(181);
    let flat = png(0);
    for (name, data) in [
        ("annotations.json", "{broken"),
        ("annotations.json", "{}"),
        ("annotations.json", "[{\"tool\":999}]"),
        ("annotations.json", "[{\"tool\":9,\"tool\":1}]"),
        ("annotations.json", "[{\"tool\":4,\"startX\":17}]"),
        (
            "annotations.json",
            "[{\"tool\":1,\"bakedBlurPNG\":\"AQIDBA==\"}]",
        ),
        (
            "annotations.json",
            "[{\"tool\":7,\"attributedTextRTF\":\"oops\"}]",
        ),
        ("edit.json", "[false]"),
        ("edit.json", "{\"customBeautifyBackgroundPNG\":\"AQID\"}"),
        (
            "edit.json",
            "{\"customBeautifyBackgroundPNG\":\"AQID\",\"customBeautifyBackgroundPNG\":null}",
        ),
    ] {
        let sidecars = [(name, data.as_bytes())];
        let fallback = Project::from_bytes(&archive(&raw, Some(&flat), &sidecars))?;
        assert_eq!(fallback.image, pixels(0));
        assert!(!fallback.has_edits());
        assert!(Project::from_bytes(&archive(&raw, None, &sidecars)).is_err());
    }
    Ok(())
}

#[test]
fn compatible_manifest_and_valid_original_survive_broken_optional_preview() -> Result<()> {
    let raw = png(81);
    let project = Project::from_bytes(&archive(
        &raw,
        Some(b"broken"),
        &[("annotations.json", b"[{\"tool\":1}]")],
    ))?;
    assert_eq!(project.scale, 1.);
    assert_eq!(project.image, pixels(81));
    assert!(project.flattened.is_none());
    assert!(project.has_edits());
    Ok(())
}

#[test]
fn newer_fields_on_supported_layers_round_trip_but_unknown_tools_require_a_render() -> Result<()> {
    let raw = png(95);
    let flat = png(3);
    let mut layers = json!([{
        "tool":9, "startX":2, "startY":3, "endX":68, "endY":39,
        "futureStyle":{"mode":"dither", "channels":[0, 1, 3]}
    }]);
    let edit = json!({"effectsBrightness":0.125, "futureEffect":{"enabled":true}});
    let bytes = archive(
        &raw,
        Some(&flat),
        &[
            ("annotations.json", &serde_json::to_vec(&layers)?),
            ("edit.json", &serde_json::to_vec(&edit)?),
            ("future.bin", b"extension data"),
        ],
    );
    let original = Project::from_bytes(&bytes)?;
    let saved = Project::from_bytes(&original.to_bytes()?)?;
    assert_eq!(saved.image, pixels(95));
    assert_eq!(saved.annotations, layers);
    assert_eq!(saved.edit, edit);
    layers.as_array_mut().unwrap().push(json!({"tool": 721}));
    let layers = serde_json::to_vec(&layers)?;
    let invalid = [("annotations.json", layers.as_slice())];
    let copy = Project::from_bytes(&archive(&raw, Some(&flat), &invalid))?;
    assert_eq!(copy.image, pixels(3));
    assert!(!copy.has_edits());
    assert!(Project::from_bytes(&archive(&raw, None, &invalid)).is_err());
    Ok(())
}

#[test]
fn duplicate_components_only_invalidate_the_affected_part() -> Result<()> {
    let raw = png(77);
    let flat = png(0);
    let duplicate = |name: &str| {
        // ZipWriter rejects duplicate names. Rename a placeholder in the
        // local header and central directory after constructing the archive.
        let alias = "x".repeat(name.len());
        let mut bytes = archive(
            &raw,
            Some(&flat),
            &[
                ("annotations.json", br#"[{"tool":1}]"#),
                (&alias, br#"[{"tool":2}]"#),
            ],
        );
        for _ in 0..2 {
            let offset = bytes
                .windows(alias.len())
                .position(|w| w == alias.as_bytes())
                .unwrap();
            bytes[offset..offset + name.len()].copy_from_slice(name.as_bytes());
        }
        bytes
    };
    assert!(Project::from_bytes(&duplicate("manifest.json")).is_err());
    assert!(Project::from_bytes(&duplicate("image.png")).is_err());
    let recovered = Project::from_bytes(&duplicate("annotations.json"))?;
    assert_eq!(recovered.image, pixels(0));
    assert!(!recovered.has_edits());
    let editable = Project::from_bytes(&duplicate("flattened.png"))?;
    assert!(editable.flattened.is_none());
    assert_eq!(editable.image, pixels(77));
    assert_eq!(editable.annotations[0]["tool"], 1);
    Ok(())
}

#[test]
fn forged_sidecar_lengths_never_open_the_raw_capture() -> Result<()> {
    let raw = png(11);
    let flat = png(0);
    for claimed in [0_u32, 1, 128 * 1024 * 1024 + 1] {
        let mut bytes = archive(
            &raw,
            Some(&flat),
            &[("annotations.json", br#"[{"tool":1}]"#)],
        );
        // Forge matching local and central sizes, including a tiny size
        // followed by a larger deflate stream.
        let central = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        let local = u32::from_le_bytes(bytes[central + 42..central + 46].try_into()?) as usize;
        bytes[central + 24..central + 28].copy_from_slice(&claimed.to_le_bytes());
        bytes[local + 22..local + 26].copy_from_slice(&claimed.to_le_bytes());
        let recovered = Project::from_bytes(&bytes)?;
        assert_eq!(recovered.image, pixels(0));
        assert!(!recovered.has_edits());
    }
    Ok(())
}

#[test]
fn reject_unsafe_pngs_archives_and_failed_replacement() -> Result<()> {
    assert!(Project::from_bytes(&[0x12, 0x34, 0x56]).is_err());
    let raw = png(50);
    let mut too_large = raw.clone();
    too_large[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut animated = raw.clone();
    animated.splice(33..33, b"\0\0\0\0acTL\0\0\0\0".iter().copied());
    for bad_image in [
        &b"not a png"[..],
        &raw[..raw.len() - 2],
        &[&raw[..], b"extra"].concat(),
        &too_large,
        &animated,
    ] {
        assert!(Project::from_bytes(&archive(bad_image, None, &[])).is_err());
    }
    let dir = tempdir()?;
    let path = dir.path().join("shot.winshot");
    let mut project = Project::new(pixels(181));
    project.save(&path)?;
    let original = fs::read(&path)?;
    project.annotations = json!([{"tool": 51}]);
    assert!(project.save(&path).is_err());
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}
