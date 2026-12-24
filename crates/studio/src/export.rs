//! Renders the edited video to an MP4 or GIF file on its own thread.

use crate::audio::{Mixer, Track};
use crate::media::FileStamp;
use crate::media::{Cancelled, Process, Rate, Temp, YUV_FILTER, check, ffmpeg, file_arg};
use crate::model::Project;
use crate::raster::Channels;
use crate::render::{Options, layout};
use crate::source::{Quality, Renderer, Source};
use crate::timing::TimeMap;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TrySendError, sync_channel};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Format {
    #[default]
    Mp4,
    Gif,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fidelity {
    #[default]
    High,
    Medium,
    Low,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub format: Format,
    pub scale: f64,
    pub quality: Fidelity,
    pub gif_fps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Mp4,
            scale: 1.0,
            quality: Fidelity::High,
            gif_fps: 15,
        }
    }
}

pub struct Job {
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<(PathBuf, Option<FileStamp>)>>,
}

/// Replacement requires a confirmed stamp from Save As or Studio's last save.
#[derive(Clone, Copy)]
pub enum Publication {
    New,
    SaveAs(Option<FileStamp>),
}

impl Publication {
    pub fn confirmed(path: &Path) -> std::io::Result<Self> {
        FileStamp::read(path).map(Self::SaveAs)
    }

    fn verify(self, path: &Path) -> Result<bool> {
        let Self::SaveAs(stamp) = self else {
            return Ok(false);
        };
        if FileStamp::read(path)? != stamp {
            bail!("The destination changed during the export. Choose Save As again.");
        }
        Ok(stamp.is_some())
    }
}

impl Job {
    pub fn start(
        source: Arc<Source>,
        project: Arc<Project>,
        settings: Settings,
        to: PathBuf,
        publication: Publication,
        repaint: impl Fn() + Send + 'static,
    ) -> Self {
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, result) = sync_channel(1);
        let (shared, stop) = (progress.clone(), cancel.clone());
        let fonts = crate::text::CacheLease::new();
        std::thread::Builder::new()
            .name("studio export".into())
            .spawn(move || {
                let _fonts = fonts;
                let report = |value: f64| {
                    let step = (value.clamp(0.0, 1.0) * 1000.0) as u32;
                    if shared.fetch_max(step, Ordering::Relaxed) < step {
                        repaint();
                    }
                };
                let work = std::panic::AssertUnwindSafe(|| {
                    run(&source, project, settings, &to, publication, &stop, &report)
                });
                let outcome = std::panic::catch_unwind(work)
                    .unwrap_or_else(|_| Err(anyhow!("The export stopped unexpectedly.")));
                let _ = sender.send(outcome.map(|()| {
                    // The UI may not poll until long after the render finished.
                    let stamp = FileStamp::read(&to).ok().flatten();
                    (to, stamp)
                }));
                repaint();
            })
            .expect("a thread can start");
        Self {
            progress,
            cancel,
            result,
        }
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn finished(&self) -> Option<Result<(PathBuf, Option<FileStamp>)>> {
        self.result.try_recv().ok()
    }

