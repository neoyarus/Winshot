use anyhow::Result;
use image::{Rgba, RgbaImage};
use std::collections::HashSet;
use std::fs;
use tempfile::tempdir;
use winshot_storage::{
    Export, Format, NameContext, clipboard_formats, decode_image_with_scale, encode_image,
    load_image, load_image_with_scale, save_image, save_image_with_fallback, save_unique,
    save_unique_with,
};

fn pixels() -> RgbaImage {
    RgbaImage::from_pixel(32, 24, Rgba([20, 70, 160, 128]))
}

#[cfg(windows)]
#[test]
fn windows_jpeg_xr_import_uses_the_signature() -> Result<()> {
    // A synthetic solid swatch written by WPF's lossless WmpBitmapEncoder.
    let directory = tempdir()?;
    for extension in ["jxr", "wdp", "tmp"] {
        let path = directory.path().join(format!("swatch.{extension}"));
        fs::write(&path, include_bytes!("fixtures/wpf-jpeg-xr.jxr"))?;
        let image = load_image(&path)?;
        assert_eq!(image.dimensions(), (16, 12));
        assert_eq!(image[(4, 6)], Rgba([173, 110, 21, 255]));
    }
    Ok(())
}

fn contains(bytes: &[u8], signature: &[u8]) -> bool {
    bytes.windows(signature.len()).any(|part| part == signature)
}

#[test]
fn png_keeps_straight_alpha_and_optional_icc() -> Result<()> {
    let image = pixels();
    let options = Export::default();
    let data = encode_image(&image, &options)?;
    assert_eq!(image::load_from_memory(&data)?.to_rgba8(), image);
    assert_eq!(
        data,
        encode_image(
            &image,
            &Export {
                quality: 10,
                ..options
            }
        )?
    );
    assert!(contains(&data, b"iCCP"));
    let no_profile = encode_image(
        &image,
        &Export {
            embed_srgb: false,
            ..options
        },
    )?;
    assert!(!contains(&no_profile, b"iCCP"));
    let scaled = encode_image(
        &image,
        &Export {
            scale: 2.,
            ..options
        },
    )?;
    assert_eq!(
        image::load_from_memory(&scaled)?.to_rgba8().dimensions(),
        (16, 12)
    );
    let tiny = encode_image(
        &image,
        &Export {
            scale: 500.,
            ..options
        },
    )?;
    assert_eq!(
        image::load_from_memory(&tiny)?.to_rgba8().dimensions(),
        (1, 1)
    );
    Ok(())
}

#[test]
fn saved_png_compresses_repeated_rows_and_keeps_clipboard_pixels() -> Result<()> {
    let image = RgbaImage::from_fn(1024, 1024, |x, y| {
        let row = y % 5;
        let pattern = (x * 617 + row * 139) ^ (x * row * 541);
        Rgba([
            pattern as u8,
            (pattern >> 6) as u8,
            (pattern >> 9) as u8,
            208,
        ])
    });
    let options = Export {
        source_scale: 1.5,
        ..Export::default()
    };
    let dir = tempdir()?;
    let path = dir.path().join("screen.png");
    save_image(&path, &image, &options)?;
    let saved = fs::read(path)?;
    let clipboard = clipboard_formats(&image, &options, false)?;
    assert_eq!(clipboard[0].0, "PNG");
    assert!(saved.len() < clipboard[0].1.len() * 3 / 4);
    for data in [&saved, &clipboard[0].1] {
        assert!(contains(data, b"iCCP"));
        assert_eq!(decode_image_with_scale(data)?, (image.clone(), 1.5));
    }
    Ok(())
}

#[test]
fn jpeg_uses_white_matte_and_clamps_quality() -> Result<()> {
    let options = Export {
        format: Format::Jpeg,
        ..Default::default()
    };
    let jpeg = encode_image(&pixels(), &options)?;
    let decoded = image::load_from_memory(&jpeg)?.to_rgba8();
    assert!(contains(&jpeg, b"ICC_PROFILE"));
    for (actual, expected) in decoded[(0, 0)].0.into_iter().zip([137, 162, 207, 255]) {
        assert!(actual.abs_diff(expected) <= 4);
    }
    let image = RgbaImage::from_fn(128, 128, |x, y| {
        Rgba([(x * y) as u8, (x ^ y) as u8, (x * 33 + y * 77) as u8, 255])
    });
    let at = |quality| encode_image(&image, &Export { quality, ..options });
    assert!(at(10)?.len() < at(100)?.len());
    assert_eq!(at(0)?, at(10)?);
    assert_eq!(at(255)?, at(100)?);
    Ok(())
}

#[test]
fn webp_preserves_alpha_quality_and_size_limit() -> Result<()> {
    let options = Export {
        format: Format::Webp,
        ..Default::default()
    };
    let lossless = encode_image(
        &pixels(),
        &Export {
            quality: 100,
            ..options
        },
    )?;
    let lossy = encode_image(&pixels(), &options)?;
    assert_ne!(lossless, lossy);
    for data in [&lossless, &lossy] {
        assert!(contains(data, b"ICCP"));
        assert_eq!(
            u32::from_le_bytes(data[4..8].try_into()?) as usize,
            data.len() - 8
        );
        assert_eq!(image::load_from_memory(data)?.to_rgba8()[(0, 0)][3], 128);
    }
    assert_eq!(image::load_from_memory(&lossless)?.to_rgba8(), pixels());
    assert!(!contains(
        &encode_image(
            &pixels(),
            &Export {
                embed_srgb: false,
                ..options
            }
        )?,
        b"ICCP"
    ));
    assert!(encode_image(&RgbaImage::new(16384, 1), &options).is_err());
    Ok(())
}

