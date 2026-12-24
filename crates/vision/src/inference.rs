//! The optional native ONNX runtime is loaded on the first model request.
//! The last session stays for a minute, then its memory goes back to the OS.
use crate::{Rect, check_image, on_white, resize_visible};
use anyhow::{Context, Result, ensure};
use image::{
    GrayImage, RgbaImage,
    imageops::{self, FilterType},
};
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
};
use ort::{
    ep,
    session::{Session, SessionOutputs},
    value::Tensor,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Background,
    Faces,
    SmallFaces,
    People,
    Text,
}

impl Model {
    pub fn filename(self) -> &'static str {
        match self {
            Self::Background => "isnet-general-use.onnx",
            Self::Faces => "retinaface_mv2.onnx",
            Self::SmallFaces => "yunet_n_dynamic.onnx",
            Self::People => "yolox_s.onnx",
            Self::Text => "ppocr_v5_mobile_det.onnx",
        }
    }
}

fn locate(file: &str, model: bool) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let base = exe.parent()?;
    let relative = if model {
        Path::new("Resources/Models").join(file)
    } else {
        PathBuf::from(file)
    };
    let packaged = base.join(&relative);
    if packaged.is_file() {
        return Some(packaged);
    }

    // A development build can reuse the locally staged assets. Never resolve
    // executable code relative to the current document or working directory.
    #[cfg(any(debug_assertions, test))]
    {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent()?;
        const RUST_PACKAGE: &str = concat!("dist/rust-", env!("CARGO_PKG_VERSION"), "/publish");
        for dir in [RUST_PACKAGE, "dist/publish", "src/Winshot", "."] {
            if !model && dir != RUST_PACKAGE && dir != "dist/publish" {
                continue;
            }
            let path = root.join(dir).join(&relative);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub fn model_available(model: Model) -> bool {
    locate(model.filename(), true).is_some() && locate("onnxruntime.dll", false).is_some()
}

/// The last model stays loaded for a while, because loading it can take longer than using it.
/// ISNet alone can need over a gigabyte, so there is never more than one.
static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
const KEEP: Duration = Duration::from_secs(60);
struct Loaded {
    model: Model,
    gpu: bool,
    session: Session,
    used: Instant,
}

fn release_when_idle() {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            let mut loaded = LOADED.lock().unwrap_or_else(|error| error.into_inner());
            let left = loaded
                .as_ref()
                .and_then(|l| KEEP.checked_sub(l.used.elapsed()));
            let Some(left) = left else {
                *loaded = None;
                WATCHING.store(false, Ordering::Release);
                return;
            };
            drop(loaded);
            std::thread::sleep(left + Duration::from_millis(10));
        }
    });
}
static GPU_FAILED: AtomicBool = AtomicBool::new(false);

fn initialize(file: &Path) -> Result<()> {
    static INITIALIZED: OnceLock<()> = OnceLock::new();
    if INITIALIZED.get().is_some() {
        return Ok(());
    }

    // Preflight before calling ort: a missing transitive DLL or older API
    // must produce a recoverable error, rather than a dynamic-loader panic.
    // SAFETY: file is an absolute application-owned ONNX Runtime path. We
    // use ONNX's C ABI and keep the library live until ort takes a reference.
    let _loaded = unsafe {
        let library = Library::load_with_flags(
            file,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )?;
        type GetBase = unsafe extern "system" fn() -> *const ort::sys::OrtApiBase;
        let get = library.get::<GetBase>(c"OrtGetApiBase")?;
        let base = get()
            .as_ref()
            .context("ONNX Runtime did not provide an API.")?;
        ensure!(
            !(base.GetApi)(ort::sys::ORT_API_VERSION).is_null(),
            "ONNX Runtime 1.24 or later is required."
        );
        library
    };
    ort::init_from(file)?
        .with_name("Winshot")
        .with_telemetry(false)
        .commit();
    let _ = INITIALIZED.set(());
    Ok(())
}