    #[cfg(test)]
    pub fn wait(self) -> Result<PathBuf> {
        self.result.recv().unwrap().map(|(path, _)| path)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The output size at a scale of the original.
pub fn output_size(source: &Source, project: &Project, scale: f64) -> (u32, u32) {
    let layout = layout(project, source.media.size(), Options::export(scale));
    (layout.width as u32, layout.height as u32)
}

/// Whether the export would only repeat what the file already contains.
fn is_a_copy(source: &Source, project: &Project, settings: Settings) -> bool {
    let telemetry = &source.telemetry;
    settings
        == Settings {
            gif_fps: settings.gif_fps,
            ..Settings::default()
        }
        && !project.has_edits()
        && (!telemetry.has_pointer() || telemetry.cursor_in_video)
        && (telemetry.keys.is_empty() || telemetry.shortcuts_in_video)
        && telemetry.camera.is_none()
        && project.camera_path.is_none()
        && source
            .media
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
}

pub fn run(
    source: &Arc<Source>,
    project: Arc<Project>,
    settings: Settings,
    to: &Path,
    publication: Publication,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    if !to
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(settings.format.extension()))
    {
        bail!(
            "Choose a filename ending in .{}.",
            settings.format.extension()
        );
    }
    let same = |a: &Path, b: &Path| {
        let full = |p: &Path| {
            std::fs::canonicalize(p)
                .or_else(|_| std::path::absolute(p))
                .unwrap_or_else(|_| p.into())
        };
        let (a, b) = (full(a), full(b));
        #[cfg(windows)]
        {
            a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
        }
        #[cfg(not(windows))]
        {
            a == b
        }
    };
    let original = same(to, &source.media.path);
    if same(to, source.media.input_path())
        || source
            .telemetry
            .camera
            .as_ref()
            .is_some_and(|c| same(to, &c.path))
        || project.camera_path.as_ref().is_some_and(|p| same(to, p))
        || (original && matches!(publication, Publication::New))
    {
        bail!("Choose another name. The recording itself is not overwritten.");
    }
    if original {
        let opened = source
            .media
            .original_stamp()
            .context("The recording itself is not overwritten.")?;
        if let Publication::SaveAs(Some(confirmed)) = publication
            && confirmed != opened
        {
            bail!("The recording changed since it was opened. Choose another name.");
        }
    }
    let map = TimeMap::new(&project);
    if map.duration() < 0.01 {
        bail!("There is nothing left to export. Remove a cut first.");
    }
    // Written beside the destination and renamed at the end, so a failure never leaves half a file.
    let directory = to
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let partial = Temp(directory.join(format!(
        ".winshot-{}.partial",
        uuid::Uuid::new_v4().simple()
    )));
    if is_a_copy(source, &project, settings) {
        copy_input(source, &partial.0, cancel, progress)?;
    } else {
        match settings.format {
            Format::Mp4 => mp4(
                source, &project, &map, settings, &partial.0, cancel, progress,
            )?,
            Format::Gif => {
                let mut renderer = Renderer::new(
                    source.clone(),
                    project,
                    Options::export(settings.scale),
                    Quality::Export,
                );
                gif(&map, settings, &mut renderer, &partial.0, cancel, progress)?;
            }
        }
    }
    check(cancel)?;
    let overwrite = publication.verify(to)?;
    if original {
        replace_original(source, &partial.0, to, overwrite, cancel)?;
        source.media.remember_replacement();
    } else {
        publish(&partial.0, to, overwrite)
            .with_context(|| format!("Could not save {}", to.display()))?;
    }
    progress(1.0);
    Ok(())
}

fn copy_input(
    source: &Source,
    to: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    let mut input = std::fs::File::open(source.media.input_path())?;
    let mut output = std::fs::File::create_new(to)?;
    let mut buffer = vec![0; 1024 * 1024];
    let mut written = 0u64;
    loop {
        check(cancel)?;
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        output.write_all(&buffer[..count])?;
        written += count as u64;
        progress(0.99 * written as f64 / source.media.bytes.max(1) as f64);
    }
    output.sync_all()?;
    Ok(())
}

/// Save As over the source keeps the original in Editor Sources/<id>/<name>.
/// The directory is on the same volume so Windows can back up and publish in
/// a single operation. Never delete a recovery copy on a failed replacement.
fn replace_original(
    source: &Source,
    from: &Path,
    to: &Path,
    exists: bool,
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    let parent = to.parent().context("Choose a save directory.")?;
    let root = parent.join("Editor Sources");
    std::fs::create_dir_all(&root)?;
    if !std::fs::symlink_metadata(&root)?.is_dir() {
        bail!("Choose another name. The backup directory is unavailable.");
    }
    let directory = root.join(uuid::Uuid::new_v4().to_string());
    let backup = directory.join(to.file_name().context("Choose a file name.")?);
    std::fs::create_dir(&directory)?;
    let result = (|| -> Result<()> {
        if !exists {
            // The input disappeared before Save As. Preserve the opened
            // bytes first and never replace a file that appeared meanwhile.
            let pending = Temp(directory.join("source.partial"));
            copy_input(source, &pending.0, cancel, &|_| {})?;
            check(cancel)?;
            publish(&pending.0, &backup, false)?;
            publish(from, to, false)?;
        } else {
            check(cancel)?;
            replace_with_backup(from, to, &backup).with_context(|| {
                format!(
                    "Could not replace {}. Recovery location: {}",
                    to.display(),
                    backup.display()
                )
            })?;
        }
        Ok(())
    })();
    if result.is_err() {
        // Recover the narrow Windows failure case where the old file was
        // moved to backup but the replacement could not be published.
        recover_missing(to, &backup);
        let _ = std::fs::remove_dir(directory);
    }
    result
}

fn recover_missing(to: &Path, backup: &Path) {
    if to.try_exists().is_ok_and(|exists| !exists) && backup.is_file() {
        let _ = publish(backup, to, false);
    }
}

#[cfg(windows)]
fn replace_with_backup(from: &Path, to: &Path, backup: &Path) -> std::io::Result<()> {
    use windows::{
        Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW},
        core::HSTRING,
    };
    let (from, to, backup) = (
        HSTRING::from(from.as_os_str()),
        HSTRING::from(to.as_os_str()),
        HSTRING::from(backup.as_os_str()),
    );
    // SAFETY: all paths are live null-terminated strings on the same volume.
    unsafe { ReplaceFileW(&to, &from, &backup, REPLACE_FILE_FLAGS(0), None, None) }
        .map_err(std::io::Error::other)
}

#[cfg(not(windows))]
fn replace_with_backup(from: &Path, to: &Path, backup: &Path) -> std::io::Result<()> {
    std::fs::hard_link(to, backup)?;
    std::fs::rename(from, to)
}

/// Automatic saves choose a free name before encoding starts. Another app
/// or Studio window might claim that name during a long export. Only Save As
/// carries explicit permission to replace an existing destination.
fn publish(from: &Path, to: &Path, overwrite: bool) -> std::io::Result<()> {
    if overwrite {
        return std::fs::rename(from, to);
    }
    #[cfg(windows)]
    {
        use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
        let from = HSTRING::from(from.as_os_str());
        let to = HSTRING::from(to.as_os_str());
        // SAFETY: both null-terminated strings live throughout the call.
        unsafe { MoveFileW(&from, &to) }.map_err(std::io::Error::other)
    }
    #[cfg(not(windows))]
    {
        // The staging file is removed by its Temp guard after publication.
        std::fs::hard_link(from, to)
    }
}

/// SRT files use the same publish step and destination guard as video. Stage
/// alongside the selected file, flush the whole body, then replace atomically.
pub(crate) fn save_subtitles(
    project: &Project,
    to: &Path,
    publication: Publication,
    cancel: &AtomicBool,
) -> Result<()> {
    if !to
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
    {
        bail!("Choose a filename ending in .srt.");
    }
    check(cancel)?;
    let text = crate::captions::to_srt(&project.captions, &TimeMap::new(project));
    let partial = Temp(to.with_file_name(format!(
        ".winshot-{}.partial",
        uuid::Uuid::new_v4().simple()
    )));
    {
        let mut out = std::fs::File::create_new(&partial.0)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
    }
    check(cancel)?;
    let overwrite = publication.verify(to)?;
    publish(&partial.0, to, overwrite).with_context(|| format!("Could not save {}", to.display()))
}

