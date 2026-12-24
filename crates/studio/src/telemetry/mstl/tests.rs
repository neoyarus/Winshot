use super::*;
use crate::model::Rect;
use std::{fs, path::PathBuf};

// Synthetic little-endian records using CursorTelemetry.Encode's wire layout.
fn header() -> Vec<u8> {
    let json = br#"{"sourcePointSize":[800,400],"pixelSize":[1200,600],"frameRate":30,
        "cursorHiddenInVideo":true,"overlaysInTelemetry":true}"#;
    let mut bytes = b"MSTL".to_vec();
    bytes.extend(1u32.to_le_bytes());
    bytes.extend((json.len() as u32).to_le_bytes());
    bytes.extend(json);
    bytes
}

fn timed(bytes: &mut Vec<u8>, tag: u8, host: f64) {
    bytes.push(tag);
    bytes.extend(host.to_le_bytes());
}

fn position(bytes: &mut Vec<u8>, host: f64, x: f32, y: f32, button: Option<bool>) {
    timed(bytes, if button.is_some() { 2 } else { 1 }, host);
    if let Some(down) = button {
        bytes.extend([0, u8::from(down)]);
    }
    bytes.extend(x.to_le_bytes());
    bytes.extend(y.to_le_bytes());
}

fn key(bytes: &mut Vec<u8>, host: f64, down: bool, code: u16, modifiers: u32) {
    timed(bytes, 5, host);
    bytes.push(down.into());
    bytes.extend(code.to_le_bytes());
    bytes.extend(modifiers.to_le_bytes());
    let text = b"private text";
    bytes.push(text.len() as u8);
    bytes.extend(text);
}

#[test]
fn recorded_images_use_logical_hotspots_and_share_the_pause_clock() {
    use image::ImageEncoder;
    let mut png = vec![];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &[120, 60, 10, 128].repeat(36),
            6,
            6,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut bytes = header();
    bytes.push(4);
    bytes.extend(17u32.to_le_bytes());
    // Logical dimensions are 4 × 4, rendered at 150% display scale.
    for field in [1f32, 2., 4., 4.] {
        bytes.extend(field.to_le_bytes());
    }
    bytes.extend((png.len() as u32).to_le_bytes());
    bytes.extend(png);
    timed(&mut bytes, 6, 100.);
    position(&mut bytes, 100., 0.5, 0.5, None);
    let change = |bytes: &mut Vec<u8>, host: f64, id: u32| {
        timed(bytes, 3, host);
        bytes.extend(id.to_le_bytes());
    };
    change(&mut bytes, 100., 17);
    timed(&mut bytes, 7, 101.);
    change(&mut bytes, 102., 9);
    timed(&mut bytes, 8, 103.);
    bytes.extend(2f64.to_le_bytes());
    change(&mut bytes, 104., 99);
    let clip = decode(&bytes).unwrap();
    let image = clip.cursor_shapes.at(1.9).unwrap();
    assert_eq!(image.sample(-1., -2.), [60., 30., 5., 128.]);
    assert_eq!(image.sample(-1.1, -1.), [0.; 4]);
    assert_eq!(image.sample(0., 2.), [0.; 4]);
    assert!(clip.cursor_shapes.at(2.).is_none());
}

#[test]
fn first_frame_and_pauses_use_the_video_clock() {
    let mut bytes = header();
    position(&mut bytes, 90., 0.1, 0.2, None);
    timed(&mut bytes, 6, 100.);
    position(&mut bytes, 100., 0.25, 0.625, None);
    bytes.push(4);
    bytes.extend([0; 20]);
    bytes.extend(3u32.to_le_bytes());
    bytes.extend([1, 2, 3]);
    timed(&mut bytes, 3, 100.);
    bytes.extend(7u32.to_le_bytes());
    position(&mut bytes, 100.5, 0.5, 0.5, Some(true));
    timed(&mut bytes, 7, 101.);
    position(&mut bytes, 102., 0., 0., Some(true));
    key(&mut bytes, 103., true, 0x56, 1 << 18);
    timed(&mut bytes, 8, 105.);
    bytes.extend(4f64.to_le_bytes());
    position(&mut bytes, 105.25, 0.75, 0.75, Some(false));
    key(&mut bytes, 105.5, true, 0x53, (1 << 18) | (1 << 17));
    let result = decode(&bytes).unwrap();
    assert_eq!(result.times, [0., 0.5, 1.25]);
    assert_eq!(result.raw_position(0.25).unwrap().x, 0.375);
    assert_eq!(
        result.clicks,
        [Click {
            time: 0.5,
            at: Point::new(0.5, 0.5)
        }]
    );
    assert_eq!(result.scale, 1.5);
    assert!(!result.cursor_in_video && !result.shortcuts_in_video && !result.clicks_in_video);
    assert_eq!(
        result.keys,
        [Key {
            time: 1.5,
            label: "Ctrl+Shift+S".into()
        }]
    );
}

