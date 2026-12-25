use super::*;
use crate::model::*;
use crate::render::Options;
use crate::telemetry::Telemetry;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageEncoder;

impl Gpu {
    /// Makes reading the next picture fail, as it does when the card is lost.
    pub(crate) fn break_readback(&mut self) {
        let size = self.textures[&Slot::Readback].size;
        let unreadable = Texture::new(&self.device, size, RGBA, Use::Draw).unwrap();
        self.textures.insert(Slot::Readback, unreadable);
    }

    fn picture(
        &mut self,
        scene: &Scene,
        cache: &mut Cache,
        content: Content<'_>,
        webcam: Option<&Image>,
        time: f64,
    ) -> Image {
        let (w, h) = (scene.layout.width as usize, scene.layout.height as usize);
        let rgb = self.render(scene, cache, content, webcam, time).unwrap();
        Image::from_rgb(w, h, &rgb)
    }
}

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
    compile_all().unwrap();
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
                for time in [0.0, 0.5, 0.576, 0.61, 0.76, 1.8] {
                    let rgba = Content::Rgba(input);
                    let expected = scene.render(&mut cache, input, Some(&webcam), time);
                    let actual = gpu.picture(&scene, &mut cache, rgba, Some(&webcam), time);
                    let case = format!("{name} {background:?}, scale {scale}, time {time}");
                    biggest = biggest.max(compare(&expected, &actual, &case));
                }
            }
        }
        // The first frame of a full-opacity mask must be black.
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
        let open = gpu.picture(&scene, &mut cache, Content::Rgba(&content), None, 0.99);
        assert_eq!(open, content);
        let hidden = gpu.picture(&scene, &mut cache, Content::Rgba(&content), None, 1.0);
        for pixel in hidden.px.chunks_exact(4) {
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
        let rgba = Content::Rgba(&odd_pitch);
        let picture = gpu.picture(&scene, &mut cache, rgba, None, 0.5);
        assert_eq!(picture, odd_pitch);
        eprintln!("{name}: largest channel difference {biggest}");
    }
}

#[test]
fn the_window_sees_finished_pictures_that_do_not_change_under_it() {
    let hardware = || Gpu::new(D3D_DRIVER_TYPE_HARDWARE);
    let (Ok(mut studio), Ok(mut window)) = (hardware(), hardware()) else {
        eprintln!("Skipping: there is no graphics card");
        return;
    };
    let mut project = Project::new(2.0, Look::default());
    project.look.frame.enabled = true;
    let scene = Scene::new(
        &project,
        &Telemetry::default(),
        (320.0, 180.0),
        Options::export(1.0),
        std::path::Path::new(""),
    );
    let size = [scene.layout.width as usize, scene.layout.height as usize];
    let open: OpenTexture =
        Box::new(|handle| Some((egui::TextureId::User(handle as u64), Box::new(()))));
    // Opens the texture on the window's device and reads it there.
    let mut seen = |shown: &Shown| {
        let egui::TextureId::User(handle) = shown.0 else {
            unreachable!()
        };
        let mut raw = None::<ID3D11Texture2D>;
        unsafe {
            let handle = windows::Win32::Foundation::HANDLE(handle as *mut _);
            window.device.OpenSharedResource(handle, &mut raw).unwrap();
        }
        let texture = Texture {
            size,
            format: RGBA,
            raw: raw.unwrap(),
            view: None,
            target: None,
        };
        let px = window.read(&texture, size[0] * 4).unwrap();
        Image {
            w: size[0],
            h: size[1],
            px,
        }
    };
    let mut cache = Cache::default();
    let mut on_screen: Option<(Arc<Shown>, Image)> = None;
    let mut ids = std::collections::HashSet::new();
    for period in 1..12 {
        let image = pattern(320, 180, period);
        let content = Content::Rgba(&image);
        let expected = studio.picture(&scene, &mut cache, content, None, 0.5);
        let room = studio.share(&scene, &open).unwrap();
        let shown = studio.show(&scene, &mut cache, content, None, 0.5, room);
        let shown = shown.unwrap();
        assert_eq!(seen(&shown), expected);
        if let Some((held, picture)) = &on_screen {
            assert_eq!(seen(held), *picture, "drawn over while on screen");
        }
        ids.insert(shown.0);
        on_screen = Some((shown, expected));
    }
    assert_eq!(ids.len(), 3);
}

fn converted(gpu: &mut Gpu, planes: &Image, matrix: Matrix, size: [usize; 2]) -> Image {
    let planes = gpu.upload_planes(planes).unwrap();
    let video = gpu.convert(&planes, matrix, size).unwrap();
    Image {
        w: size[0],
        h: size[1],
        px: gpu.read(&video, size[0] * 4).unwrap(),
    }
}

