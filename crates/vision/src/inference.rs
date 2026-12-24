//! The optional native ONNX runtime is loaded on the first model request.
mod devices;
use crate::{Rect, check_image, faces, on_white, resize_visible};
use anyhow::{Context, Result, ensure};
pub use devices::{DeviceTiming, device_timing_worker};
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
    ffi::CStr,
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

    fn varying_sizes(self) -> bool {
        matches!(self, Self::Text | Self::Faces | Self::SmallFaces)
    }
}

pub(super) const GPU_LARGE: (u32, u32) = (1920, 1088);
pub(super) const GPU_SMALL: (u32, u32) = (960, 544);
pub(super) const BACKGROUND_SIDE: usize = 1024;

pub(super) fn gpu_size(width: u32, height: u32) -> (u32, u32) {
    if width <= GPU_SMALL.0 && height <= GPU_SMALL.1 {
        GPU_SMALL
    } else {
        GPU_LARGE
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

static LOADED: Mutex<[Option<Loaded>; 5]> = Mutex::new([const { None }; 5]);
const KEEP: Duration = Duration::from_secs(60);
struct Loaded {
    gpu: Option<&'static devices::Gpu>,
    sessions: Sessions,
    used: Instant,
}

pub(super) struct Sessions {
    pub main: Session,
    pub small_faces: Option<Session>,
}

fn release_when_idle() {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            let mut loaded = LOADED.lock().unwrap_or_else(|error| error.into_inner());
            for slot in loaded.iter_mut() {
                if slot.as_ref().is_some_and(|l| l.used.elapsed() >= KEEP) {
                    *slot = None;
                }
            }
            let left = loaded
                .iter()
                .flatten()
                .map(|l| KEEP.saturating_sub(l.used.elapsed()))
                .min();
            let Some(left) = left else {
                log::info!(target: "winshot_diagnostics", "Unloaded the models after 60 s unused");
                WATCHING.store(false, Ordering::Release);
                return;
            };
            drop(loaded);
            std::thread::sleep(left + Duration::from_millis(10));
        }
    });
}
static GPU_FAILED: AtomicBool = AtomicBool::new(false);

fn initialize(file: &Path) -> Result<&'static str> {
    static VERSION: OnceLock<String> = OnceLock::new();
    if let Some(version) = VERSION.get() {
        return Ok(version);
    }

    // Preflight before calling ort: a missing transitive DLL or older API
    // must produce a recoverable error, rather than a dynamic-loader panic.
    // SAFETY: file is an absolute application-owned ONNX Runtime path. We
    // use ONNX's C ABI and keep the library live until ort takes a reference.
    let (_loaded, version) = unsafe {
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
        let version = (base.GetVersionString)();
        ensure!(
            !version.is_null(),
            "ONNX Runtime did not report its version."
        );
        (library, CStr::from_ptr(version).to_str()?.to_owned())
    };
    ort::init_from(file)?
        .with_name("Winshot")
        .with_telemetry(false)
        .commit();
    Ok(VERSION.get_or_init(|| version))
}

fn open(path: &Path, model: Model, adapter: Option<i32>) -> ort::Result<Session> {
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(8);
    let mut builder = Session::builder()?
        .with_intra_threads(threads)?
        .with_intra_op_spinning(false)?
        .with_parallel_execution(false)?;
    if let Some(index) = adapter {
        builder = builder
            .with_memory_pattern(false)?
            .with_execution_providers([ep::DirectML::default()
                .with_device_id(index)
                .build()
                .error_on_failure()])?;
    } else if model.varying_sizes() || model == Model::Background {
        builder = builder.with_execution_providers([ep::CPU::default()
            .with_arena_allocator(false)
            .build()
            .error_on_failure()])?;
    }
    builder.commit_from_file(path)
}

fn open_models(model: Model, adapter: Option<i32>) -> Result<Sessions> {
    let path = locate(model.filename(), true).with_context(|| {
        format!(
            "Install {} in Resources/Models to use this tool.",
            model.filename()
        )
    })?;
    let main = open(&path, model, adapter)
        .with_context(|| format!("Could not load {}.", model.filename()))?;
    let small_faces = if model == Model::Faces
        && let Some(path) = locate(Model::SmallFaces.filename(), true)
    {
        match open(&path, Model::SmallFaces, adapter) {
            Ok(session) => Some(session),
            Err(error) if adapter.is_some() => return Err(error.into()),
            Err(error) => {
                log::debug!(target: "winshot_diagnostics", "Could not load the small-face model: {error}");
                None
            }
        }
    } else {
        None
    };
    Ok(Sessions { main, small_faces })
}