fn open(path: &Path, gpu: bool) -> ort::Result<Session> {
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(8);
    let mut builder = Session::builder()?
        .with_intra_threads(threads)?
        .with_intra_op_spinning(false)?
        .with_parallel_execution(false)?;
    if gpu {
        builder = builder
            .with_memory_pattern(false)?
            .with_execution_providers([ep::DirectML::default()
                .with_device_id(0)
                .build()
                .error_on_failure()])?;
    }
    builder.commit_from_file(path)
}

pub(crate) fn with_model<T>(model: Model, job: impl Fn(&mut Session) -> Result<T>) -> Result<T> {
    let path = locate(model.filename(), true).with_context(|| {
        format!(
            "Install {} in Resources/Models to use this tool.",
            model.filename()
        )
    })?;
    let runtime = locate("onnxruntime.dll", false)
        .context("Install ONNX Runtime next to Winshot.exe to use this tool.")?;
    let mut loaded = LOADED.lock().unwrap_or_else(|error| error.into_inner());
    initialize(&runtime).context("Could not load the local ONNX Runtime.")?;

    // For variable shape models recompiling a GPU graph per tile costs more
    // than CPU inference. Fixed-size networks can use DirectML directly.
    let device = std::env::var("WINSHOT_VISION_DEVICE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let use_gpu = match device.as_str() {
        "cpu" => false,
        "directml" => true,
        _ => matches!(model, Model::Background | Model::People),
    };
    let use_gpu = use_gpu
        && !GPU_FAILED.load(Ordering::Relaxed)
        && runtime.with_file_name("DirectML.dll").is_file();
    for gpu in [true, false] {
        if gpu && !use_gpu {
            continue;
        }
        // Take it out, so a failed or panicking job does not leave it for the next one.
        let ready = loaded.take().filter(|l| l.model == model && l.gpu == gpu);
        let session = match ready {
            Some(ready) => Ok(ready.session),
            None => {
                open(&path, gpu).with_context(|| format!("Could not load {}.", model.filename()))
            }
        };
        let result = session.and_then(|mut session| Ok((job(&mut session)?, session)));
        match result {
            Ok((value, session)) => {
                // Text loads quickly, and would hold on to 600 MB.
                if model == Model::Text {
                    return Ok(value);
                }
                *loaded = Some(Loaded {
                    model,
                    gpu,
                    session,
                    used: Instant::now(),
                });
                drop(loaded);
                release_when_idle();
                return Ok(value);
            }
            Err(_) if gpu => GPU_FAILED.store(true, Ordering::Relaxed),
            Err(error) => return Err(error),
        }
    }
    unreachable!("the last attempt always returns")
}

pub(crate) fn run(
    session: &mut Session,
    data: Vec<f32>,
    count: usize,
    width: usize,
    height: usize,
) -> Result<SessionOutputs<'_>> {
    let input = Tensor::from_array(([count, 3, height, width], data))?;
    let outputs = session.run(ort::inputs![input])?;
    ensure!(outputs.len() > 0, "Model returned no outputs.");
    Ok(outputs)
}

/// BGR planes for an upright tile, zero padded on the right and bottom.
pub(crate) fn bgr_tile(
    image: &RgbaImage,
    tile: Rect,
    padded: (usize, usize),
    mean: [f32; 3],
    scale: f32,
) -> Vec<f32> {
    let (width, height) = padded;
    let area = width * height;
    let mut planes = vec![0.; 3 * area];
    for y in 0..tile.height {
        for x in 0..tile.width {
            let [r, g, b] = on_white(image[(tile.x + x, tile.y + y)].0);
            let i = y as usize * width + x as usize;
            for (channel, value) in [b, g, r].into_iter().enumerate() {
                planes[channel * area + i] = (value as f32 - mean[channel]) * scale;
            }
        }
    }
    planes
}

