use super::{BACKGROUND_SIDE, GPU_LARGE, LOADED, Model, initialize, locate, open_models};
use crate::faces;
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock, TryLockError,
        atomic::{AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Wdk::Graphics::Direct3D::{
        D3DKMT_SCHEDULINGPRIORITYCLASS_BELOW_NORMAL, D3DKMTSetProcessSchedulingPriorityClass,
    },
    Win32::{
        Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIDevice,
            IDXGIFactory1,
        },
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode},
            Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, GetCurrentProcess},
        },
    },
    core::Interface,
};

const FEATURES: [(Model, &str, &str); 4] = [
    (Model::Faces, "Faces", "face search"),
    (Model::People, "People", "people"),
    (Model::Background, "Background", "background removal"),
    (Model::Text, "Text", "text"),
];
const WORKER_ARGUMENT: &str = "--vision-device-timing";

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
        if !gpus.iter().any(|gpu| gpu.key == key) {
            let name = String::from_utf16_lossy(
                description
                    .Description
                    .split(|&c| c == 0)
                    .next()
                    .unwrap_or_default(),
            );
            gpus.push(Gpu {
                name: name.trim().to_owned(),
                index: index as i32,
                key,
            });
        }
    }
    Ok(gpus)
}

static PREFERRED: OnceLock<[Option<Gpu>; 4]> = OnceLock::new();

pub(super) fn preferred(model: Model) -> Option<&'static Gpu> {
    static FORCED: OnceLock<Option<Gpu>> = OnceLock::new();
    match std::env::var("WINSHOT_VISION_DEVICE")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "cpu" => return None,
        "directml" => {
            return FORCED
                .get_or_init(|| gpus().ok()?.into_iter().next())
                .as_ref();
        }
        _ => {}
    }
    let feature = FEATURES.iter().position(|&(m, _, _)| m == model)?;
    PREFERRED.get()?.get(feature)?.as_ref()
}

pub(super) fn adapter_index(gpu: Option<&Gpu>) -> Result<Option<i32>> {
    let Some(gpu) = gpu else {
        return Ok(None);
    };
    let index = gpus()?
        .into_iter()
        .find(|current| current.key == gpu.key)
        .with_context(|| format!("{} is no longer present.", gpu.name))?
        .index;
    Ok(Some(index))
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Choice {
    signature: String,
    devices: BTreeMap<String, String>,
    timings: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    processor: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Probe {
    choice: Option<Choice>,
    updated: bool,
    failures: Vec<String>,
}

fn signature(gpus: &[Gpu], version: &str) -> String {
    let adapters = gpus
        .iter()
        .map(|gpu| gpu.key.as_str())
        .collect::<Vec<_>>()
        .join("|");
    let processors = thread::available_parallelism().map_or(1, usize::from);
    format!("{adapters}|cpu {processors}|ort {version}|v3")
}

fn processor() -> String {
    use std::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
    }
    let brand: Vec<_> = (0x8000_0002..=0x8000_0004)
        .flat_map(|leaf| {
            let data = __cpuid(leaf);
            [data.eax, data.ebx, data.ecx, data.edx]
                .into_iter()
                .flat_map(u32::to_le_bytes)
        })
        .collect();
    String::from_utf8_lossy(&brand)
        .trim_matches([' ', '\0'])
        .to_owned()
}

fn read_choice(path: &Path) -> Option<Choice> {
    let file = fs::File::open(path).ok()?;
    serde_json::from_reader(file.take(64 * 1024)).ok()
}

fn best<'a>(cpu: Duration, times: &'a [(&Gpu, Duration)]) -> Option<&'a Gpu> {
    times
        .iter()
        .filter(|(_, elapsed)| *elapsed < cpu.mul_f64(0.9))
        .min_by_key(|(_, elapsed)| *elapsed)
        .map(|(gpu, _)| *gpu)
}

fn benchmark(model: Model, gpu: Option<&Gpu>) -> Result<Duration> {
    let mut sessions = open_models(model, gpu.map(|gpu| gpu.index))?;
    if model == Model::Faces {
        let fixture = RgbaImage::from_fn(1920, 1080, |x, y| {
            Rgba([
                (x ^ y) as u8,
                (y * 255 / 1080) as u8,
                (x * 255 / 1920) as u8,
                255,
            ])
        });
        return timed(|| faces::search(&fixture, &mut sessions, gpu.is_some()).map(drop));
    }
    let (width, height) = match model {
        Model::People => (faces::PEOPLE_SIDE, faces::PEOPLE_SIDE),
        Model::Background => (BACKGROUND_SIDE, BACKGROUND_SIDE),
        _ => (GPU_LARGE.0 as usize, GPU_LARGE.1 as usize),
    };
    let input =
        ort::value::Tensor::from_array(([1, 3, height, width], vec![0_f32; 3 * width * height]))?;
    timed(|| {
        sessions
            .main
            .run(ort::inputs![&input])
            .map(drop)
            .map_err(Into::into)
    })
}

