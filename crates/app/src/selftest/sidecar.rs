//! Exercise the public recorder and Studio interfaces together, using only
//! synthetic events and empty files in an isolated temporary directory.

use anyhow::Result;
use std::fs;
use winshot_recording::{
    CameraPlacement, CursorSample, KeyLabel, Region, Sidecar, SidecarInfo, WebcamShape,
};
use winshot_studio::Telemetry;

#[test]
fn studio_opens_recorded_camera_and_input_metadata() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let video = dir.path().join("Demo 1.2.mp4");
    let camera = dir.path().join("Dedicated camera 1.2.mp4");
    fs::write(&video, [])?;
    fs::write(&camera, [])?;
    let recording = Sidecar {
        cursor_shapes: Default::default(),
        cursor: vec![
            CursorSample {
                ms: 0,
                x: -32,
                y: 96,
                click: false,
            },
            CursorSample {
                ms: 125,
                x: 200,
                y: 300,
                click: true,
            },
            CursorSample {
                ms: 125,
                x: 400,
                y: 150,
                click: false,
            },
        ],
        keys: vec![KeyLabel {
            ms: 1_750,
            label: "Ctrl+Shift+S".into(),
        }],
        info: SidecarInfo {
            version: 1,
            width: 800,
            height: 600,
            fps: 60,
            scale: 1.5,
            duration_ms: 2_000,
            cursor_in_video: true,
            clicks_in_video: false,
            shortcuts_in_video: true,
            audio: vec!["microphone".into(), "system".into()],
            camera: Some("Dedicated camera 1.2.mp4".into()),
            camera_frame: Some(Region {
                x: 400,
                y: 300,
                width: 200,
                height: 150,
            }),
            camera_shape: Some(WebcamShape::RoundedRect),
            camera_placement: vec![
                CameraPlacement {
                    t: 0.,
                    x: 0.34375,
                    y: 0.625,
                    s: 0.25,
                },
                CameraPlacement {
                    t: 1.,
                    x: 0.8,
                    y: 0.25,
                    s: 0.125,
                },
            ],
        },
    };
    fs::write(Sidecar::path_for(&video), serde_json::to_vec(&recording)?)?;
    assert_eq!(Sidecar::load(&video)?, recording);
    // A resized movie still uses the original coordinates in its sidecar.
    let loaded = Telemetry::load(&video, 400., 300.);
    assert_eq!(loaded.times, [0., 0.125]);
    assert_eq!((loaded.points[0].x, loaded.points[1].x), (-0.04, 0.5));
    assert_eq!(loaded.clicks.len(), 1);
    let click = loaded.clicks[0];
    assert_eq!((click.time, click.at.x, click.at.y), (0.125, 0.25, 0.5));
    assert_eq!(loaded.keys[0].time, 1.75);
    assert_eq!(loaded.keys[0].label, "Ctrl+Shift+S");
    assert!(loaded.cursor_in_video && loaded.shortcuts_in_video && !loaded.clicks_in_video);
    assert_eq!(loaded.scale, 1.5);
    let clip = loaded.camera.unwrap();
    assert_eq!(clip.path, camera);
    assert!(clip.rounded);
    let frame = clip.frame.unwrap();
    assert_eq!(
        (frame.x, frame.y, frame.w, frame.h),
        (0.25, 0.5, 0.1875, 0.25)
    );

    // Removing a camera must leave the shortcuts and pointer available.
    fs::remove_file(camera)?;
    let loaded = Telemetry::load(&video, 400., 300.);
    assert!(loaded.camera.is_none());
    assert!(loaded.has_pointer() && !loaded.keys.is_empty());
    Ok(())
}