#[test]
fn legacy_commands_survive_without_importing_plain_text() {
    let mut bytes = header();
    position(&mut bytes, 40., 0., 0., None);
    for (index, (code, modifiers)) in [
        (0x09, 0),
        (0x20, 0),
        (0x30, 0),
        (0x41, 1 << 17),
        (0x27, 1 << 17),
        (0x74, 0),
        (0x0d, 0),
        (0x53, 1 << 18),
    ]
    .into_iter()
    .enumerate()
    {
        key(&mut bytes, 40.1 + index as f64 * 0.1, true, code, modifiers);
    }
    let track = decode(&bytes).unwrap();
    assert_eq!(
        track
            .keys
            .iter()
            .map(|k| k.label.as_str())
            .collect::<Vec<_>>(),
        ["Tab", "Shift+→", "F5", "Enter", "Ctrl+S"]
    );
    let labels = super::super::key_labels(&track.keys, true);
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].text, "Ctrl S");
}

#[test]
fn unanchored_tracks_merge_ties_and_ignore_private_key_text() {
    let mut bytes = header();
    position(&mut bytes, 300., -0.125, 0., None);
    position(&mut bytes, 301., 1., 1., None);
    position(&mut bytes, 301., 0.75, 0.25, None);
    key(&mut bytes, 301.2, true, 0x41, 0);
    key(&mut bytes, 301.3, true, 0x42, 1 << 17);
    key(&mut bytes, 301.4, true, 0x43, (1 << 18) | (1 << 19));
    key(&mut bytes, 301.5, false, 0x44, 1 << 19);
    key(&mut bytes, 301.6, true, 0xff, 1 << 18);
    key(&mut bytes, 302., true, 0x71, 1 << 19);
    let result = decode(&bytes).unwrap();
    assert_eq!(result.times, [0., 1.]);
    assert_eq!(
        result.points,
        [Point::new(-0.125, 0.), Point::new(0.75, 0.25)]
    );
    assert_eq!(
        result.keys,
        [Key {
            time: 2.,
            label: "Alt+F2".into()
        }]
    );
}

#[test]
fn baked_overlays_and_object_sizes_are_respected() {
    let json =
        br#"{"sourcePointSize":{"width":800,"height":400},"pixelSize":{"width":1000,"height":500},
        "cursorHiddenInVideo":false,"overlaysInTelemetry":false}"#;
    let mut bytes = header();
    bytes.truncate(8);
    bytes.extend((json.len() as u32).to_le_bytes());
    bytes.extend(json);
    position(&mut bytes, 7., 0.25, 0.5, Some(true));
    let result = decode(&bytes).unwrap();
    assert_eq!(result.scale, 1.25);
    assert!(result.cursor_in_video && result.clicks_in_video && result.shortcuts_in_video);
    assert_eq!(result.clicks.len(), 1);
}

#[test]
fn malformed_headers_fail_and_truncated_events_keep_only_the_complete_prefix() {
    let mut bytes = header();
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end]).is_none());
    }
    for (offset, bad) in [(0, b'X'), (4, 3), (11, 1), (12, b'?')] {
        let mut broken = bytes.clone();
        broken[offset] = bad;
        assert!(decode(&broken).is_none());
    }
    timed(&mut bytes, 6, 10.);
    position(&mut bytes, 10., 0.5, 0.5, None);
    let prefix = bytes.len();
    position(&mut bytes, 11., 0.75, 0.25, Some(true));
    for end in prefix..bytes.len() {
        let complete = decode(&bytes[..end]).unwrap();
        assert_eq!(complete.times, [0.]);
        assert!(complete.clicks.is_empty());
    }
    bytes.truncate(prefix);
    position(&mut bytes, f64::NAN, 0., 0., None);
    position(&mut bytes, 12., f32::INFINITY, 0., Some(true));
    let mut oversized = bytes.clone();
    oversized.push(4);
    oversized.extend([0; 20]);
    oversized.extend(u32::MAX.to_le_bytes());
    assert_eq!(decode(&oversized).unwrap().times, [0.]);
    bytes.push(0xff);
    position(&mut bytes, 14., 0.125, 0.25, None);
    assert_eq!(decode(&bytes).unwrap().times, [0.]);
}

struct Bundle(PathBuf);