fn alpha_mask(scores: &[f32], width: u32, height: u32) -> Result<GrayImage> {
    let area = width as usize * height as usize;
    let data = scores.get(..area).context("Incomplete foreground mask.")?;
    let (lo, hi) = data
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    ensure!((hi - lo).is_finite() && hi > lo, "No foreground detected.");
    let mask = data
        .iter()
        .map(|v| ((v - lo) / (hi - lo) * 255.0) as u8)
        .collect();
    GrayImage::from_raw(width, height, mask).context("Invalid foreground mask.")
}

fn apply_mask(image: &RgbaImage, mask: &GrayImage) -> Result<RgbaImage> {
    let scaled = (mask.width() as u64 * image.height() as u64 <= 16_777_216)
        .then(|| imageops::resize(mask, image.width(), image.height(), FilterType::Triangle));
    let mut result = image.clone();
    let mut kept = false;
    for (x, y, pixel) in result.enumerate_pixels_mut() {
        let alpha = match &scaled {
            Some(mask) => mask[(x, y)][0],
            None => imageops::sample_bilinear(
                mask,
                (x as f32 + 0.5) / image.width() as f32,
                (y as f32 + 0.5) / image.height() as f32,
            )
            .context("The foreground mask is empty.")?[0],
        };
        pixel[3] = ((pixel[3] as u16 * alpha as u16 + 127) / 255) as u8;
        kept |= pixel[3] != 0;
    }
    ensure!(kept, "No foreground detected.");
    Ok(result)
}

/// Segment the foreground using ISNet. Keep RGB and multiply the existing
/// alpha by the prediction, so previous transparency is never lost.
pub fn remove_background(image: &RgbaImage) -> Result<RgbaImage> {
    const SIDE: usize = 1024;
    const AREA: usize = SIDE * SIDE;
    check_image(image)?;
    let mask = with_model(Model::Background, |session| {
        let resized = resize_visible(image, SIDE as u32, SIDE as u32);
        let peak = resized
            .pixels()
            .flat_map(|p| on_white(p.0))
            .max()
            .unwrap_or_default()
            .max(1);
        let mut values = vec![0.; 3 * AREA];
        for (i, pixel) in resized.pixels().enumerate() {
            for (c, channel) in on_white(pixel.0).into_iter().enumerate() {
                values[c * AREA + i] = channel as f32 / peak as f32 - 0.5;
            }
        }
        let outputs = run(session, values, 1, SIDE, SIDE)?;
        let (shape, scores) = outputs[0].try_extract_tensor::<f32>()?;
        ensure!(shape.len() >= 2, "Invalid ISNet output.");
        let width = u32::try_from(shape[shape.len() - 1])?;
        let height = u32::try_from(shape[shape.len() - 2])?;
        alpha_mask(scores, width, height)
    })?;
    apply_mask(image, &mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn normalized_masks_preserve_prior_transparency() {
        let mask = alpha_mask(&[0.2, 0.35, 0.5], 3, 1).unwrap();
        let input = RgbaImage::from_pixel(3, 1, Rgba([33, 44, 55, 128]));
        let result = apply_mask(&input, &mask).unwrap();
        assert_eq!(result[(0, 0)], Rgba([33, 44, 55, 0]));
        assert!((63..=65).contains(&result[(1, 0)][3]));
        assert_eq!(result[(2, 0)][3], 128);
        assert!(alpha_mask(&[0.6; 3], 3, 1).is_err());
        assert!(alpha_mask(&[0.0, 1.0], 3, 1).is_err());
    }

    #[test]
    fn planar_bgr_keeps_padding_and_subtracts_channel_means() {
        let image = RgbaImage::from_pixel(2, 2, Rgba([123, 117, 100, 255]));
        let tile = Rect::new(0, 0, 2, 2);
        let tensor = bgr_tile(&image, tile, (3, 3), [104., 117., 123.], 1.0);
        assert_eq!(&tensor[..9], &[-4., -4., 0., -4., -4., 0., 0., 0., 0.]);
        assert!(tensor[9..].iter().all(|v| *v == 0.0));
    }
}