fn timed(mut job: impl FnMut() -> Result<()>) -> Result<Duration> {
    job()?;
    let start = Instant::now();
    job()?;
    Ok(start.elapsed())
}

fn probe(cache: &Path) -> Result<Probe> {
    let mut output = Probe {
        choice: None,
        updated: false,
        failures: Vec::new(),
    };
    let Some(runtime) = locate("onnxruntime.dll", false) else {
        return Ok(output);
    };
    if !runtime.with_file_name("DirectML.dll").is_file() {
        return Ok(output);
    }
    let gpus = gpus()?;
    if gpus.is_empty() {
        return Ok(output);
    }
    let signature = signature(&gpus, initialize(&runtime)?);
    let processor = processor();
    let mut choice = read_choice(cache)
        .filter(|c| {
            c.signature == signature && c.processor.as_ref().is_none_or(|p| *p == processor)
        })
        .unwrap_or(Choice {
            signature,
            devices: BTreeMap::new(),
            timings: String::new(),
            processor: None,
        });
    let mut timings = Vec::new();
    for (model, key, label) in FEATURES {
        if locate(model.filename(), true).is_none() || choice.devices.contains_key(key) {
            continue;
        }
        let mut measure = |gpu: Option<&Gpu>| match benchmark(model, gpu) {
            Ok(elapsed) => Some(elapsed),
            Err(error) => {
                let name = gpu.map_or("CPU", |gpu| gpu.name.as_str());
                output
                    .failures
                    .push(format!("{name} can't run {label}: {error:#}"));
                None
            }
        };
        let cpu = measure(None);
        let times: Vec<_> = gpus
            .iter()
            .filter_map(|gpu| Some((gpu, measure(Some(gpu))?)))
            .collect();
        if let Some(cpu) = cpu {
            choice.devices.insert(
                key.into(),
                best(cpu, &times).map_or("cpu", |gpu| &gpu.key).into(),
            );
            let mut line = format!("{label}: CPU {:.0} ms", cpu.as_secs_f64() * 1000.);
            for (gpu, elapsed) in times {
                line.push_str(&format!(
                    ", {} {:.0} ms",
                    gpu.name,
                    elapsed.as_secs_f64() * 1000.
                ));
            }
            timings.push(line);
        }
    }
    if !timings.is_empty() {
        if !choice.timings.is_empty() {
            timings.insert(0, choice.timings);
        }
        choice.timings = timings.join("; ");
        output.updated = true;
    }
    if !choice.devices.is_empty() && choice.processor.is_none() {
        // The original cache identifies the CPU by processor count.
        choice.processor = Some(processor);
        output.updated = true;
    }
    output.choice = Some(choice);
    Ok(output)
}

/// Handle the private timing command before desktop or preference initialization.
pub fn device_timing_worker(args: &[String]) -> Option<Result<()>> {
    (args.first().is_some_and(|s| s == WORKER_ARGUMENT)).then(|| {
        let path = args.get(1).context("Missing inference cache path.")?;
        // These settings apply only to the timing process.
        unsafe {
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
            let _ = D3DKMTSetProcessSchedulingPriorityClass(
                GetCurrentProcess(),
                D3DKMT_SCHEDULINGPRIORITYCLASS_BELOW_NORMAL,
            );
        }
        let result = probe(Path::new(path))?;
        let mut output = io::stdout().lock();
        serde_json::to_writer(&mut output, &result)?;
        output.flush()?;
        Ok(())
    })
}

const IDLE: u8 = 0;
const BUSY: u8 = 1;
const STOP: u8 = 2;
const POLL: Duration = Duration::from_millis(40);

/// Low-priority timing runs outside the UI process, with its own model sessions.
pub struct DeviceTiming {
    state: Arc<AtomicU8>,
    worker: Option<JoinHandle<()>>,
}

impl DeviceTiming {
    pub fn start(directory: &Path) -> Self {
        let state = Arc::new(AtomicU8::new(IDLE));
        let cache = directory.join("inference-device.json");
        let worker = if !std::env::var("WINSHOT_VISION_DEVICE").is_ok_and(|value| {
            value.eq_ignore_ascii_case("cpu") || value.eq_ignore_ascii_case("directml")
        }) {
            let state = state.clone();
            thread::Builder::new().name("Model device timing".into()).spawn(move || {
                if let Err(error) = choose(&cache, &state) {
                    log::warn!(target: "winshot_diagnostics", "Choosing where models run failed: {error:#}");
                }
            }).ok()
        } else {
            None
        };
        Self { state, worker }
    }

    pub fn set_busy(&self, busy: bool) {
        let next = if busy { BUSY } else { IDLE };
        if self.state.swap(next, Ordering::AcqRel) != next
            && let Some(worker) = &self.worker
        {
            worker.thread().unpark();
        }
    }
}

