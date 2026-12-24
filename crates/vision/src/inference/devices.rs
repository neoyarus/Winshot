//! Picks where models run. A graphics card is not always faster: an old one can lose to the CPU,
//! and one that barely matches it on faces can be far ahead on a larger model. So each feature is
//! timed once on the CPU and on every card, and the result kept until something about them changes.
use super::{BACKGROUND_SIDE, GPU_LARGE, LOADED, Model, initialize, locate, open_models, run};
use crate::faces;
use anyhow::{Context, Result};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{
        Arc, LazyLock, OnceLock, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIDevice,
            IDXGIFactory1,
        },
        System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
    },
    core::Interface,
};

/// The ONNX Runtime that Winshot ships. Asking the library itself would load 50 MB, and its
/// version information doesn't contain this number.
const RUNTIME_VERSION: &str = "1.24.4";

const FEATURES: [(Model, &str, &str); 4] = [
    (Model::Faces, "Faces", "face search"),
    (Model::People, "People", "people"),
    (Model::Background, "Background", "background removal"),
    (Model::Text, "Text", "text"),
];

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Gpu {
    pub name: String,
    index: i32,
    key: String,
}

fn gpus() -> Result<Vec<Gpu>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let mut gpus: Vec<Gpu> = Vec::new();
    for index in 0.. {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(error.into()),
        };
        let description = unsafe { adapter.GetDesc1()? };
        if description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
            || description.VendorId == 0x1414
        {
            continue;
        }
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .map(|v| {
                let [a, b, c, d] = [48, 32, 16, 0].map(|shift| (v >> shift) as u16);
                format!("{a}.{b}.{c}.{d}")
            })
            .unwrap_or_default();
        let key = format!(
            "{:04x}:{:04x}:{:08x}:{}:{driver}",
            description.VendorId, description.DeviceId, description.SubSysId, description.Revision
        );
        // Windows lists a card again for each virtual display driver.
        if !gpus.iter().any(|gpu| gpu.key == key) {
            let name = String::from_utf16_lossy(&description.Description);
            gpus.push(Gpu {
                name: name.trim_matches(['\0', ' ']).to_owned(),
                index: index as i32,
                key,
            });
        }
    }
    Ok(gpus)
}

/// `WINSHOT_VISION_DEVICE` puts every model on the CPU or on the first card, for diagnostics.
static FORCED: LazyLock<Option<Option<Gpu>>> = LazyLock::new(|| {
    let device = std::env::var("WINSHOT_VISION_DEVICE").unwrap_or_default();
    match device.to_ascii_lowercase().as_str() {
        "cpu" => Some(None),
        "directml" => Some(gpus().unwrap_or_default().into_iter().next()),
        _ => None,
    }
});
static PREFERRED: OnceLock<[Option<Gpu>; 4]> = OnceLock::new();

pub(super) fn preferred(model: Model) -> Option<&'static Gpu> {
    if let Some(gpu) = &*FORCED {
        return gpu.as_ref();
    }
    let feature = FEATURES.iter().position(|&(m, _, _)| m == model)?;
    PREFERRED.get()?[feature].as_ref()
}

/// Adding or removing a card can renumber the others after one was chosen.
pub(super) fn adapter_index(gpu: &Gpu) -> Result<i32> {
    let current = gpus()?.into_iter().find(|current| current.key == gpu.key);
    let current = current.with_context(|| format!("{} is no longer present.", gpu.name))?;
    Ok(current.index)
}

/// The cache file, shared with Winshot 1.0.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Choice {
    signature: String,
    devices: BTreeMap<String, String>,
    timings: String,
}

fn signature(gpus: &[Gpu]) -> String {
    let adapters: Vec<_> = gpus.iter().map(|gpu| gpu.key.as_str()).collect();
    let processors = thread::available_parallelism().map_or(1, usize::from);
    let adapters = adapters.join("|");
    format!("{adapters}|cpu {processors}|ort {RUNTIME_VERSION}|v3")
}

/// A card has to be clearly faster: it costs more memory and power, and drivers can misbehave.
fn best<'a>(cpu: Duration, times: &[(&'a Gpu, Duration)]) -> Option<&'a Gpu> {
    let (gpu, time) = times.iter().min_by_key(|(_, time)| *time)?;
    (*time < cpu.mul_f64(0.9)).then_some(gpu)
}

/// The time of a second run, because the first one also builds the work for a graphics card.
fn benchmark(model: Model, gpu: Option<&Gpu>) -> Result<Duration> {
    let mut sessions = open_models(model, gpu)?;
    let image = RgbaImage::from_fn(1920, 1080, |x, y| {
        let (red, green) = ((x ^ y) as u8, (y * 255 / 1080) as u8);
        Rgba([red, green, (x * 255 / 1920) as u8, 255])
    });
    let (width, height) = match model {
        Model::People => (faces::PEOPLE_SIDE, faces::PEOPLE_SIDE),
        Model::Background => (BACKGROUND_SIDE, BACKGROUND_SIDE),
        _ => (GPU_LARGE.0 as usize, GPU_LARGE.1 as usize),
    };
    let mut time = Duration::ZERO;
    for _ in 0..2 {
        let input = vec![0.; 3 * width * height];
        let start = Instant::now();
        if model == Model::Faces {
            faces::search(&image, &mut sessions, gpu.is_some())?;
        } else {
            run(&mut sessions.main, input, 1, width, height)?;
        }
        time = start.elapsed();
    }
    Ok(time)
}