/// Thin strokes in many colors, as on a screen full of small text.
fn strokes(w: usize, h: usize) -> Image {
    let mut image = Image::new(w, h);
    for (i, pixel) in image.px.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % w, i / w);
        let (letter, line) = (x / 7, y / 13);
        let shape = (letter * 37 + line * 101) % 89;
        let ink = y % 13 < 9
            && x % 7 < 5
            && (x % 7 == shape % 5 || y % 13 == shape % 9 || (x + y) % 7 == shape % 7);
        let block = x / 80 + y / 60;
        let (ground, text) = [
            ([255, 255, 255], [30, 30, 30]),
            ([30, 30, 30], [212, 212, 212]),
            ([243, 243, 243], [0, 95, 184]),
            ([255, 255, 255], [200, 30, 30]),
            ([0, 90, 160], [255, 255, 255]),
        ][block % 5];
        pixel[..3].copy_from_slice(if ink { &text } else { &ground });
        pixel[3] = 255;
    }
    image
}

#[test]
fn planes_become_the_colors_ffmpeg_makes() {
    use crate::media::{Frames, Media, Process, Temp, ffmpeg, file_arg, testing::NEVER};
    use std::io::Write;

    // Size, the matrix the file is made with, and the tag it carries.
    let files = [
        ((1280, 720), "bt709", "bt709"),
        ((1280, 720), "bt709", "unknown"),
        ((1280, 720), "bt601", "smpte170m"),
        ((640, 360), "bt709", "bt709"),
        ((640, 360), "bt601", "unknown"),
    ]
    .map(|((w, h), matrix, tag)| {
        let file = Temp::new("planes.mp4").unwrap();
        let mut command = ffmpeg();
        command
            .args([
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
                &format!("{w}x{h}"),
            ])
            .args(["-i", "pipe:0", "-vf"])
            .arg(format!(
                "scale=out_color_matrix={matrix}:out_range=tv,format=yuv420p"
            ))
            .args(["-c:v", "libx264", "-qp", "0", "-preset", "ultrafast"])
            .args(["-colorspace", tag, "-y"])
            .arg(file_arg(&file.0))
            .stdin(std::process::Stdio::piped());
        let mut process = Process::spawn(command).unwrap();
        let mut pipe = process.stdin().unwrap();
        pipe.write_all(&strokes(w, h).px).unwrap();
        drop(pipe);
        process.finish(&NEVER).unwrap();
        let media = Media::open(&file.0).unwrap();
        let mut frames = Frames::planes(media.clone(), 1).expect("plain yuv420p");
        let planes = frames.at(0.0).unwrap();
        let expected = [3, 2, 1].map(|n| {
            let (w, h) = (w * n / 3 / 2 * 2, h * n / 3 / 2 * 2);
            Frames::new(media.clone(), w, h, 1).at(0.0).unwrap()
        });
        let name = format!("{w}x{h} {tag}");
        (name, planes, frames.yuv.unwrap(), expected)
    });

    let off = |a: &Image, b: &Image, by: u8| {
        assert_eq!((a.w, a.h), (b.w, b.h));
        let far = a.px.iter().zip(&b.px).filter(|(a, b)| a.abs_diff(**b) > by);
        far.count() as f64 / a.px.len() as f64
    };
    for (name, planes, matrix, [full, ..]) in &files {
        // The fallback spreads color between pixels more simply, which only shows on thin strokes.
        let image = Image::from_yuv(planes, *matrix);
        assert!(off(&image, full, 8) < 0.05, "{name} on the CPU");
        assert_eq!(off(&image, full, 40), 0.0, "{name} on the CPU");
    }
    // Hides the left half and blurs the right one from 1 s on.
    let mut project = Project::new(2.0, Look::default());
    for (x, style) in [(0.0, CensorStyle::Solid), (0.5, CensorStyle::Blur)] {
        project.censors.push(Censor {
            start_time: 1.0,
            end_time: 2.0,
            rect: Rect::new(x, 0.0, 0.5, 1.0),
            style,
            ..Default::default()
        });
    }
    for (driver, kind) in [
        ("Hardware", D3D_DRIVER_TYPE_HARDWARE),
        ("WARP", D3D_DRIVER_TYPE_WARP),
    ] {
        let mut gpu = match Gpu::new(kind) {
            Ok(gpu) => gpu,
            Err(error) => {
                eprintln!("Skipping {driver}: {error:#}");
                continue;
            }
        };
        assert!(kind != D3D_DRIVER_TYPE_WARP || !gpu.is_card());
        for (name, planes, matrix, expected) in &files {
            for expected in expected {
                let size = [expected.w, expected.h];
                let image = converted(&mut gpu, planes, *matrix, size);
                let case = format!("{driver} {name} at {size:?}");
                assert!(off(&image, expected, 1) < 0.001, "{case}");
                assert_eq!(off(&image, expected, 6), 0.0, "{case}");

                let scene = Scene::new(
                    &project,
                    &Telemetry::default(),
                    (expected.w as f64, expected.h as f64),
                    Options::export(1.0),
                    std::path::Path::new(""),
                );
                let mut cache = Cache::default();
                let content = Content::Yuv(planes, *matrix, size);
                for time in [0.9, 1.5] {
                    let expected = scene.render(&mut cache, &image, None, time);
                    compare(
                        &expected,
                        &gpu.picture(&scene, &mut cache, content, None, time),
                        &case,
                    );
                }
            }
        }
    }
}