static ENCODERS: LazyLock<Option<String>> = LazyLock::new(|| {
    let output = ffmpeg()
        .arg("-encoders")
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
});

fn has_encoder(name: &str) -> Option<bool> {
    Some(
        ENCODERS
            .as_ref()?
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(name)),
    )
}

#[cfg(all(windows, not(test)))]
fn hardware_encoder() -> Option<&'static str> {
    winshot_recording::studio_hardware_encoder().filter(|name| has_encoder(name) == Some(true))
}

#[cfg(any(not(windows), test))]
fn hardware_encoder() -> Option<&'static str> {
    None
}

const AUDIO_BITRATE: u32 = 128_000;

/// Windows Studio budgets the final, already scaled canvas. Speed-ups get
/// additional bits per second. Cuts and freezes do not count as sped-up frames.
fn video_bitrate(
    quality: Fidelity,
    (w, h): (u32, u32),
    fps: f64,
    source_bitrate: Option<f64>,
    map: &TimeMap,
) -> u32 {
    let (floor, cap, ratio, bits) = match quality {
        Fidelity::Low => (64_000., 12_000_000., 0.5, 0.12),
        Fidelity::Medium => (128_000., 30_000_000., 0.8, 0.22),
        Fidelity::High => (256_000., 80_000_000., 1., 0.40),
    };
    let mut target = w as f64 * h as f64 * fps.round().clamp(1., 240.) * bits;
    if let Some(bitrate) = source_bitrate {
        let kept: f64 = map.pieces.iter().map(|p| p.src_end() - p.src_start).sum();
        target = target.min(bitrate * ratio * (kept / map.duration()).clamp(1., 10.));
    }
    target.clamp(floor, cap).round() as u32
}

pub fn estimated_bytes(
    source: &Source,
    project: &Project,
    settings: Settings,
    map: &TimeMap,
) -> Option<u64> {
    if settings.format != Format::Mp4 || settings.quality == Fidelity::High || map.duration() <= 0.
    {
        return None;
    }
    let bitrate = source.media.comparable_bitrate?;
    let video = video_bitrate(
        settings.quality,
        output_size(source, project, settings.scale),
        source.media.rate.fps(),
        Some(bitrate),
        map,
    );
    let tracks = if project.muted {
        0
    } else {
        source.media.audio_streams
    };
    let bytes =
        (video as f64 + tracks as f64 * AUDIO_BITRATE as f64) * map.duration() / 8. * 1.03 + 16384.;
    (bytes.is_finite() && bytes < i64::MAX as f64).then(|| bytes.ceil() as u64)
}

fn encoder_args(encoder: &str, bitrate: u32, rate: Rate, quality: Fidelity) -> Vec<String> {
    let options = match encoder {
        "h264_amf" => ["-rc", "vbr_peak"],
        "h264_nvenc" => ["-rc", "vbr"],
        "h264_qsv" | "libx264" => ["-preset", "fast"],
        _ => ["-hw_encoding", "0"],
    };
    let profile = if quality == Fidelity::Low {
        "main"
    } else {
        "high"
    };
    [
        "-c:v",
        encoder,
        options[0],
        options[1],
        "-b:v",
        &bitrate.to_string(),
        "-profile:v",
        profile,
        "-bf",
        "0",
        "-g",
        &rate.fps().round().to_string(),
    ]
    .map(String::from)
    .to_vec()
}

