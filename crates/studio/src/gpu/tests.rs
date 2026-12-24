use super::*;
use crate::model::*;
use crate::render::Options;
use crate::telemetry::Telemetry;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageEncoder;

fn pattern(w: usize, h: usize, period: usize) -> Image {
    let mut image = Image::new(w, h);
    for (i, pixel) in image.px.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        pixel.copy_from_slice(&[
            (x * 3 + y * 7) as u8,
            (x ^ (y * 3)) as u8,
            if (x / period + y / period).is_multiple_of(2) {
                0
            } else {
                255
            },
            255,
        ]);
    }
    image
}

fn compare(cpu: &Image, gpu: &Image, case: &str) -> u8 {
    assert_eq!((cpu.w, cpu.h), (gpu.w, gpu.h));
    let mut worst = (0, 0);
    let mut exceptions = 0;
    for (i, (&a, &b)) in cpu.px.iter().zip(&gpu.px).enumerate() {
        let delta = a.abs_diff(b);
        exceptions += usize::from(delta > 3);
        if delta > worst.0 {
            worst = (delta, i);
        }
    }
    let (delta, i) = worst;
    assert!(
        exceptions == 0,
        "{case}: {exceptions} channels differ by more than 3, largest {delta} at ({}, {}) channel {} ({} vs {})",
        i / 4 % cpu.w,
        i / 4 / cpu.w,
        i % 4,
        cpu.px[i],
        gpu.px[i]
    );
    delta
}

fn telemetry() -> Telemetry {
    let mut png = vec![];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &pattern(9, 14, 2).px,
            9,
            14,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    let json = serde_json::json!({
        "cursor": [
            {"ms":0,"x":55,"y":40}, {"ms":480,"x":60,"y":56,"click":true},
            {"ms":545,"x":65,"y":58}, {"ms":600,"x":265,"y":130}, {"ms":700,"x":275,"y":130}
        ],
        "keys": [{"ms":480,"label":"Ctrl+S"}],
        "cursor_shapes": {
            "images": [{"png":STANDARD.encode(png),"hotspot":[2,3]}],
            "events": [{"ms":0,"id":1},{"ms":620,"id":0}]
        }
    });
    Telemetry::parse(&serde_json::to_vec(&json).unwrap(), 320.0, 180.0).unwrap()
}

