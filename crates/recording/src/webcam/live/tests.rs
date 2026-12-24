use super::*;
use crate::{
    Sidecar, SidecarInfo, WebcamPosition, WebcamShape, sidecar::SidecarWriter, testing::TempDir,
};

const REGION: Region = Region {
    x: -1820,
    y: 132,
    width: 1200,
    height: 800,
};

fn camera(config: &Webcam) -> LiveCamera {
    LiveCamera::new(config, REGION, Arc::default(), mpsc::channel().0)
}

fn separate() -> Webcam {
    Webcam {
        size: 200,
        position: WebcamPosition::Free { x: 0.75, y: 0.5 },
        output: WebcamOutput::SeparateFile,
        ..Default::default()
    }
}

fn square(x: i32, y: i32, side: u32) -> Region {
    Region {
        x,
        y,
        width: side,
        height: side,
    }
}

#[test]
fn live_handles_share_a_bounded_relative_rectangle() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<LiveCamera>();
    let config = separate();
    let live = camera(&config);
    assert_eq!(live.region(), REGION);
    assert_eq!(live.frame(), config.frame(REGION.width, REGION.height));
    let handle = live.clone();
    handle.set_frame(Region {
        x: i32::MIN,
        y: i32::MAX,
        width: 300,
        height: 100,
    });
    assert_eq!(live.frame(), square(0, 700, 100));
    handle.set_frame(square(i32::MAX, -2, u32::MAX));
    assert_eq!(live.frame(), square(400, 0, 800));
    live.set_frame(square(-4, -4, 0));
    assert_eq!(handle.frame(), square(0, 0, 2));
    live.stop();
    handle.set_frame(square(50, 50, 70));
    assert_eq!(handle.frame(), square(0, 0, 2));
    assert!(handle.is_finished());
}

#[test]
fn stationary_separate_camera_keeps_its_exact_initial_position_and_baked_has_no_track() {
    let live = camera(&separate());
    let (initial, track) = live.take_placement();
    assert_eq!(initial, square(800, 300, 200));
    assert_eq!(
        track,
        [CameraPlacement {
            t: 0.,
            x: 0.75,
            y: 0.5,
            s: 0.25
        }]
    );
    let baked = camera(&Webcam::default());
    baked.set_at(square(70, 80, 90), SECOND);
    assert!(baked.take_placement().1.is_empty());
    assert!(
        serde_json::to_value(SidecarInfo::default())
            .unwrap()
            .get("camera_placement")
            .is_none()
    );
}

#[test]
fn the_streamed_sidecar_uses_paused_media_time_and_one_initial_sample() -> anyhow::Result<()> {
    let live = camera(&separate());
    let timeline = live.0.timeline.clone();
    live.set_at(square(200, 200, 200), 8 * SECOND); // Move before the first screen frame.
    lock(&timeline).begin(10 * SECOND);
    live.set_at(square(400, 200, 200), 11 * SECOND);
    live.set_at(square(500, 200, 200), 11 * SECOND + SECOND / 120);
    lock(&timeline).pause(12 * SECOND);
    live.set_at(square(100, 0, 400), 13 * SECOND);
    live.set_at(square(400, 0, 400), 14 * SECOND);
    lock(&timeline).resume(17 * SECOND);
    live.set_at(square(800, 200, 200), 18 * SECOND);
    live.stop();
    let (initial, placement) = live.take_placement();
    assert_eq!(initial, square(200, 200, 200));
    assert_eq!(
        placement,
        [
            CameraPlacement {
                t: 0.,
                x: 0.25,
                y: 0.375,
                s: 0.25
            },
            CameraPlacement {
                t: 1.,
                x: 0.50,
                y: 0.375,
                s: 0.25
            },
            CameraPlacement {
                t: 2.,
                x: 0.50,
                y: 0.25,
                s: 0.50
            },
            CameraPlacement {
                t: 3.,
                x: 0.75,
                y: 0.375,
                s: 0.25
            },
        ]
    );
    let dir = TempDir::new("live-placement");
    let video = dir.file("scene.mp4");
    let info = SidecarInfo {
        camera: Some("scene.camera.mp4".into()),
        camera_frame: Some(initial),
        camera_placement: placement,
        ..Default::default()
    };
    SidecarWriter::new(&video, timeline, (REGION.x, REGION.y))?.finish(&info)?;
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(Sidecar::path_for(&video))?)?;
    assert_eq!(
        raw["camera_placement"][2],
        serde_json::json!({"t":2., "x":0.5, "y":0.25, "s":0.5})
    );
    assert_eq!(Sidecar::load(&video)?.info, info);
    Ok(())
}

#[test]
fn placement_limit_retains_start_and_final_correction() {
    let live = camera(&separate());
    lock(&live.0.timeline).begin(0);
    for i in 1..=60_000 {
        live.set_at(square(i % 900, 150, 100), i64::from(i) * SECOND / 30);
    }
    let (_, track) = live.take_placement();
    assert!(track.len() <= MAX_PLACEMENTS);
    assert_eq!(track.first().unwrap().t, 0.);
    assert_eq!(track.last(), Some(&placement(REGION, live.frame(), 2000.)));
    assert!(track.windows(2).all(|p| p[0].t < p[1].t));
}

#[test]
fn shared_preview_is_masked_mirrored_bounded_and_cleared_on_shutdown() {
    let config = Webcam {
        size: 60,
        mirror: true,
        shape: WebcamShape::Circle,
        ..separate()
    };
    let (events, wait) = mpsc::channel();
    let live = LiveCamera::new(&config, REGION, Arc::default(), events);
    let source = Arc::new(Bitmap {
        width: 60,
        height: 60,
        data: (0..3600)
            .flat_map(|i| [25, 85, (i % 60) as u8, 0])
            .collect(),
    });
    let draw = || {
        let tap = PreviewTap::start(live.clone(), &config).unwrap();
        // Synchronous handoff just for the test. Production uses try_send.
        tap.sender.as_ref().unwrap().send(source.clone()).unwrap();
        drop(tap);
    };
    draw();
    let image = live.clone().take_preview().unwrap();
    assert_eq!(image.side, 60);
    assert_eq!(&image.rgba[..4], [0; 4]);
    let center = (30 * 60 + 25) * 4;
    assert_eq!(&image.rgba[center..center + 4], [34, 85, 25, 255]);
    assert!(
        image
            .rgba
            .chunks_exact(4)
            .all(|p| p[..3].iter().all(|c| *c <= p[3]))
    );
    assert!(live.take_preview().is_none());
    draw();
    live.set_frame(square(0, 0, 800));
    draw();
    let latest = live.take_preview().unwrap();
    assert_eq!(latest.side, MAX_PREVIEW_SIDE as usize);
    assert!(live.take_preview().is_none());
    live.publish(latest);
    live.stop();
    live.stop();
    live.publish(image);
    assert!(live.take_preview().is_none());
    assert!(lock(&live.0.preview).is_none());
    assert!(matches!(wait.try_recv(), Ok(Event::Stop)));
    assert!(wait.try_recv().is_err());
}