fn time_features(gpus: &[Gpu], busy: &AtomicBool) -> Choice {
    let busy = || {
        busy.load(Ordering::Relaxed) || matches!(LOADED.try_lock(), Err(TryLockError::WouldBlock))
    };
    let (mut devices, mut timings) = (BTreeMap::new(), Vec::new());
    for (model, key, label) in FEATURES {
        let mut line = Vec::new();
        let mut measure = |gpu: Option<&Gpu>| {
            let name = gpu.map_or("CPU", |gpu| &gpu.name);
            let result = loop {
                while busy() {
                    thread::sleep(Duration::from_secs(2));
                }
                let result = benchmark(model, gpu);
                // If something else started meanwhile, it may have been slowed down.
                if !busy() {
                    break result;
                }
            };
            match result {
                Ok(time) => {
                    line.push(format!("{name} {:.0} ms", time.as_secs_f64() * 1000.));
                    Some(time)
                }
                Err(error) => {
                    log::info!(target: "winshot_diagnostics", "{name} can't run {label}: {error:#}");
                    None
                }
            }
        };
        let cpu = measure(None);
        let times: Vec<_> = gpus
            .iter()
            .filter_map(|gpu| Some((gpu, measure(Some(gpu))?)))
            .collect();
        let fastest = cpu.and_then(|cpu| best(cpu, &times));
        devices.insert(key.into(), fastest.map_or("cpu", |gpu| &gpu.key).into());
        timings.push(format!("{label}: {}", line.join(", ")));
    }
    Choice {
        signature: signature(gpus),
        devices,
        timings: timings.join("; "),
    }
}

fn choose(cache: &Path, busy: &AtomicBool) -> Result<()> {
    let gpus = gpus()?;
    let Some(runtime) = locate("onnxruntime.dll", false) else {
        return Ok(());
    };
    if gpus.is_empty() || FORCED.is_some() {
        return Ok(());
    }
    let remembered = fs::read(cache)
        .ok()
        .and_then(|json| serde_json::from_slice::<Choice>(&json).ok())
        .filter(|choice| choice.signature == signature(&gpus));
    let choice = match remembered {
        Some(choice) => choice,
        None => {
            initialize(&runtime)?;
            let choice = time_features(&gpus, busy);
            if let Err(error) = fs::write(cache, serde_json::to_vec(&choice)?) {
                log::debug!(target: "winshot_diagnostics", "Writing {} failed: {error}", cache.display());
            }
            choice
        }
    };
    let preferred = FEATURES.map(|(_, key, _)| {
        let key = choice.devices.get(key)?;
        gpus.iter().find(|gpu| &gpu.key == key).cloned()
    });
    let summary: Vec<_> = FEATURES
        .iter()
        .zip(&preferred)
        .map(|((_, _, label), gpu)| {
            format!("{label} {}", gpu.as_ref().map_or("CPU", |gpu| &gpu.name))
        })
        .collect();
    log::info!(target: "winshot_diagnostics", "Models run on: {} ({})", summary.join(", "), choice.timings);
    let _ = PREFERRED.set(preferred);
    Ok(())
}

/// Picks the devices in the background once Winshot has settled: the ones remembered in
/// `directory`, or the fastest after timing each for a few seconds. Timing waits while `busy`.
pub fn choose_devices(directory: &Path, busy: Arc<AtomicBool>) {
    let cache = directory.join("inference-device.json");
    thread::spawn(move || {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        thread::sleep(Duration::from_secs(20));
        if let Err(error) = choose(&cache, &busy) {
            log::warn!(target: "winshot_diagnostics", "Choosing where models run failed: {error:#}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(name: &str, index: i32) -> Gpu {
        Gpu {
            name: name.into(),
            index,
            key: format!("1002:755{index}:34901da2:192:32.0.32031.5009"),
        }
    }

    #[test]
    fn only_pick_a_gpu_that_beats_the_cpu_by_more_than_ten_percent() {
        let (first, second) = (gpu("First", 0), gpu("Second", 1));
        let ms = Duration::from_millis;
        assert!(best(ms(100), &[(&first, ms(90)), (&second, ms(112))]).is_none());
        assert!(best(ms(100), &[]).is_none());
        assert_eq!(
            best(ms(100), &[(&first, ms(85)), (&second, ms(60))]).map(|gpu| gpu.index),
            Some(1)
        );
    }

    #[test]
    fn read_and_write_the_original_cache_format() -> Result<()> {
        let original = r#"{"Signature":"1002:7550:34901da2:192:32.0.32031.5009|cpu 24|ort 1.24.4|v3","Devices":{"Background":"cpu","Text":"1002:7550:34901da2:192:32.0.32031.5009"},"Timings":"text: CPU 517 ms, GPU 30 ms"}"#;
        let choice: Choice = serde_json::from_str(original)?;
        assert_eq!(choice.devices["Text"], gpu("AMD", 0).key);
        assert_eq!(serde_json::to_string(&choice)?, original);
        Ok(())
    }

    #[test]
    fn signature_matches_the_original() {
        let (first, second) = (gpu("First", 0), gpu("Second", 1));
        let expected = format!(
            "{}|{}|cpu {}|ort 1.24.4|v3",
            first.key,
            second.key,
            thread::available_parallelism().map_or(1, usize::from)
        );
        assert_eq!(signature(&[first, second]), expected);
        let installer = include_str!("../../../../scripts/build-installer.ps1");
        let shipped =
            format!(r#"Id = "microsoft.ml.onnxruntime.directml"; Version = "{RUNTIME_VERSION}""#);
        assert!(installer.contains(&shipped));
    }
}