#[test]
fn every_available_format_round_trips_on_a_worker_thread() -> Result<()> {
    std::thread::spawn(|| -> Result<()> {
        let directory = tempdir()?;
        let image = RgbaImage::from_pixel(256, 256, Rgba([243, 60, 30, 255]));
        for format in Format::ALL {
            let path = directory
                .path()
                .join(format!("saved.{}", format.extension()));
            let options = Export {
                format,
                ..Default::default()
            };
            if format.available() {
                save_image(&path, &image, &options)?;
                assert_eq!(load_image(path)?.dimensions(), image.dimensions());
            } else {
                assert!(matches!(format, Format::Avif | Format::Heic));
                fs::write(&path, b"existing")?;
                let actual = save_image_with_fallback(&path, &image, &options)?;
                assert_eq!(Format::from_path(&actual), Some(Format::Png));
                assert_eq!(load_image(actual)?, image);
                assert_eq!(fs::read(path)?, b"existing");
            }
        }
        Ok(())
    })
    .join()
    .unwrap()
}

#[test]
fn native_clipboard_payloads_are_ordered_and_dib_is_top_down_bgra() -> Result<()> {
    let options = Export {
        format: Format::Jpeg,
        ..Default::default()
    };
    let data = clipboard_formats(&pixels(), &options, true)?;
    assert_eq!(
        data.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["JPEG", "PNG", "DIBV5"]
    );
    let dib = &data[2].1;
    assert_eq!(i32::from_le_bytes(dib[0..4].try_into()?), 124);
    assert_eq!(i32::from_le_bytes(dib[8..12].try_into()?), -24);
    assert_eq!(&dib[124..128], &[160, 70, 20, 128]);
    assert_eq!(clipboard_formats(&pixels(), &options, false)?, data[1..]);
    Ok(())
}

#[test]
fn saved_and_copied_images_keep_their_size_at_high_dpi() -> Result<()> {
    let root = tempdir()?;
    let image = pixels();
    for (divisor, scale, size) in [(1., 1.5, (32, 24)), (1.5, 1., (21, 16))] {
        let options = Export {
            source_scale: 1.5,
            scale: divisor,
            format: Format::Jpeg,
            ..Default::default()
        };
        let path = save_unique(root.path(), "sample", &image, &options)?;
        let (saved, density) = load_image_with_scale(path)?;
        assert_eq!((saved.dimensions(), density), (size, scale));
        let formats = clipboard_formats(&image, &options, true)?;
        for (format, data) in formats {
            if format == "DIBV5" {
                let ppm = (scale * 96. / 0.0254).round() as u32;
                assert_eq!(u32::from_le_bytes(data[24..28].try_into()?), ppm);
                assert_eq!(u32::from_le_bytes(data[28..32].try_into()?), ppm);
            } else {
                let (decoded, density) = decode_image_with_scale(&data)?;
                assert_eq!((decoded.dimensions(), density), (size, scale), "{format}");
            }
        }
    }
    Ok(())
}

#[test]
fn concurrent_exports_never_overwrite_a_capture() -> Result<()> {
    let root = tempdir()?;
    let paths = std::thread::scope(|scope| {
        let writers: Vec<_> = (20..34)
            .map(|i| {
                let root = root.path();
                scope.spawn(move || -> Result<_> {
                    let pixels = RgbaImage::from_pixel(16, 16, Rgba([i, 110, 145, 255]));
                    let path = save_unique(root, "shots/shot", &pixels, &Export::default())?;
                    assert_eq!(load_image(&path)?, pixels);
                    Ok(path)
                })
            })
            .collect();
        writers
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<Result<HashSet<_>>>()
    })?;
    assert_eq!(paths.len(), 14);
    assert!(paths.contains(&root.path().join("shots/shot (2).png")));
    assert_eq!(
        fs::read_dir(root.path().join("shots"))?.count(),
        paths.len()
    );
    Ok(())
}

#[test]
fn templates_are_relative_and_target_directory_must_exist() -> Result<()> {
    let root = tempdir()?;
    let dir = root.path();
    let missing = dir.join("missing");
    let options = Export::default();
    assert!(save_unique(&missing, "sub/name", &pixels(), &options).is_err());
    assert!(!missing.exists());
    let name = NameContext {
        app: "Editor",
        window: "Windows/page",
        index: Some(2),
        ..Default::default()
    };
    let path = save_unique_with(
        dir,
        ".././{app}/{window}.{index}",
        &name,
        &pixels(),
        &options,
    )?;
    assert_eq!(path, dir.join("Editor").join("Windows-page.2.png"));
    let path = dir.join("readme.JPG");
    save_image(&path, &pixels(), &options)?;
    assert!(fs::read(&path)?.starts_with(&[0xff, 0xd8]));
    let previous = fs::read(&path)?;
    assert!(save_image(&path, &RgbaImage::new(0, 0), &options).is_err());
    assert_eq!(fs::read(path)?, previous);
    Ok(())
}