impl Drop for Bundle {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_the_manifest_video_imports_the_camera_and_cursor() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let _bundle = Bundle(root.clone());
    let movie = root.join("Screen 1.2.mp4");
    let export = root.join("export.mp4");
    let lens = root.join("camera.mp4");
    for path in [&movie, &export, &lens] {
        fs::write(path, []).unwrap();
    }
    let mut bytes = header();
    position(&mut bytes, 77., 0., 0., Some(true));
    let track = root.join("cursor.mstl");
    fs::write(&track, &bytes).unwrap();
    let load = |path: &Path| Telemetry::load(path, 800., 400.);
    assert_eq!(load(&movie), Telemetry::default());
    let manifest = root.join("session.json");
    for invalid in [
        r#"{"version":2,"filename":"Screen 1.2.mp4"}"#,
        r#"{"version":1,"filename":"../Screen 1.2.mp4"}"#,
    ] {
        fs::write(&manifest, invalid).unwrap();
        assert_eq!(load(&movie), Telemetry::default());
    }
    fs::write(
        &manifest,
        r#"{"version":1,"filename":"Screen 1.2.mp4","status":"complete"}"#,
    )
    .unwrap();
    fs::write(
        root.join("camera-placement.json"),
        r#"[{"t":2,"x":0.5,"y":0.5,"s":0.2},{"t":0,"x":0.75,"y":0.25,"s":0.25}]"#,
    )
    .unwrap();
    let result = load(&movie);
    assert_eq!(result.clicks.len(), 1);
    let mix = root.join(format!("Screen 1.2_mixed_{}.mp4", uuid::Uuid::new_v4()));
    fs::write(&mix, []).unwrap();
    assert_eq!(load(&mix), result);
    let link = mix.with_extension("mix.json");
    fs::write(&link, r#"{"source":"Screen 1.2.mp4"}"#).unwrap();
    assert_eq!(load(&mix), result);
    fs::write(&link, r#"{"source":"Different.mp4"}"#).unwrap();
    assert_eq!(load(&mix), Telemetry::default());
    let fake = root.join("Screen 1.2_mixed_unrelated.mp4");
    fs::write(&fake, []).unwrap();
    assert_eq!(load(&fake), Telemetry::default());
    let camera = result.camera.unwrap();
    assert_eq!(camera.path, lens);
    assert_eq!(camera.frame, Some(Rect::new(0.6875, 0.125, 0.125, 0.25)));
    let placement = camera.placement.unwrap();
    assert_eq!(placement.at(1.99).center, Point::new(0.75, 0.25));
    assert_eq!(placement.at(2.).center, Point::new(0.5, 0.5));
    let camera_track = root.join("camera-placement.json");
    let original = fs::read(&camera_track).unwrap();
    assert!(CameraTrack::load(&camera_track, 0., 400.).is_none());
    assert!(CameraTrack::load(&camera_track, 800., f64::NAN).is_none());
    let mut oversized = original.clone();
    oversized.resize(8 * 1024 * 1024 + 1, b' ');
    for damaged in [b"[{".as_slice(), oversized.as_slice()] {
        fs::write(&camera_track, damaged).unwrap();
        let fallback = load(&movie);
        assert_eq!(fallback.clicks.len(), 1);
        let clip = fallback.camera.unwrap();
        assert_eq!(clip.path, lens);
        assert!(clip.placement.is_none() && clip.frame.is_none());
    }
    fs::write(&camera_track, &original).unwrap();
    assert_eq!(load(&export), Telemetry::default());
    assert_eq!(load(&lens), Telemetry::default());
    assert!(read_bounded(&track, 4).is_none());
    let partial = root.join("cursor.mstl.partial");
    fs::rename(&track, &partial).unwrap();
    let interrupted = load(&movie);
    assert!(!interrupted.has_pointer() && interrupted.clicks.is_empty());
    assert_eq!(interrupted.camera.unwrap().path, lens);
    fs::rename(&partial, &track).unwrap();
    fs::write(Telemetry::path(&movie), r#"{"scale":1.25}"#).unwrap();
    let named = load(&movie);
    assert_eq!(named.scale, 1.25);
    assert!(named.camera.is_none() && named.clicks.is_empty());
    assert_eq!(fs::read(track).unwrap(), bytes);
}

#[test]
fn sibling_camera_requires_a_named_track_or_a_matching_session() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let _bundle = Bundle(root.clone());
    let movie = root.join("Demo.mp4");
    let lens = root.join("Demo.camera.mp4");
    fs::write(&movie, []).unwrap();
    fs::write(&lens, []).unwrap();
    let load = || {
        Telemetry::load(&movie, 800., 400.)
            .camera
            .map(|clip| clip.path)
    };
    assert_eq!(load(), None);
    let sidecar = Telemetry::path(&movie);
    for data in [
        "{",
        "{}",
        r#"{"camera":"../Demo.camera.mp4"}"#,
        r#"{"camera":"missing.mp4"}"#,
    ] {
        fs::write(&sidecar, data).unwrap();
        assert_eq!(load(), None);
    }
    fs::write(&sidecar, r#"{"camera":"Demo.camera.mp4"}"#).unwrap();
    assert_eq!(load().as_ref(), Some(&lens));
    fs::remove_file(&sidecar).unwrap();
    let session = root.join("session.json");
    fs::write(&session, r#"{"version":1,"filename":"Different.mp4"}"#).unwrap();
    assert_eq!(load(), None);
    fs::write(&session, r#"{"version":1,"filename":"Demo.mp4"}"#).unwrap();
    assert_eq!(load(), Some(lens));
}