/// Draws frames and feeds them to an encoder on another thread, so both work at once.
fn feed(
    mut encoder: Process,
    mut frames: impl Iterator<Item = Result<Vec<u8>>>,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut pipe = encoder.stdin()?;
    let (sender, images) = sync_channel::<Vec<u8>>(3);
    let writer =
        std::thread::spawn(move || images.iter().all(|image| pipe.write_all(&image).is_ok()));
    let mut drawn = Ok(());
    'frames: loop {
        if let Err(error) = check(cancel) {
            drawn = Err(error);
            break;
        }
        let Some(frame) = frames.next() else { break };
        match check(cancel).and(frame) {
            Ok(mut image) => loop {
                match sender.try_send(image) {
                    Ok(()) => break,
                    Err(TrySendError::Disconnected(_)) => break 'frames,
                    Err(TrySendError::Full(frame)) => {
                        if let Err(error) = check(cancel) {
                            drawn = Err(error);
                            break 'frames;
                        }
                        image = frame;
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            },
            Err(error) => {
                drawn = Err(error);
                break;
            }
        }
    }
    drop(sender);
    while drawn.is_ok() && !writer.is_finished() {
        drawn = check(cancel);
        std::thread::sleep(Duration::from_millis(2));
    }
    if drawn.is_err() {
        // Ending the encoder first unblocks the writer.
        drop(encoder);
        let _ = writer.join();
        return drawn;
    }
    let wrote_all = writer.join().unwrap_or(false);
    encoder.finish(cancel)?;
    ensure!(wrote_all, "FFmpeg stopped reading frames.");
    Ok(())
}

fn raw_input(width: f64, height: f64, rate: Rate, channels: Channels) -> [String; 10] {
    let pixels = match channels {
        Channels::Rgba => "rgba",
        Channels::Rgb => "rgb24",
    };
    [
        "-f",
        "rawvideo",
        "-pix_fmt",
        pixels,
        "-s",
        &format!("{width}x{height}"),
        "-r",
        &rate.to_string(),
        "-i",
        "pipe:0",
    ]
    .map(String::from)
}

struct FrameSchedule {
    rate: Rate,
    end: f64,
    count: usize,
}

impl FrameSchedule {
    fn new(rate: Rate, end: f64) -> Self {
        Self {
            rate,
            end,
            count: ((end * rate.fps() - 1e-9).ceil() as usize).max(1),
        }
    }

    fn time(&self, index: usize) -> f64 {
        index as f64 * f64::from(self.rate.den) / f64::from(self.rate.num)
    }

    fn final_ticks(&self, timescale: u32) -> u64 {
        let ticks = |time: f64| (time * f64::from(timescale)).round() as u64;
        ticks(self.end)
            .saturating_sub(ticks(self.time(self.count - 1)))
            .max(1)
    }
}

fn encode_with_fallback(
    hardware: Option<&str>,
    software: &str,
    to: &Path,
    cancel: &AtomicBool,
    mut encode: impl FnMut(&str) -> Result<()>,
    validate: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if let Some(hardware) = hardware {
        check(cancel)?;
        if encode(hardware).and_then(|()| validate()).is_ok() {
            return Ok(());
        }
        check(cancel)?;
        match std::fs::remove_file(to) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    encode(software)
}

fn validate_mp4(
    path: &Path,
    size: (u32, u32),
    schedule: &FrameSchedule,
    audio_tracks: usize,
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    let info = crate::media::probe(path)?;
    let streams = info["streams"]
        .as_array()
        .context("Missing encoded streams")?;
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video")
        .context("Missing encoded video")?;
    let duration = video["duration"]
        .as_str()
        .and_then(|value| value.parse::<f64>().ok());
    let frames = video["nb_frames"]
        .as_str()
        .and_then(|value| value.parse::<usize>().ok());
    ensure!(
        video["codec_name"] == "h264"
            && video["width"] == size.0
            && video["height"] == size.1
            && frames == Some(schedule.count)
            && duration.is_some_and(|value| (value - schedule.end).abs() <= 0.00001)
            && streams
                .iter()
                .filter(|stream| stream["codec_type"] == "audio")
                .count()
                == audio_tracks,
        "The encoder returned an incomplete video."
    );
    let mut decode = ffmpeg();
    decode
        .args(["-xerror", "-err_detect", "explode", "-i"])
        .arg(file_arg(path))
        .args(["-map", "0:v", "-map", "0:a?", "-f", "null", "-"]);
    Process::spawn(decode)?.finish(cancel)
}

fn mp4(
    source: &Arc<Source>,
    project: &Arc<Project>,
    map: &TimeMap,
    settings: Settings,
    to: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    // Keep independently recorded sources independently editable. Preview
    // uses a mix, but every input track gets its own cut and retimed AAC track.
    let mut sound = Vec::new();
    if !project.muted {
        for index in 0..source.media.audio_streams {
            check(cancel)?;
            let file = Temp::new("track.wav")?;
            let track = Track::decode(&source.media, Some(index), cancel)?;
            Mixer::new(Arc::new(track), map.clone()).write(&file.0, cancel)?;
            sound.push(file);
        }
    }
    let rate = source.media.rate;
    let size = output_size(source, project, settings.scale);
    let bitrate = video_bitrate(
        settings.quality,
        size,
        rate.fps(),
        source.media.comparable_bitrate,
        map,
    );
    let schedule = FrameSchedule::new(rate, map.duration());
    let timescale = rate.num * (1_000_000 / rate.num).max(1);
    let final_ticks = schedule.final_ticks(timescale);
    let encode = |encoder: &str| {
        let mut renderer = Renderer::new(
            source.clone(),
            project.clone(),
            Options::export(settings.scale),
            Quality::Export,
        );
        let mut command = ffmpeg();
        command.args(raw_input(
            f64::from(size.0),
            f64::from(size.1),
            rate,
            Channels::Rgb,
        ));
        for file in &sound {
            command.arg("-i").arg(file_arg(&file.0));
        }
        let filter = if encoder == "h264_qsv" {
            &format!("{YUV_FILTER},format=nv12")
        } else {
            YUV_FILTER
        };
        command.args(["-map", "0:v", "-vf", filter]);
        for index in 1..=sound.len() {
            command.args(["-map", &format!("{index}:a")]);
        }
        if !sound.is_empty() {
            command.args(["-c:a", "aac", "-b:a", &AUDIO_BITRATE.to_string()]);
        }
        let pixels = u64::from(size.0) * u64::from(size.1);
        if encoder == "libx264" && pixels >= 2560 * 1440 {
            // Auto threads can retain dozens of full-size frames, in addition to the lookahead.
            let cap = if pixels >= 6_000_000 { 12 } else { 16 };
            let cores = std::thread::available_parallelism().map_or(1, usize::from);
            if cores * 3 / 2 > cap {
                command.args(["-threads:v", &cap.to_string()]);
            }
        }
        command
            .args(encoder_args(encoder, bitrate, rate, settings.quality))
            // With no B-frames the last packet is the final presentation sample.
            .args([
                "-fps_mode",
                "passthrough",
                "-enc_time_base",
                &format!("1/{timescale}"),
                "-video_track_timescale",
                &timescale.to_string(),
                "-movie_timescale",
                &timescale.to_string(),
                "-bsf:v",
                &format!(
                    "setts=duration=if(eq(N\\,{})\\,{final_ticks}\\,DURATION)",
                    schedule.count - 1
                ),
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "tv",
            ])
            .args(["-movflags", "+faststart", "-f", "mp4", "-y"])
            .arg(file_arg(to))
            .stdin(Stdio::piped());
        let times = (0..schedule.count).map(|i| map.source(schedule.time(i)));
        let frames = renderer
            .render_sequence(times, Channels::Rgb)
            .enumerate()
            .map(|(i, frame)| {
                progress(i as f64 / schedule.count as f64 * 0.99);
                frame
            });
        feed(Process::spawn(command)?, frames, cancel)
    };
    let software = if has_encoder("libx264") == Some(false) {
        "h264_mf"
    } else {
        "libx264"
    };
    let hardware = (software == "libx264").then(hardware_encoder).flatten();
    encode_with_fallback(hardware, software, to, cancel, encode, || {
        validate_mp4(to, size, &schedule, sound.len(), cancel)
    })
}

fn gif(
    map: &TimeMap,
    settings: Settings,
    renderer: &mut Renderer,
    to: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    let rate = Rate {
        num: settings.gif_fps.clamp(5, 30),
        den: 1,
    };
    let size = (renderer.scene.layout.width, renderer.scene.layout.height);
    let schedule = FrameSchedule::new(rate, map.duration());
    let count = schedule.count;

    // One palette for the whole GIF, from a sample of its frames. Reading every frame first
    // would hold them all in memory.
    let palette = Temp::new("palette.png")?;
    let samples = count.min(40);
    let mut command = ffmpeg();
    command
        .args(raw_input(size.0, size.1, rate, Channels::Rgba))
        .args([
            "-vf",
            "palettegen=stats_mode=full",
            "-frames:v",
            "1",
            "-update",
            "1",
            "-y",
        ])
        .arg(file_arg(&palette.0))
        .stdin(Stdio::piped());
    let times = (0..samples).map(|i| map.source(schedule.time(i * count / samples)));
    let frames = renderer
        .render_sequence(times, Channels::Rgba)
        .enumerate()
        .map(|(i, frame)| {
            progress(i as f64 / samples as f64 * 0.2);
            frame
        });
    feed(Process::spawn(command)?, frames, cancel)?;

    let mut command = ffmpeg();
    command
        .args(raw_input(size.0, size.1, rate, Channels::Rgba))
        .args(["-f", "image2", "-pattern_type", "none", "-i"])
        .arg(file_arg(&palette.0))
        .args([
            "-lavfi",
            "[0:v][1:v]paletteuse=dither=sierra2_4a:diff_mode=rectangle",
        ])
        .args([
            "-loop",
            "0",
            "-final_delay",
            &schedule.final_ticks(100).to_string(),
            "-f",
            "gif",
            "-y",
        ])
        .arg(file_arg(to))
        .stdin(Stdio::piped());
    let times = (0..count).map(|i| map.source(schedule.time(i)));
    let frames = renderer
        .render_sequence(times, Channels::Rgba)
        .enumerate()
        .map(|(i, frame)| {
            progress(0.2 + i as f64 / count as f64 * 0.79);
            frame
        });
    feed(Process::spawn(command)?, frames, cancel)
}

pub fn was_cancelled(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Cancelled>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::RATE;
    use crate::media::testing::{NEVER, number, video};
    use crate::media::{Frames, Media};
    use crate::model::*;
    use crate::raster::Image;
    use crate::telemetry::Telemetry;

    #[test]
    fn packed_rgb_and_rgba_encode_the_same_yuv_samples() {
        let (w, h) = (66, 42);
        let mut image = Image::new(w, h);
        for (i, p) in image.px.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % w, i / w);
            p.copy_from_slice(&[(x * 19 + y * 43) as u8, (y * 37) as u8, (x * 23) as u8, 255]);
        }
        let convert = |channels| {
            let rate = Rate { num: 30, den: 1 };
            let mut child = ffmpeg()
                .args(raw_input(w as f64, h as f64, rate, channels))
                .args([
                    "-vf",
                    YUV_FILTER,
                    "-threads:v",
                    "1",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(&channels.bytes(image.clone()))
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout.len(), w * h * 3 / 2);
            output.stdout
        };
        assert_eq!(convert(Channels::Rgba), convert(Channels::Rgb));
    }

    struct Fixture {
        _file: Temp,
        source: Arc<Source>,
        project: Project,
    }

    fn fixture(seconds: usize) -> Fixture {
        let file = video(seconds);
        let media = Media::open(&file.0).unwrap();
        let project = Project::new(media.duration, Look::default());
        let source = Arc::new(Source {
            media,
            telemetry: Telemetry::default(),
            directory: "".into(),
        });
        Fixture {
            _file: file,
            source,
            project,
        }
    }

    impl Fixture {
        fn export(&self, settings: Settings) -> (Temp, Media) {
            let out = Temp::new(&format!("out.{}", settings.format.extension())).unwrap();
            let job = Job::start(
                self.source.clone(),
                Arc::new(self.project.clone()),
                settings,
                out.0.clone(),
                Publication::New,
                || {},
            );
            job.wait().unwrap();
            let media = Media::open(&out.0).unwrap();
            (out, media)
        }
    }

    fn frame(media: &Media, index: i64) -> Arc<Image> {
        let (w, h) = (media.width as usize, media.height as usize);
        Frames::new(media.clone(), w, h, 1)
            .at(index as f64 / media.rate.fps())
            .unwrap()
    }

    #[test]
    fn edited_mp4_and_gif_keep_the_last_partial_frame() {
        use image::AnimationDecoder;
        let mut f = fixture(2);
        // The 12.5 ms tail is less than half a frame at both output rates.
        f.project.trim_end = 1.0125;
        let (mp4, movie) = f.export(Settings::default());
        let schedule = FrameSchedule::new(f.source.media.rate, f.project.trim_end);
        validate_mp4(&mp4.0, (160, 90), &schedule, 1, &NEVER).unwrap();
        assert_eq!(schedule.count, 31);
        assert!((movie.duration - 1.0125).abs() < 0.00001);
        assert_eq!(number(&frame(&movie, 30)), 30);

        let (gif, _) = f.export(Settings {
            format: Format::Gif,
            ..Settings::default()
        });
        let file = std::io::BufReader::new(std::fs::File::open(&gif.0).unwrap());
        let frames = image::codecs::gif::GifDecoder::new(file)
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        assert_eq!(frames.len(), 16);
        assert_eq!(frames.last().unwrap().delay().numer_denom_ms(), (10, 1));
    }

    #[test]
    fn mp4_preserves_fractional_cadence_at_a_partial_end() {
        let input = Temp::new("fractional.mp4").unwrap();
        let mut command = ffmpeg();
        command
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=64x64:r=30000/1001:d=2",
                "-c:v",
                "libx264",
            ])
            .arg(file_arg(&input.0));
        Process::spawn(command).unwrap().finish(&NEVER).unwrap();
        let media = Media::open(&input.0).unwrap();
        let mut project = Project::new(media.duration, Look::default());
        project.trim_end = 1.005;
        let f = Fixture {
            _file: input,
            source: Arc::new(Source {
                media,
                telemetry: Telemetry::default(),
                directory: "".into(),
            }),
            project,
        };
        let (output, movie) = f.export(Settings::default());
        let rate = Rate {
            num: 30000,
            den: 1001,
        };
        let schedule = FrameSchedule::new(rate, 1.005);
        validate_mp4(&output.0, (64, 64), &schedule, 0, &NEVER).unwrap();
        assert_eq!(movie.rate, rate);
        assert_eq!(schedule.count, 31);
    }

    #[test]
    fn encoder_failures_discard_the_first_attempt_before_retrying() {
        let output = Temp::new("attempt.mp4").unwrap();
        let schedule = FrameSchedule::new(Rate { num: 30, den: 1 }, 1.0125);
        for exit_success in [false, true] {
            let mut attempts = vec![];
            encode_with_fallback(
                Some("hardware"),
                "libx264",
                &output.0,
                &NEVER,
                |encoder| {
                    attempts.push(encoder.to_owned());
                    assert!(!output.0.exists());
                    std::fs::write(&output.0, encoder)?;
                    if encoder == "hardware" && !exit_success {
                        let mut command = ffmpeg();
                        command.arg("-invalid-option");
                        Process::spawn(command)?.finish(&NEVER)?;
                    }
                    Ok(())
                },
                || validate_mp4(&output.0, (160, 90), &schedule, 0, &NEVER),
            )
            .unwrap();
            assert_eq!(attempts, ["hardware", "libx264"]);
            assert_eq!(std::fs::read_to_string(&output.0).unwrap(), "libx264");
            std::fs::remove_file(&output.0).unwrap();
        }
    }

    #[test]
    fn h264_budgets_and_size_estimates_follow_windows_studio() {
        let mut f = fixture(3);
        let map = TimeMap::new(&f.project);
        let source = Arc::get_mut(&mut f.source).unwrap();
        source.media.width = 1920.;
        source.media.height = 1080.;
        source.media.comparable_bitrate = Some(250_000.);
        let budget = |quality, map| video_bitrate(quality, (1920, 1080), 30., Some(250_000.), map);
        assert_eq!(budget(Fidelity::Medium, &map), 200_000);
        assert_eq!(budget(Fidelity::Low, &map), 125_000);
        assert_eq!(budget(Fidelity::High, &map), 256_000);
        let settings = Settings {
            quality: Fidelity::Medium,
            ..Default::default()
        };
        assert!(estimated_bytes(source, &f.project, Settings::default(), &map).is_none());
        assert!(
            estimated_bytes(
                source,
                &f.project,
                Settings {
                    format: Format::Gif,
                    ..settings
                },
                &map
            )
            .is_none()
        );
        let bytes = estimated_bytes(source, &f.project, settings, &map).unwrap();
        assert_eq!(
            bytes,
            (328_000. * 3. / 8. * 1.03_f64 + 16384.).ceil() as u64
        );
        f.project.muted = true;
        assert!(estimated_bytes(source, &f.project, settings, &map).unwrap() < bytes);
        f.project.speeds.push(Speed {
            start_time: 0.,
            end_time: 3.,
            speed_factor: 2.,
            ..Default::default()
        });
        assert_eq!(budget(Fidelity::Medium, &TimeMap::new(&f.project)), 400_000);
        source.media.comparable_bitrate = None;
        assert!(estimated_bytes(source, &f.project, settings, &map).is_none());
    }

    #[test]
    fn editing_a_movie_with_separate_audio_tracks_preserves_the_tracks() {
        let input = video(3);
        let file = Temp::new("two-tracks.mp4").unwrap();
        let mut command = ffmpeg();
        command
            .arg("-i")
            .arg(file_arg(&input.0))
            .args([
                "-map", "0:v", "-map", "0:a", "-map", "0:a", "-c", "copy", "-y",
            ])
            .arg(file_arg(&file.0));
        Process::spawn(command).unwrap().finish(&NEVER).unwrap();
        let media = Media::open(&file.0).unwrap();
        assert_eq!(media.audio_streams, 2);
        let mut project = Project::new(media.duration, Look::default());
        project.trim_start = 0.5;
        let f = Fixture {
            _file: file,
            project,
            source: Arc::new(Source {
                media,
                telemetry: Telemetry::default(),
                directory: "".into(),
            }),
        };
        let (_out, rendered) = f.export(Settings::default());
        assert_eq!(rendered.audio_streams, 2);
        for index in 0..2 {
            let audio = Track::decode(&rendered, Some(index), &NEVER).unwrap();
            assert!((audio.len() as f64 / RATE as f64 - 2.5).abs() < 0.05);
            let peaks = audio.peaks(5, 2.5, &NEVER).unwrap();
            assert!(peaks[1] > 0.2 && peaks[4] < 0.02);
        }
    }

    #[test]
    fn srt_publication_rejects_cancellation_stale_confirmation_and_source_extensions() {
        let fixture = crate::document::testing::Fixture::new(2);
        let mut project = Project::new(2., Look::default());
        project.captions.push(crate::model::Caption {
            text: "Test".to_owned(),
            start_time: 0.,
            end_time: 1.,
            ..Default::default()
        });
        std::fs::create_dir_all(&fixture.root).unwrap();
        let path = fixture.root.join("subtitles.srt");
        let save = |publication, cancel| save_subtitles(&project, &path, publication, cancel);
        let unconfirmed = Publication::confirmed(&path).unwrap();
        std::fs::write(&path, b"external edit").unwrap();
        assert!(save(unconfirmed, &NEVER).is_err());
        let existing = Publication::confirmed(&path).unwrap();
        let cancelled = AtomicBool::new(true);
        assert!(save(existing, &cancelled).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
        std::fs::write(&path, b"a newer external edit").unwrap();
        assert!(save(existing, &NEVER).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"a newer external edit");
        let source = &fixture.video.0;
        let before = std::fs::read(source).unwrap();
        assert!(
            save_subtitles(
                &project,
                source,
                Publication::confirmed(source).unwrap(),
                &NEVER
            )
            .is_err()
        );
        assert_eq!(std::fs::read(source).unwrap(), before);
        save(Publication::confirmed(&path).unwrap(), &NEVER).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Test"));
        assert!(
            !std::fs::read_dir(&fixture.root)
                .unwrap()
                .flatten()
                .any(|entry| entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "partial"))
        );
    }

    #[test]
    fn confirmed_save_as_preserves_the_unedited_take_across_cancel_failure_and_retry() {
        let files = crate::document::testing::Fixture::recorded_camera();
        let path = &files.video.0;
        let original = std::fs::read(path).unwrap();
        let media = Media::prepare(path, |_| true).unwrap();
        let mut project = Project::new(media.duration, Look::default());
        let source = Arc::new(Source {
            media,
            telemetry: Telemetry::default(),
            directory: files.root.clone(),
        });
        project.trim_end = 1.;
        let save = |mode, cancel: &AtomicBool, progress: &dyn Fn(f64)| {
            run(
                &source,
                Arc::new(project.clone()),
                Settings::default(),
                path,
                mode,
                cancel,
                progress,
            )
        };
        let cancelled = AtomicBool::new(false);
        let confirmed = Publication::confirmed(path).unwrap();
        let denied = save(Publication::New, &NEVER, &|_| {}).unwrap_err();
        assert!(denied.to_string().contains("not overwritten"));
        let error = save(confirmed, &cancelled, &|_| {
            cancelled.store(true, Ordering::Relaxed);
        })
        .unwrap_err();
        assert!(was_cancelled(&error));
        assert_eq!(std::fs::read(path).unwrap(), original);
        let backup_root = files.root.join("Editor Sources");
        assert!(!backup_root.exists());
        std::fs::write(&backup_root, b"not a directory").unwrap();
        assert!(save(confirmed, &NEVER, &|_| {}).is_err());
        assert_eq!(std::fs::read(path).unwrap(), original);
        std::fs::remove_file(&backup_root).unwrap();
        save(confirmed, &NEVER, &|_| {}).unwrap();
        assert!((Media::open(path).unwrap().duration - 1.).abs() < 0.04);
        let backup = std::fs::read_dir(&backup_root)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("Screen.mp4");
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        assert_eq!(std::fs::read(source.media.input_path()).unwrap(), original);
        // Reusing the old confirmation must never replace a newer revision.
        assert!(save(confirmed, &NEVER, &|_| {}).is_err());
        save(Publication::confirmed(path).unwrap(), &NEVER, &|_| {}).unwrap();
        assert_eq!(std::fs::read_dir(&backup_root).unwrap().count(), 2);
        drop(source);
        assert_eq!(std::fs::read(&backup).unwrap(), original);
    }

    #[test]
    fn save_as_can_restore_a_missing_source_and_will_not_overwrite_an_unrelated_file() {
        let files = crate::document::testing::Fixture::recorded_camera();
        let path = &files.video.0;
        let original = std::fs::read(path).unwrap();
        let media = Media::prepare(path, |_| true).unwrap();
        let project = Arc::new(Project::new(media.duration, Look::default()));
        let source = Arc::new(Source {
            media,
            telemetry: Telemetry::default(),
            directory: files.root.clone(),
        });
        let save = |mode| {
            run(
                &source,
                project.clone(),
                Settings::default(),
                path,
                mode,
                &NEVER,
                &|_| {},
            )
        };
        let confirmed = Publication::confirmed(path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(save(confirmed).is_err());
        assert!(!path.exists());
        assert!(save(Publication::New).is_err());
        let missing = Publication::confirmed(path).unwrap();
        std::fs::write(path, b"a new recording").unwrap();
        assert!(save(missing).is_err());
        assert!(save(Publication::confirmed(path).unwrap()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"a new recording");
        std::fs::remove_file(path).unwrap();
        save(Publication::confirmed(path).unwrap()).unwrap();
        let backup = std::fs::read_dir(files.root.join("Editor Sources"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("Screen.mp4");
        assert_eq!(std::fs::read(path).unwrap(), original);
        assert_eq!(std::fs::read(&backup).unwrap(), original);
    }

    #[test]
    fn failed_replacement_recovers_a_moved_backup_only_if_the_original_is_missing() {
        let original = Temp::new("recovery.mp4").unwrap();
        let backup = Temp::new("recovery-backup.mp4").unwrap();
        std::fs::write(&backup.0, b"old bytes").unwrap();
        std::fs::write(&original.0, b"unrelated file").unwrap();
        recover_missing(&original.0, &backup.0);
        assert_eq!(std::fs::read(&original.0).unwrap(), b"unrelated file");
        assert!(backup.0.exists());
        std::fs::remove_file(&original.0).unwrap();
        recover_missing(&original.0, &backup.0);
        assert_eq!(std::fs::read(&original.0).unwrap(), b"old bytes");
    }

    #[test]
    fn only_save_as_may_replace_a_destination_claimed_during_encoding() {
        let stage = Temp::new("claimed.partial").unwrap();
        let output = Temp::new("claimed.mp4").unwrap();
        std::fs::write(&stage.0, b"new").unwrap();
        std::fs::write(&output.0, b"existing").unwrap();
        assert!(publish(&stage.0, &output.0, false).is_err());
        assert_eq!(std::fs::read(&output.0).unwrap(), b"existing");
        publish(&stage.0, &output.0, true).unwrap();
        assert_eq!(std::fs::read(&output.0).unwrap(), b"new");
    }

    #[test]
    fn an_mp4_has_the_edits_and_matching_sound() {
        let mut f = fixture(4);
        // 0.5 s kept, one second cut, half a second frozen, then a second at double speed.
        let p = &mut f.project;
        p.trim_end = 3.5;
        p.cuts.push(Cut {
            start_time: 0.5,
            end_time: 1.5,
            ..Default::default()
        });
        p.freezes.push(Freeze {
            at_time: 2.0,
            hold_duration: 0.5,
            ..Default::default()
        });
        p.speeds.push(Speed {
            start_time: 2.5,
            end_time: 3.5,
            speed_factor: 2.0,
            ..Default::default()
        });
        let (_out, media) = f.export(Settings::default());
        assert!((media.duration - 2.5).abs() < 0.08, "{}", media.duration);
        assert_eq!((media.size(), media.audio_streams), ((160.0, 90.0), 1));
        for (output, input) in [
            (0, 0),
            (14, 14),
            (15, 45),
            (29, 59),
            (30, 60),
            (44, 60),
            (45, 60),
            (59, 74),
            (60, 75),
            (70, 95),
        ] {
            assert_eq!(
                number(&frame(&media, output)),
                input,
                "output frame {output}"
            );
        }
        let track = Arc::new(Track::load(&media, &NEVER).unwrap());
        let mixer = Mixer::new(
            track,
            TimeMap::new(&Project::new(media.duration, Look::default())),
        );
        let loud = |from: f64| {
            (0..RATE / 20)
                .map(|i| mixer.at(from + i as f64 / RATE as f64)[0].abs())
                .fold(0.0, f32::max)
        };
        // The recording's tone lasts from 1 s to 2 s, so its second half starts after the cut.
        assert!(
            loud(0.3) < 0.02 && loud(0.7) > 0.2 && loud(1.2) < 0.02,
            "{} {} {}",
            loud(0.3),
            loud(0.7),
            loud(1.2)
        );
    }

    #[test]
    fn a_muted_scaled_export_has_no_sound() {
        let mut f = fixture(2);
        f.project.muted = true;
        f.project.look.frame.enabled = true;
        f.project.look.frame.aspect = Aspect::Square;
        let settings = Settings {
            scale: 0.5,
            quality: Fidelity::Low,
            ..Settings::default()
        };
        let (_out, media) = f.export(settings);
        assert_eq!(media.audio_streams, 0);
        assert_eq!(
            output_size(&f.source, &f.project, 0.5),
            (media.width as u32, media.height as u32)
        );
        assert_eq!(media.width, media.height);
    }

    #[test]
    fn a_gif_plays_at_its_own_rate() {
        let mut f = fixture(2);
        f.project.trim_end = 1.0;
        let (out, media) = f.export(Settings {
            format: Format::Gif,
            gif_fps: 10,
            ..Settings::default()
        });
        assert_eq!(&std::fs::read(&out.0).unwrap()[..6], b"GIF89a");
        assert!((media.duration - 1.0).abs() < 0.11, "{}", media.duration);
        let numbers: Vec<_> = (0..10).map(|i| number(&frame(&media, i))).collect();
        assert_eq!(numbers, (0..10).map(|i| i * 3).collect::<Vec<_>>());
    }

    #[test]
    fn an_untouched_recording_is_copied_byte_for_byte() {
        let f = fixture(1);
        let (out, _) = f.export(Settings::default());
        assert_eq!(
            std::fs::read(&out.0).unwrap(),
            std::fs::read(&f.source.media.path).unwrap()
        );
    }

    #[test]
    fn cancelling_leaves_nothing_behind() {
        let mut f = fixture(4);
        f.project.muted = true;
        let folder =
            std::env::temp_dir().join(format!("winshot-studio-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let out = folder.join("cancelled.mp4");
        let job = Job::start(
            f.source.clone(),
            Arc::new(f.project.clone()),
            Settings::default(),
            out,
            Publication::New,
            || {},
        );
        while job.progress() <= 0.0 {
            std::thread::yield_now();
        }
        job.cancel();
        assert!(was_cancelled(&job.wait().unwrap_err()));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn mistakes_are_explained_and_the_recording_is_safe() {
        let mut f = fixture(1);
        let before = std::fs::read(&f.source.media.path).unwrap();
        let export = |project: &Project, to: &Path| {
            run(
                &f.source,
                Arc::new(project.clone()),
                Settings::default(),
                to,
                Publication::New,
                &NEVER,
                &|_| {},
            )
            .unwrap_err()
            .to_string()
        };
        assert!(export(&f.project, &f.source.media.path).contains("not overwritten"));
        assert_eq!(std::fs::read(&f.source.media.path).unwrap(), before);
        f.project.cuts.push(Cut {
            end_time: 10.0,
            ..Default::default()
        });
        let export = run(
            &f.source,
            Arc::new(f.project.clone()),
            Settings::default(),
            Path::new("x.mp4"),
            Publication::New,
            &NEVER,
            &|_| {},
        );
        assert!(export.unwrap_err().to_string().contains("nothing left"));
    }
}