impl Drop for DeviceTiming {
    fn drop(&mut self) {
        self.state.store(STOP, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn choose(path: &Path, state: &AtomicU8) -> Result<()> {
    let startup = Instant::now() + Duration::from_secs(20);
    let mut ready = startup;
    loop {
        match state.load(Ordering::Acquire) {
            STOP => return Ok(()),
            BUSY => {
                thread::park();
                ready = startup.max(Instant::now() + Duration::from_secs(2));
            }
            _ if Instant::now() >= ready => {
                if !inference_busy()
                    && let Some(result) = run_worker(path, state)?
                {
                    return install(path, result);
                }
                ready = Instant::now() + Duration::from_secs(2);
            }
            _ => thread::park_timeout(ready.saturating_duration_since(Instant::now())),
        }
    }
}

fn inference_busy() -> bool {
    matches!(LOADED.try_lock(), Err(TryLockError::WouldBlock))
}

fn run_worker(path: &Path, state: &AtomicU8) -> Result<Option<Probe>> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(WORKER_ARGUMENT)
        .arg(path)
        .creation_flags((CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS).0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not launch model timing.")?;
    let mut pipe = child.stdout.take().unwrap();
    thread::scope(|scope| {
        let read = scope.spawn(move || {
            let mut json = Vec::new();
            pipe.read_to_end(&mut json).map(|_| json)
        });
        let started = Instant::now();
        let outcome = loop {
            if state.load(Ordering::Acquire) != IDLE || inference_busy() {
                break Ok(None);
            }
            if started.elapsed() >= Duration::from_secs(120) {
                break Err(anyhow::anyhow!("Model timing timed out."));
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(Some(status)),
                Ok(None) => thread::park_timeout(POLL),
                Err(error) => break Err(error.into()),
            }
        };
        if !matches!(outcome, Ok(Some(_))) {
            let _ = child.kill();
            let _ = child.wait();
        }
        let Some(status) = outcome? else {
            return Ok(None);
        };
        ensure!(status.success(), "Model timing exited with {status}.");
        Ok(Some(serde_json::from_slice(&read.join().unwrap()?)?))
    })
}

fn install(cache: &Path, result: Probe) -> Result<()> {
    for failure in result.failures {
        log::info!(target: "winshot_diagnostics", "{failure}");
    }
    let Some(choice) = result.choice else {
        return Ok(());
    };
    let adapters = gpus()?;
    let gpus = FEATURES.map(|(_, key, _)| {
        let key = choice.devices.get(key)?;
        adapters.iter().find(|gpu| &gpu.key == key).cloned()
    });
    let summary = FEATURES
        .iter()
        .zip(&gpus)
        .map(|(&(_, _, label), gpu)| {
            format!("{label} {}", gpu.as_ref().map_or("CPU", |gpu| &gpu.name))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let _ = PREFERRED.set(gpus);
    log::info!(target: "winshot_diagnostics", "Models run on: {summary} ({})", choice.timings);
    if result.updated
        && let Err(error) = write_choice(cache, &choice)
    {
        log::debug!(target: "winshot_diagnostics", "Writing inference-device.json failed: {error}");
    }
    Ok(())
}

fn write_choice(path: &Path, choice: &Choice) -> Result<()> {
    let directory = path
        .parent()
        .context("Missing inference cache directory.")?;
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(file.as_file_mut(), choice)?;
    file.flush()?;
    file.persist(path)?;
    Ok(())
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
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("inference-device.json");
        let original = r#"{"Signature":"1002:7550:34901da2:192:32.0.32031.5009|cpu 24|ort 1.24.4|v3","Devices":{"Text":"1002:7550:34901da2:192:32.0.32031.5009","Background":"cpu"},"Timings":"text: CPU 517 ms, GPU 30 ms"}"#;
        fs::write(&path, original)?;
        let choice = read_choice(&path).unwrap();
        assert!(choice.processor.is_none());
        assert_eq!(choice.devices["Text"], gpu("AMD", 0).key);
        assert_eq!(choice.devices["Background"], "cpu");
        write_choice(&path, &choice)?;
        let expected: serde_json::Value = serde_json::from_str(original)?;
        let actual: serde_json::Value = serde_json::from_reader(fs::File::open(path)?)?;
        assert_eq!(actual, expected);
        Ok(())
    }

    #[test]
    fn signature_keeps_the_original_adapter_order_and_runtime_version() {
        let (first, second) = (gpu("First", 0), gpu("Second", 1));
        let expected = format!(
            "{}|{}|cpu {}|ort 1.24.4|v3",
            first.key,
            second.key,
            thread::available_parallelism().map_or(1, usize::from)
        );
        assert_eq!(signature(&[first, second], "1.24.4"), expected);
    }
}