#[test]
fn hardware_and_warp_match_the_cpu_scene() {
    // Compile separately so a bad shader can never turn the device checks into skips.
    Bytecode::compile().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("art.png");
    pattern(530, 390, 4).save(&path);
    let telemetry = telemetry();
    let content = pattern(320, 180, 3);
    let small = pattern(160, 90, 3);
    let webcam = pattern(96, 54, 7);

    for (name, driver) in [
        ("Hardware", D3D_DRIVER_TYPE_HARDWARE),
        ("WARP", D3D_DRIVER_TYPE_WARP),
    ] {
        let mut gpu = match Gpu::new(driver) {
            Ok(gpu) => gpu,
            Err(error) => {
                // Device creation has a Windows error if the adapter/driver is unavailable.
                assert!(error.is::<windows::core::Error>(), "{name}: {error:#}");
                eprintln!("Skipping {name}: {error:#}");
                continue;
            }
        };
        let mut biggest = 0;
        let mut cache = Cache::default();
        let backgrounds = [
            BackgroundKind::Gradient,
            BackgroundKind::Color,
            BackgroundKind::Wallpaper,
            BackgroundKind::Image,
        ];
        for (i, background) in backgrounds.into_iter().enumerate() {
            let mut project = Project::new(2.0, Look::default());
            project.crop = Rect::new(0.03, 0.02, 0.89, 0.91);
            let look = &mut project.look;
            look.frame.enabled = true;
            look.frame.border = true;
            look.frame.corner_radius = 93.0;
            look.frame.background.kind = background;
            look.frame.background.gradient_id = "mesh-0".into();
            look.frame.background.image_name = match background {
                BackgroundKind::Wallpaper => Some(path.to_string_lossy().into_owned()),
                BackgroundKind::Image => Some("art.png".into()),
                _ => None,
            };
            look.frame.background.blur = 0.27;
            look.cursor.size = 2.0;
            look.cursor.smoothing = 0.0;
            look.cursor.sway = 0.25;
            look.cursor.motion_blur = 1.0;
            look.cursor.appearance = [
                CursorAppearance::System,
                CursorAppearance::Ring,
                CursorAppearance::Dot,
                CursorAppearance::System,
            ][i];
            look.cursor.click_effect = [
                ClickEffect::None,
                ClickEffect::Ring,
                ClickEffect::Ripple,
                ClickEffect::Spotlight,
            ][i];
            look.zoom.motion_blur = 1.0;
            look.camera.shape = [
                CameraShape::Vertical,
                CameraShape::RoundedSquare,
                CameraShape::RoundedRect,
                CameraShape::Circle,
            ][i];
            look.camera.mirror = i % 2 == 0;
            look.camera.size = 0.36;
            look.captions.background = i % 2 == 0;
            project.zooms.push(Zoom {
                start_time: 0.4,
                end_time: 1.2,
                zoom_level: 2.3,
                center: Point::new(0.41, 0.42),
                ..Default::default()
            });
            project.captions.push(Caption {
                end_time: 2.0,
                text: "Studio caption".into(),
                ..Default::default()
            });
            project.texts.push(Text {
                end_time: 2.0,
                text: "A title".into(),
                outline_enabled: true,
                font_size: 78.0,
                rect: Rect::new(0.06, 0.15, 0.42, 0.2),
                ..Default::default()
            });
            for (style, rect) in [
                (CensorStyle::Blur, Rect::new(0.12, 0.16, 0.43, 0.41)),
                (CensorStyle::Pixelate, Rect::new(0.31, 0.21, 0.47, 0.33)),
                (CensorStyle::Solid, Rect::new(0.43, 0.15, 0.35, 0.42)),
            ] {
                project.censors.push(Censor {
                    start_time: 0.5,
                    end_time: 1.8,
                    rect,
                    style,
                    ..Default::default()
                });
            }
            for (scale, input) in [(1.0, &content), (0.59, &small)] {
                let scene = Scene::new(
                    &project,
                    &telemetry,
                    (320.0, 180.0),
                    Options::export(scale),
                    directory.path(),
                );
                for pair in [[0.0, 0.5], [0.576, 0.61], [0.76, 1.8]] {
                    for (slot, time) in pair.into_iter().enumerate() {
                        gpu.submit(
                            &scene,
                            &mut cache,
                            input,
                            Some(&webcam),
                            time,
                            (slot, Channels::Rgba),
                        )
                        .unwrap();
                    }
                    for (slot, time) in pair.into_iter().enumerate() {
                        let expected = scene.render(&mut cache, input, Some(&webcam), time);
                        let actual = gpu.read(slot).unwrap();
                        biggest = biggest.max(compare(
                            &expected,
                            &actual,
                            &format!("{name} {background:?}, scale {scale}, time {time}"),
                        ));
                    }
                }
            }
        }
        // The first frame of a full-opacity mask must be black even when a previous frame is queued.
        let mut project = Project::new(2.0, Look::default());
        project.censors.push(Censor {
            start_time: 1.0,
            end_time: 2.0,
            rect: Rect::UNIT,
            style: CensorStyle::Solid,
            ..Default::default()
        });
        let scene = Scene::new(
            &project,
            &Telemetry::default(),
            (320.0, 180.0),
            Options::export(1.0),
            directory.path(),
        );
        gpu.submit(
            &scene,
            &mut cache,
            &content,
            None,
            0.99,
            (0, Channels::Rgba),
        )
        .unwrap();
        gpu.submit(&scene, &mut cache, &content, None, 1.0, (1, Channels::Rgba))
            .unwrap();
        assert_eq!(gpu.read(0).unwrap(), content);
        for pixel in gpu.read(1).unwrap().px.chunks_exact(4) {
            assert_eq!(pixel, [0, 0, 0, 255]);
        }
        let odd_pitch = pattern(318, 178, 2);
        let scene = Scene::new(
            &project,
            &Telemetry::default(),
            (318.0, 178.0),
            Options::export(1.0),
            directory.path(),
        );
        gpu.submit(
            &scene,
            &mut cache,
            &odd_pitch,
            None,
            0.5,
            (0, Channels::Rgb),
        )
        .unwrap();
        assert_eq!(
            gpu.read_bytes(0, odd_pitch.w * 3).unwrap(),
            Channels::Rgb.bytes(odd_pitch)
        );
        eprintln!("{name}: largest channel difference {biggest}");
    }
}