/// Loads the face and text models in the background and runs each once at the sizes it will meet,
/// so the first search does not wait for that.
pub fn prepare_redaction() {
    static PREPARING: AtomicBool = AtomicBool::new(false);
    if PREPARING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        for model in [Model::Faces, Model::Text] {
            let loaded = LOADED.lock().unwrap_or_else(|error| error.into_inner())[model as usize]
                .as_ref()
                .is_some_and(|l| l.used.elapsed() < KEEP);
            if !loaded
                && model_available(model)
                && let Err(error) = with_models(model, warm)
            {
                log::debug!(target: "winshot_diagnostics", "Preparing {} failed: {error:#}", model.filename());
            }
        }
        PREPARING.store(false, Ordering::Release);
    });
}

fn warm(sessions: &mut Sessions, gpu: bool) -> Result<()> {
    let once = |session: &mut Session, count, (w, h): (u32, u32)| {
        let (w, h) = (w as usize, h as usize);
        run(session, vec![0.; 3 * count * w * h], count, w, h).map(drop)
    };
    if !gpu {
        once(&mut sessions.main, 1, (64, 64))?;
        return sessions
            .small_faces
            .as_mut()
            .map_or(Ok(()), |s| once(s, 1, (64, 64)));
    }
    for (w, h) in [GPU_LARGE, GPU_SMALL] {
        once(&mut sessions.main, 1, (w, h))?;
        if let Some(small) = &mut sessions.small_faces {
            once(small, 1, (2 * w, 2 * h))?;
        }
    }
    if sessions.small_faces.is_some() {
        let side = faces::CROP_SIZE as u32;
        once(&mut sessions.main, faces::GPU_CROPS, (side, side))?;
    }
    Ok(())
}

pub(crate) fn with_model<T>(
    model: Model,
    job: impl Fn(&mut Session, bool) -> Result<T>,
) -> Result<T> {
    with_models(model, |sessions, gpu| job(&mut sessions.main, gpu))
}

pub(super) fn with_models<T>(
    model: Model,
    job: impl Fn(&mut Sessions, bool) -> Result<T>,
) -> Result<T> {
    let runtime = locate("onnxruntime.dll", false)
        .context("Install ONNX Runtime next to Winshot.exe to use this tool.")?;
    let mut loaded = LOADED.lock().unwrap_or_else(|error| error.into_inner());
    initialize(&runtime).context("Could not load the local ONNX Runtime.")?;
    let target = (!GPU_FAILED.load(Ordering::Relaxed))
        .then(|| devices::preferred(model))
        .flatten();
    for gpu in target.into_iter().map(Some).chain([None]) {
        // Take it out, so a failed or panicking job does not leave it for the next one.
        let slot = &mut loaded[model as usize];
        let ready = slot
            .take()
            .filter(|l| l.gpu == gpu && l.used.elapsed() < KEEP);
        let sessions = match ready {
            Some(ready) => Ok(ready.sessions),
            None => devices::adapter_index(gpu).and_then(|index| open_models(model, index)),
        };
        let result = sessions.and_then(|mut s| Ok((job(&mut s, gpu.is_some())?, s)));
        match result {
            Ok((value, sessions)) => {
                *slot = Some(Loaded {
                    gpu,
                    sessions,
                    used: Instant::now(),
                });
                drop(loaded);
                release_when_idle();
                return Ok(value);
            }
            Err(error) => {
                let Some(gpu) = gpu else {
                    return Err(error);
                };
                GPU_FAILED.store(true, Ordering::Relaxed);
                log::warn!(target: "winshot_diagnostics", "{} failed ({error:#}); models run on the CPU until Winshot restarts", gpu.name);
                for slot in loaded.iter_mut() {
                    if slot.as_ref().is_some_and(|l| l.gpu.is_some()) {
                        *slot = None;
                    }
                }
            }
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
    const SIDE: usize = BACKGROUND_SIDE;
    const AREA: usize = SIDE * SIDE;
    check_image(image)?;
    let mask = with_model(Model::Background, |session, _| {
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
    fn gpu_tiles_use_the_smallest_supported_input() {
        assert_eq!(gpu_size(200, 400), (960, 544));
        assert_eq!(gpu_size(960, 544), (960, 544));
        assert_eq!(gpu_size(961, 50), (1920, 1088));
        assert_eq!(gpu_size(50, 545), (1920, 1088));
    }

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
