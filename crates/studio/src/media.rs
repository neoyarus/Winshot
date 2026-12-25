//! FFmpeg as a child process: probing, frames, sound and thumbnails.
//!
//! Commands are built from argument lists, never through a shell, and file names only ever
//! appear as whole `file:` arguments, so no name can be read as an option or a filter.

use crate::raster::Image;
use anyhow::{Context, Result, anyhow, bail};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Finds a tool in `WINSHOT_FFMPEG_DIR`, then beside the app, then on the PATH.
fn tool(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let app = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let places = [
        std::env::var_os("WINSHOT_FFMPEG_DIR").map(PathBuf::from),
        app.clone(),
        app.map(|p| p.join("ffmpeg")),
    ];
    places
        .into_iter()
        .flatten()
        .map(|directory| directory.join(&file))
        .find(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

fn command(name: &str) -> Command {
    let mut command = Command::new(tool(name));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub fn ffmpeg() -> Command {
    let mut command = command("ffmpeg");
    command.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error"]);
    command
}

pub(crate) fn probe(path: &Path) -> Result<serde_json::Value> {
    let output = command("ffprobe")
        .args([
            "-v",
            "error",
            "-of",
            "json",
            "-show_streams",
            "-show_format",
            "-i",
        ])
        .arg(file_arg(path))
        .stdout(Stdio::piped())
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => anyhow!(
                "FFmpeg was not found. Install FFmpeg and make sure ffprobe is on the PATH."
            ),
            _ => anyhow!("Could not start ffprobe: {e}"),
        })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        bail!(
            "This file is not a video FFmpeg can read. {}",
            message.trim().lines().last().unwrap_or("")
        );
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// A file as an FFmpeg argument. The protocol keeps a name like `concat:` from meaning anything.
pub fn file_arg(path: &Path) -> OsString {
    let mut arg = OsString::from("file:");
    arg.push(std::path::absolute(path).unwrap_or_else(|_| path.into()));
    arg
}

/// Videos from this height on are BT.709 when they carry no color tag.
const HD: f64 = 720.0;

/// Converts RGBA to the BT.709 video range every player expects.
pub const YUV_FILTER: &str =
    "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format=yuv420p";

/// A running tool. Dropping it ends the process.
pub struct Process {
    child: Child,
    errors: Arc<Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Process {
    pub fn spawn(mut command: Command) -> Result<Self> {
        let name = command.get_program().to_string_lossy().into_owned();
        let mut child = command.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                anyhow!("FFmpeg was not found. Install FFmpeg and make sure {name} is on the PATH.")
            }
            _ => anyhow!("Could not start {name}: {e}"),
        })?;
        let errors = Arc::new(Mutex::new(String::new()));
        let mut pipe = child.stderr.take().context("no error pipe")?;
        let sink = errors.clone();
        // The pipe must be drained, or a chatty process would block on it.
        let reader = std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(count @ 1..) = pipe.read(&mut buffer) {
                let mut text = sink.lock().unwrap();
                if text.len() < 16_384 {
                    text.push_str(&String::from_utf8_lossy(&buffer[..count]));
                }
            }
        });
        Ok(Self {
            child,
            errors,
            reader: Some(reader),
        })
    }

    pub fn stdin(&mut self) -> Result<std::process::ChildStdin> {
        self.child.stdin.take().context("no input pipe")
    }

    /// Waits for the process to end, or ends it when `cancel` is set.
    pub fn finish(mut self, cancel: &AtomicBool) -> Result<()> {
        let status = loop {
            if let Some(status) = self.child.try_wait()? {
                break status;
            }
            check(cancel)?;
            std::thread::sleep(Duration::from_millis(8));
        };
        if !status.success() {
            bail!("FFmpeg failed: {}", self.message());
        }
        Ok(())
    }

    /// The last thing the process complained about.
    fn message(&mut self) -> String {
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let errors = self.errors.lock().unwrap();
        errors
            .trim()
            .lines()
            .last()
            .unwrap_or("no details were given")
            .trim()
            .to_owned()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The error a cancelled job ends with.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Cancelled.into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate {
    pub num: u32,
    pub den: u32,
}

impl Rate {
    pub fn fps(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// The frame on screen at `time`.
    pub fn frame(self, time: f64) -> i64 {
        (time.max(0.0) * self.fps() + 1e-6) as i64
    }

    fn parse(text: &str) -> Option<Self> {
        let (num, den) = text.split_once('/')?;
        let rate = Self {
            num: num.parse().ok()?,
            den: den.parse().ok()?,
        };
        (rate.num > 0 && rate.den > 0).then_some(rate)
    }
}

impl std::fmt::Display for Rate {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

#[derive(Clone, Debug)]
pub struct Media {
    /// The original path still identifies the project, metadata and sidecars.
    pub path: PathBuf,
    snapshot: Option<Arc<Snapshot>>,
    /// The upright size in square pixels.
    pub width: f64,
    pub height: f64,
    pub duration: f64,
    pub rate: Rate,
    pub audio_streams: usize,
    pub bytes: u64,
    /// A source bitrate is useful for output budgeting only on H.264 with
    /// a reliable cadence, as in VideoExportEncodingPlan in Windows Studio.
    pub comparable_bitrate: Option<f64>,
    untagged_color: bool,
    /// Set for plain yuv420p, which a graphics card can convert to RGBA.
    pub yuv: Option<Matrix>,
    /// When the first frame is shown, in seconds. Unset for turned videos and for edit lists that
    /// leave something out, which Windows shows as they are stored.
    pub first_frame: Option<f64>,
    /// How many frames B-frames can move a frame by between decoding and showing it.
    reordered: f64,
}

/// How strongly V changes red, U and V change green, and U changes blue.
pub type Matrix = [f32; 4];

// Both are for the video range, as in swscale.
const BT709: Matrix = [1.7927, 0.2132, 0.5329, 2.1124];
const BT601: Matrix = [1.5960, 0.3918, 0.8130, 2.0172];

/// The editor may outlive its input file. Give every decoder, thumbnail
/// job and exporter a lease on the same private copy, just as WPF did. Drop
/// the Windows read lock before removing the file on the last release.
#[derive(Debug)]
struct Snapshot {
    _lease: std::fs::File,
    file: Temp,
    original: Mutex<FileStamp>,
}

/// Verify that the file chosen in Save As still refers to the same revision
/// when a potentially long encode finishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    length: u64,
    modified: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
}

impl FileStamp {
    fn from_metadata(meta: std::fs::Metadata) -> std::io::Result<Self> {
        Ok(Self {
            length: meta.len(),
            modified: meta.modified()?,
            created: meta.created().ok(),
        })
    }

    pub fn read(path: &Path) -> std::io::Result<Option<Self>> {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => Self::from_metadata(meta).map(Some),
            Ok(_) => Err(std::io::Error::other(
                "Choose a regular file, not a folder or link.",
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Keep a confirmed export stable across a clipboard or upload handoff.
    /// On Windows the handle denies replacement and writing until dropped.
    pub(crate) fn hold(self, path: &Path) -> std::io::Result<std::fs::File> {
        let file = open_stable(path)?;
        if Self::from_metadata(file.metadata()?)? != self || Self::read(path)? != Some(self) {
            return Err(std::io::Error::other("The saved file has changed."));
        }
        Ok(file)
    }
}

fn open_stable(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
        options.share_mode(FILE_SHARE_READ.0);
    }
    options.open(path)
}

impl Media {
    pub fn prepare(path: &Path, mut progress: impl FnMut(f32) -> bool) -> Result<Self> {
        let mut input =
            open_stable(path).with_context(|| format!("Could not open {}", path.display()))?;
        let original = FileStamp::from_metadata(input.metadata()?)?;
        let bytes = original.length;
        anyhow::ensure!(bytes > 0, "The source file is empty.");
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .filter(|ext| ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("video");
        let file = Temp::new(&format!("source.{ext}"))?;
        let mut output = std::fs::File::create_new(&file.0)?;
        let mut buffer = vec![0; 1024 * 1024];
        let mut copied = 0;
        loop {
            if !progress(copied as f32 / bytes as f32) {
                return Err(Cancelled.into());
            }
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count])?;
            copied += count as u64;
        }
        anyhow::ensure!(
            copied == bytes,
            "The recording changed while it was being opened."
        );
        output.sync_all()?;
        drop(output);
        drop(input);
        let lease = open_stable(&file.0)?;
        let mut media = Self::open(&file.0)?;
        media.path = path.into();
        media.snapshot = Some(Arc::new(Snapshot {
            _lease: lease,
            file,
            original: Mutex::new(original),
        }));
        Ok(media)
    }

    pub fn input_path(&self) -> &Path {
        self.snapshot
            .as_ref()
            .map_or(self.path.as_path(), |s| &s.file.0)
    }

    pub fn original_stamp(&self) -> Option<FileStamp> {
        Some(*self.snapshot.as_ref()?.original.lock().ok()?)
    }

    pub fn remember_replacement(&self) {
        if let Some(snapshot) = &self.snapshot
            && let Ok(Some(stamp)) = FileStamp::read(&self.path)
            && let Ok(mut current) = snapshot.original.lock()
        {
            *current = stamp;
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = std::fs::metadata(path)
            .with_context(|| format!("Could not open {}", path.display()))?
            .len();
        Self::from_probe(path, bytes, &probe(path)?)
    }

    fn from_probe(path: &Path, bytes: u64, json: &serde_json::Value) -> Result<Self> {
        let empty = vec![];
        let streams = json["streams"].as_array().unwrap_or(&empty);
        let of_type = |kind: &'static str| streams.iter().filter(move |s| s["codec_type"] == kind);
        let video = of_type("video")
            .find(|s| s["disposition"]["attached_pic"] != 1)
            .context("This file has no video in it.")?;
        let number = |v: &serde_json::Value| v.as_f64().or_else(|| v.as_str()?.parse().ok());
        let (mut width, mut height) = (
            number(&video["width"]).unwrap_or(0.0),
            number(&video["height"]).unwrap_or(0.0),
        );
        if let Some((w, h)) = video["sample_aspect_ratio"]
            .as_str()
            .and_then(|s| s.split_once(':'))
            && let (Ok(w), Ok(h)) = (w.parse::<f64>(), h.parse::<f64>())
            && w > 0.0
            && h > 0.0
        {
            width *= w / h;
        }
        let square = Some(width) == number(&video["width"]);
        let rotation = video["side_data_list"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|d| d["rotation"].as_f64());
        if rotation.is_some_and(|r| (r.abs() / 90.0).round() as i64 % 2 == 1) {
            (width, height) = (height, width);
        }
        if !(2.0..=32768.).contains(&width) || !(2.0..=32768.).contains(&height) {
            bail!("The size of this video could not be read.");
        }
        let duration = [&video["duration"], &json["format"]["duration"]]
            .into_iter()
            .find_map(number)
            .unwrap_or(0.0);
        if !(duration > 0.0 && duration.is_finite()) {
            bail!("The length of this video could not be read.");
        }
        let rate = |key: &str| video[key].as_str().and_then(Rate::parse);
        let (nominal, average) = (rate("r_frame_rate"), rate("avg_frame_rate"));
        let comparable_bitrate = number(&video["bit_rate"]).filter(|bits| {
            video["codec_name"] == "h264"
                && bits.is_finite()
                && *bits > 0.
                && nominal.zip(average).is_some_and(|(nominal, average)| {
                    (0.9..=1.1).contains(&(average.fps() / nominal.fps()))
                })
        });
        // The nominal rate of a variable frame rate file can be its time base, thousands of
        // frames a second, so fall back to the average.
        let rate = [nominal, average]
            .into_iter()
            .flatten()
            .find(|r| (1.0..=240.0).contains(&r.fps()))
            .unwrap_or(Rate { num: 30, den: 1 });
        let color = video["color_space"].as_str().filter(|c| *c != "unknown");
        let matrix = match color {
            Some("bt709") => Some(BT709),
            Some("smpte170m" | "bt470bg") => Some(BT601),
            Some(_) => None,
            None if height >= HD => Some(BT709),
            None => Some(BT601),
        };
        let stored = number(&video["nb_frames"])
            .zip(average)
            .map(|(n, rate)| n / rate.fps());
        let whole = stored.is_none_or(|stored| stored < duration + 0.1);
        let turned = video["side_data_list"]
            .as_array()
            .is_some_and(|list| list.iter().any(|d| d["side_data_type"] == "Display Matrix"));
        let start = |v: &serde_json::Value| number(&v["start_time"]).unwrap_or(0.0);
        let first_frame = start(video) - start(&json["format"]);
        let plain = video["pix_fmt"] == "yuv420p"
            && square
            && width % 2.0 == 0.0
            && height % 2.0 == 0.0
            && matches!(video["color_range"].as_str(), None | Some("unknown" | "tv"));
        Ok(Self {
            path: path.into(),
            snapshot: None,
            width: width.round(),
            height: height.round(),
            duration,
            rate,
            audio_streams: of_type("audio").count(),
            bytes,
            comparable_bitrate,
            untagged_color: color.is_none(),
            yuv: matrix.filter(|_| plain),
            first_frame: (whole && !turned).then_some(first_frame),
            reordered: number(&video["has_b_frames"]).unwrap_or(0.0),
        })
    }

    pub fn size(&self) -> (f64, f64) {
        (self.width, self.height)
    }

    /// The filters that turn decoded pictures into `w` by `h` RGBA. HD video without a color tag
    /// is BT.709, as players assume, where FFmpeg would guess BT.601.
    fn to_rgba(&self, w: usize, h: usize) -> String {
        let matrix = if self.untagged_color && self.height >= HD {
            ":in_color_matrix=bt709"
        } else {
            ""
        };
        format!(
            "scale={w}:{h}:flags=bicubic+accurate_rnd+full_chroma_int{matrix},setsar=1,format=rgba"
        )
    }

    /// An FFmpeg command that starts reading at the last key frame before `time`. Frames keep
    /// their times.
    fn read_from(&self, time: f64) -> Command {
        self.read(time, false)
    }
    fn read(&self, time: f64, key_frames: bool) -> Command {
        let mut command = ffmpeg();
        // Every thread can hold on to a full-size frame.
        if key_frames {
            command.args(["-threads", "2", "-filter_threads", "1"]);
            command.args(["-skip_frame", "nokey", "-noaccurate_seek"]);
        } else {
            command.args(["-threads", "4", "-filter_threads", "4"]);
            // An accurate seek would drop the frame on screen at `time` if it started earlier.
            command.args(["-copyts", "-start_at_zero", "-noaccurate_seek"]);
        }
        if time > 0.0 {
            command.args(["-ss", &format!("{time:.6}")]);
        }
        command
            .arg("-i")
            .arg(file_arg(self.input_path()))
            // Uppercase V excludes cover art, matching from_probe above.
            .args(["-map", "0:V:0", "-an", "-sn", "-dn"]);
        command
    }

    /// Small pictures spread evenly over the video, delivered as they are read.
    pub fn thumbnails(
        &self,
        count: usize,
        height: usize,
        cancel: &AtomicBool,
        sink: impl Fn(usize, Image) + Sync,
    ) -> Result<()> {
        let width =
            ((height as f64 * self.width / self.height).round() as usize).clamp(2, height * 6);
        let every = |step: f64| {
            let scale = self.to_rgba(width, height);
            format!("fps={:.6}:start_time=0,{scale}", 1.0 / step)
        };
        let read = |mut command: Command,
                    first: usize,
                    limit: usize,
                    sink: &dyn Fn(usize, Image)|
         -> Result<()> {
            command
                .args(["-frames:v", &limit.to_string()])
                .args(["-threads", "1", "-f", "rawvideo", "pipe:1"])
                .stdout(Stdio::piped());
            let mut process = Process::spawn(command)?;
            let mut pipe = process.child.stdout.take().context("no output pipe")?;
            for i in 0..limit {
                check(cancel)?;
                let mut image = Image::new(width, height);
                if pipe.read_exact(&mut image.px).is_err() {
                    break;
                }
                sink(first + i, image);
            }
            Ok(())
        };
        let step = self.duration / count as f64;
        // Reading a short video once is quicker than seeking in it for every picture.
        if self.duration <= 90.0 {
            // Decoding only key frames takes a few percent of the time. Winshot's own videos
            // have one every second. If there turn out to be too few, use every frame.
            let mut command = self.read(0.0, true);
            command.args(["-vf", &every(step)]);
            let images = std::sync::Mutex::new(Vec::with_capacity(count));
            read(command, 0, count, &|_, image| {
                images.lock().unwrap().push(image)
            })?;
            let mut images = images.into_inner().unwrap();
            let changes = images.windows(2).filter(|w| w[0].px != w[1].px).count();
            if !images.is_empty() && (changes + 1) * 2 >= count {
                // Nothing follows the last key frame, so it stands for the rest.
                images.resize_with(count, || Image::new(0, 0));
                for i in 1..count {
                    if images[i].px.is_empty() {
                        images[i] = images[i - 1].clone();
                    }
                }
                images
                    .into_iter()
                    .enumerate()
                    .for_each(|(i, image)| sink(i, image));
                return Ok(());
            }
            let mut command = self.read_from(0.0);
            command.args(["-vf", &every(step)]);
            return read(command, 0, count, &sink);
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= count {
                                return Ok(());
                            }
                            let mut command = self.read((i as f64 + 0.5) * step, true);
                            command.args(["-vf", &self.to_rgba(width, height)]);
                            read(command, i, 1, &sink)?;
                        }
                    })
                })
                .collect();
            workers.into_iter().try_for_each(|w| w.join().unwrap())
        })
    }

    /// Decode one export track, or mix all tracks for playback and the waveform.
    pub fn extract_audio(
        &self,
        to: &Path,
        track: Option<usize>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let mut command = ffmpeg();
        command.arg("-i").arg(file_arg(self.input_path()));
        // Pad each track separately, before mixing. For example a microphone
        // can first become active several seconds into a screen recording.
        let resample = "aresample=48000:async=1:first_pts=0";
        let mix = if let Some(i) = track {
            format!("[0:a:{i}]{resample}[a]")
        } else {
            let filters: String = (0..self.audio_streams)
                .map(|i| format!("[0:a:{i}]{resample}[p{i}];"))
                .collect();
            let inputs: String = (0..self.audio_streams).map(|i| format!("[p{i}]")).collect();
            format!(
                "{filters}{inputs}amix=inputs={}:normalize=0[a]",
                self.audio_streams
            )
        };
        command
            .args([
                "-filter_complex",
                &mix,
                "-map",
                "[a]",
                "-ac",
                "2",
                "-f",
                "s16le",
                "-y",
            ])
            .arg(file_arg(to));
        Process::spawn(command)?.finish(cancel)
    }
}

/// Reads frames in order from one start position.
struct Stream {
    next: i64,
    frames: Receiver<Image>,
    process: Process,
}

impl Stream {
    fn open(media: &Media, first: i64, w: usize, h: usize, planes: bool) -> Result<Self> {
        let (scale, bytes) = if planes {
            // Passes frames on untouched, unless the file changes size or format halfway.
            (format!("scale={w}:{h},format=yuv420p"), w * h * 3 / 2)
        } else {
            (media.to_rgba(w, h), w * h * 4)
        };
        // Fragmented files are searched by the time of decoding. The quarter frame finds a key
        // frame at this very moment even if its time was rounded up.
        let near = first as f64 + 0.25 - media.reordered;
        let mut command = media.read_from(near / media.rate.fps());
        let start = first as f64 / media.rate.fps();
        if planes {
            // By default eight more frames would wait in FFmpeg, 100 MB of them in 4K.
            command.args(["-thread_queue_size", "1"]);
        }
        command
            .args([
                "-vf",
                // The last frame passes even if it is shown for less than half a frame.
                &format!(
                    "fps={}:start_time={start:.6}:eof_action=pass,{scale}",
                    media.rate
                ),
                "-fps_mode",
                "passthrough",
                "-threads",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped());
        let mut process = Process::spawn(command)?;
        let mut pipe = process.child.stdout.take().context("no output pipe")?;
        let (sender, frames) = sync_channel(3);
        // Reading ahead lets FFmpeg decode while the previous frame is drawn. The thread ends
        // when the process does, or when nobody wants its frames.
        std::thread::spawn(move || {
            loop {
                let px = vec![0; bytes];
                let mut image = Image { w, h, px };
                if pipe.read_exact(&mut image.px).is_err() || sender.send(image).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            next: first,
            frames,
            process,
        })
    }

    fn read(&mut self) -> Option<Image> {
        let image = self.frames.recv().ok()?;
        self.next += 1;
        Some(image)
    }
}

/// Random access to a video's frames. Reading forward is fast; anything else starts a new decoder.
pub struct Frames {
    w: usize,
    h: usize,
    /// Set when the images hold yuv420p planes instead of RGBA.
    pub yuv: Option<Matrix>,
    stream: Option<Stream>,
    standby: Option<Stream>,
    // Reap both child processes before the last snapshot lease is dropped.
    media: Media,
    cache: VecDeque<(i64, Arc<Image>)>,
    capacity: usize,
    /// The index after the last frame, once a decoder has reached it.
    end: Option<i64>,
}

impl Frames {
    /// `budget` is the memory, in bytes, to spend on recent frames.
    pub fn new(media: Media, w: usize, h: usize, budget: usize) -> Self {
        let capacity = (budget / (w * h * 4)).max(1);
        Self {
            media,
            w,
            h,
            yuv: None,
            stream: None,
            standby: None,
            cache: VecDeque::new(),
            capacity,
            end: None,
        }
    }

    /// Delivers the planes of a plain yuv420p file as they are.
    pub fn planes(media: Media, budget: usize) -> Option<Self> {
        let yuv = Some(media.yuv?);
        let (w, h) = (media.width as usize, media.height as usize);
        let capacity = (budget / (w * h * 3 / 2)).max(1);
        Some(Self {
            yuv,
            capacity,
            ..Self::new(media, w, h, budget)
        })
    }

    fn open(&self, first: i64) -> Result<Stream> {
        Stream::open(&self.media, first, self.w, self.h, self.yuv.is_some())
    }

    fn cached(&self, index: i64) -> Option<Arc<Image>> {
        self.cache
            .iter()
            .rev()
            .find(|(i, _)| *i == index)
            .map(|(_, image)| image.clone())
    }

    fn remember(&mut self, index: i64, image: Image) -> Arc<Image> {
        let image = Arc::new(image);
        while self.cache.len() >= self.capacity {
            self.cache.pop_front();
        }
        self.cache.push_back((index, image.clone()));
        image
    }

    /// Starts decoding at a time that will be needed soon.
    pub fn prepare(&mut self, time: f64) {
        let index = self.media.rate.frame(time);
        if self.standby.as_ref().is_none_or(|s| s.next != index) && self.cached(index).is_none() {
            self.standby = self.open(index).ok();
        }
    }

    /// After a jump ahead, starting over is quicker than reading more than a few frames.
    pub fn seek(&mut self, time: f64) {
        let (index, rate) = (self.media.rate.frame(time), self.media.rate.fps());
        self.stream
            .take_if(|stream| (index - stream.next) as f64 > rate * 0.4);
    }

    /// The frame shown at `time`. Past the end, the last frame stays.
    pub fn at(&mut self, time: f64) -> Result<Arc<Image>> {
        let wanted = self.media.rate.frame(time);
        // Usually one pass. The end is only found by reaching it, and a seek past it reads
        // nothing, so step back until a decoder delivers a frame.
        for back in [0.0, 0.5, 2.0, 10.0, f64::INFINITY] {
            let index = self.end.map_or(wanted, |end| wanted.min(end - 1)).max(0);
            if let Some(image) = self.cached(index) {
                return Ok(image);
            }
            let from = (index as f64 - back * self.media.rate.fps()).max(0.0) as i64;
            if let Some(image) = self.read(index, from)? {
                return Ok(image);
            }
        }
        bail!("This video could not be decoded.")
    }

    /// Reads up to `index`, starting at `from` if the open decoder cannot get there soon.
    /// Returns nothing when the video ends first.
    fn read(&mut self, index: i64, from: i64) -> Result<Option<Arc<Image>>> {
        let ahead = (self.media.rate.fps() * 1.5) as i64;
        let near = |s: &Stream| s.next <= index && index - s.next <= ahead;
        if self
            .standby
            .as_ref()
            .is_some_and(|s| s.next <= index && index - s.next <= 2)
        {
            self.stream = self.standby.take();
        } else if !self.stream.as_ref().is_some_and(near) {
            // Stepping backwards reads a few frames early, so the next steps are in the cache.
            let backwards = self
                .stream
                .as_ref()
                .is_some_and(|s| index < s.next && s.next - index <= ahead);
            let early = if backwards {
                (self.capacity as i64 - 1).clamp(0, 8)
            } else {
                0
            };
            self.stream = None;
            self.stream = Some(self.open((from - early).max(0))?);
        }
        let mut last = None;
        while let Some(stream) = &mut self.stream {
            let at = stream.next;
            match stream.read() {
                Some(image) => {
                    let image = self.remember(at, image);
                    if at >= index {
                        return Ok(Some(image));
                    }
                    last = Some((at, image));
                }
                None => {
                    let mut stream = self.stream.take().unwrap();
                    let _ = stream.process.child.wait();
                    if last.is_none() && at == 0 {
                        bail!(
                            "This video could not be decoded: {}",
                            stream.process.message()
                        );
                    }
                }
            }
        }
        if let Some((at, _)) = &last {
            self.end = Some(at + 1);
        }
        Ok(last.map(|(_, image)| image))
    }
}

/// A file that goes away with its owner.
#[derive(Debug)]
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(name: &str) -> Result<Self> {
        let directory = std::env::temp_dir().join("Winshot");
        std::fs::create_dir_all(&directory)?;
        Ok(Self(directory.join(format!(
            "studio-{}-{name}",
            uuid::Uuid::new_v4().simple()
        ))))
    }
}

/// Removes files left behind when an earlier Studio was ended before it could clean up.
pub fn sweep_temp(directory: &Path) {
    let day = Duration::from_secs(24 * 3600);
    let entries = std::fs::read_dir(directory);
    for entry in entries.into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with("studio-");
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().unwrap_or_default());
        if ours && age.is_ok_and(|age| age > day) {
            if entry
                .file_name()
                .to_string_lossy()
                .strip_prefix("studio-export-")
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
                && entry.file_type().is_ok_and(|t| t.is_dir())
            {
                // One temporary clipboard file per uniquely named directory.
                // Never follow links or recursively remove other data.
                for file in std::fs::read_dir(entry.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if file.file_type().is_ok_and(|t| t.is_file())
                        && file
                            .path()
                            .extension()
                            .is_some_and(|e| e == "mp4" || e == "gif")
                    {
                        let _ = std::fs::remove_file(file.path());
                    }
                }
                let _ = std::fs::remove_dir(entry.path());
                continue;
            }
            // A file another Studio still uses cannot be deleted, which is just as well.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[test]
fn startup_sweep_removes_abandoned_copies_and_keeps_new_and_unrelated_files() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("studio-source-old.mp4");
    let new = dir.path().join("studio-source-recent.mp4");
    let unrelated = dir.path().join("source.mp4");
    for path in [&old, &new, &unrelated] {
        std::fs::write(path, b"synthetic").unwrap();
    }
    for path in [&old, &unrelated] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(48 * 3600))
            .unwrap();
    }
    sweep_temp(dir.path());
    assert!(!old.exists());
    assert!(new.is_file() && unrelated.is_file());
}

impl Drop for Temp {
    fn drop(&mut self) {
        // A process that was just ended can hold its file for a moment longer.
        for _ in 0..40 {
            match std::fs::remove_file(&self.0) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                _ => break,
            }
        }
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::io::Write;

    pub static NEVER: AtomicBool = AtomicBool::new(false);

    /// A 160x90, 30 fps video whose two halves spell its frame number in shades of grey, with a tone from 1 s to 2 s.
    pub fn video(seconds: usize) -> Temp {
        let (w, h, frames) = (160, 90, seconds * 30);
        let sound = Temp::new("tone.wav").unwrap();
        let samples: Vec<i16> = (0..seconds * 48_000)
            .map(|i| {
                if (48_000..96_000).contains(&i) {
                    ((i as f64 * 0.0576).sin() * 12_000.0) as i16
                } else {
                    0
                }
            })
            .collect();
        crate::audio::write_wav(&sound.0, samples.len(), 1, |sink| {
            sink.write_all(
                &samples
                    .iter()
                    .flat_map(|s| s.to_le_bytes())
                    .collect::<Vec<_>>(),
            )?;
            Ok(())
        })
        .unwrap();
        let out = Temp::new("input.mp4").unwrap();
        let mut command = ffmpeg();
        command
            .args([
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
                &format!("{w}x{h}"),
                "-r",
                "30",
                "-i",
                "pipe:0",
                "-i",
            ])
            .arg(file_arg(&sound.0))
            .args(["-vf", YUV_FILTER, "-c:v", "libx264", "-preset", "ultrafast"])
            .args(["-qp", "4", "-g", "30", "-c:a", "aac", "-y"])
            .arg(file_arg(&out.0))
            .stdin(Stdio::piped());
        let mut process = Process::spawn(command).unwrap();
        let mut pipe = process.stdin().unwrap();
        for i in 0..frames {
            let half = |digit: usize| {
                [[20 + digit as u8 * 12; 3].as_slice(), &[255]]
                    .concat()
                    .repeat(w / 2)
            };
            pipe.write_all(&[half(i % 16), half(i / 16)].concat().repeat(h))
                .unwrap();
        }
        drop(pipe);
        process.finish(&NEVER).unwrap();
        out
    }

    /// Encodes four seconds of that video again, with other frames or at another size.
    pub fn encode(filter: &str, options: &str) -> Temp {
        let input = video(4);
        let file = Temp::new("encoded.mp4").unwrap();
        let mut command = ffmpeg();
        command
            .arg("-i")
            .arg(file_arg(&input.0))
            .args(["-vf", filter, "-c:v", "libx264", "-preset", "veryfast"])
            .args(options.split(' '))
            .arg(file_arg(&file.0));
        Process::spawn(command).unwrap().finish(&NEVER).unwrap();
        file
    }

    /// The frame number a picture spells.
    pub fn number(image: &Image) -> i64 {
        let digit = |x: usize| {
            let value = image.px[(image.h / 2 * image.w + x) * 4] as f64;
            ((value - 20.0) / 12.0).round() as i64
        };
        digit(image.w / 4) + digit(image.w * 3 / 4) * 16
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn frames_are_exact_in_any_order() {
        let file = video(4);
        let media = Media::open(&file.0).unwrap();
        assert_eq!(
            (media.width, media.height, media.audio_streams),
            (160.0, 90.0, 1)
        );
        assert_eq!(media.rate.fps(), 30.0);
        assert!((media.duration - 4.0).abs() < 0.06);
        let mut frames = Frames::new(media, 160, 90, 160 * 90 * 4 * 6);
        for index in [0, 1, 2, 60, 59, 58, 31, 95, 99, 3] {
            let image = frames.at(index as f64 / 30.0).unwrap();
            assert_eq!(number(&image), index, "frame {index}");
        }
        frames.prepare(2.0);
        assert_eq!(number(&frames.at(2.0).unwrap()), 60);
        for time in [3.99, 4.0, 60.0] {
            assert_eq!(
                number(&frames.at(time).unwrap()),
                119,
                "the last frame stays"
            );
        }
    }

    #[test]
    fn scaled_seeks_match_a_sequential_decode_with_b_frames() {
        let file = Temp::new("b-frames.mp4").unwrap();
        let mut encode = ffmpeg();
        encode
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=128x72:rate=30:duration=2",
                "-c:v",
                "libx264",
                "-g",
                "30",
                "-bf",
                "3",
                "-y",
            ])
            .arg(file_arg(&file.0));
        Process::spawn(encode).unwrap().finish(&NEVER).unwrap();

        let media = Media::open(&file.0).unwrap();
        let filter = format!("fps={}:start_time=0,{}", media.rate, media.to_rgba(64, 36));
        let decoded = ffmpeg()
            .arg("-i")
            .arg(file_arg(&file.0))
            .args(["-vf", &filter, "-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert!(decoded.status.success());
        let bytes = 64 * 36 * 4;
        assert_eq!(decoded.stdout.len(), 60 * bytes);
        let mut frames = Frames::new(media, 64, 36, bytes);
        for index in [44, 0, 12, 59, 30] {
            let image = frames.at(index as f64 / 30.0).unwrap();
            assert_eq!(image.px, decoded.stdout[index * bytes..][..bytes]);
        }
    }

    #[test]
    fn a_seek_shows_what_is_on_screen_at_that_moment() {
        // The filter, the options and a frame with the number it spells. The start of the sound
        // moves the frames of the last two.
        let cases = [
            // One frame a second from 1 s on.
            (
                "select='lt(t,1)+not(mod(n,30))'",
                "-fps_mode vfr -bf 0 -g 30 -an",
                (75, 60),
            ),
            // Every frame but the first is late.
            (
                "setpts='(N+0.28*gt(N,0))/30/TB'",
                "-fps_mode passthrough -enc_time_base 1:90000 -bf 0 -g 30 -an",
                (75, 75),
            ),
            // FFmpeg searches these fragments by the time of decoding.
            (
                "null",
                "-bf 3 -g 50 -c:a copy -movflags +frag_keyframe+empty_moov",
                (75, 73),
            ),
            (
                "null",
                "-bf 3 -g 50 -c:a copy -output_ts_offset 1.5 -f matroska",
                (75, 74),
            ),
        ];
        for (filter, options, (index, spelled)) in cases {
            let file = encode(filter, options);
            let media = Media::open(&file.0).unwrap();
            let open = || Frames::new(media.clone(), 160, 90, 1);
            let read = |frames: &mut Frames, i: i64| {
                number(&frames.at((i as f64 + 0.1) / media.rate.fps()).unwrap())
            };
            let count = (media.duration * media.rate.fps()).round() as i64;
            let mut frames = open();
            let expected: Vec<_> = (0..count).map(|i| read(&mut frames, i)).collect();
            assert_eq!(expected[index], spelled, "{filter} {options}");
            for i in [0, 1, 29, 30, 48, 49, 50, 51, 52, 75, 89, 90, count - 1] {
                let mut frames = open();
                for i in i..count.min(i + 3) {
                    let expected = expected[i as usize];
                    assert_eq!(read(&mut frames, i), expected, "{filter} {options}: {i}");
                }
            }
        }
    }

    #[test]
    fn thumbnails_cover_the_whole_video() {
        let file = video(3);
        let media = Media::open(&file.0).unwrap();
        let seen = Mutex::new(vec![]);
        media
            .thumbnails(6, 18, &NEVER, |i, image| {
                seen.lock().unwrap().push((i, image.w, number(&image)))
            })
            .unwrap();
        let seen = seen.into_inner().unwrap();
        assert_eq!(
            seen.iter().map(|s| s.0).collect::<Vec<_>>(),
            (0..6).collect::<Vec<_>>()
        );
        assert_eq!(seen[0].1, 32);
        assert!(seen[1].2 >= 10 && seen[1].2 <= 25, "{seen:?}");
    }

    #[test]
    fn files_that_are_not_videos_explain_themselves() {
        let file = Temp::new("-i;calc.mp4").unwrap();
        std::fs::write(&file.0, b"not a video").unwrap();
        assert!(
            Media::open(&file.0)
                .unwrap_err()
                .to_string()
                .contains("not a video")
        );
        assert!(Media::open(Path::new("no such file.mp4")).is_err());
    }

    #[test]
    fn snapshots_keep_the_original_frames_until_the_last_reader_closes() {
        let input = video(1);
        let mut progress = vec![];
        let media = Media::prepare(&input.0, |value| {
            progress.push(value);
            true
        })
        .unwrap();
        assert_eq!(progress.first(), Some(&0.));
        assert_eq!(progress.last(), Some(&1.));
        let snapshot = media.input_path().to_owned();
        assert_ne!(snapshot, input.0);
        assert_eq!(media.path, input.0);
        std::fs::write(&input.0, b"replacement input").unwrap();
        let mut frames = Frames::new(media.clone(), 160, 90, 1);
        drop(media);
        assert_eq!(number(&frames.at(0.4).unwrap()), 12);
        assert!(snapshot.exists());
        drop(frames);
        assert!(!snapshot.exists());
        assert_eq!(std::fs::read(&input.0).unwrap(), b"replacement input");
        assert!(
            Media::prepare(&input.0, |_| false)
                .unwrap_err()
                .is::<Cancelled>()
        );
    }

    #[test]
    fn output_budget_requires_a_stable_h264_stream_and_ignores_cover_art() {
        let mut json = serde_json::json!({
            "streams": [
                {"codec_type":"video","disposition":{"attached_pic":1},"width":128,"height":128},
                {"codec_type":"video","codec_name":"h264","width":1920,"height":1080,
                 "duration":"3","r_frame_rate":"240/1","avg_frame_rate":"240/1","bit_rate":"250000"}
            ]
        });
        let read =
            |value: &serde_json::Value| Media::from_probe(Path::new("a.mp4"), 1, value).unwrap();
        let media = read(&json);
        assert_eq!(media.size(), (1920., 1080.));
        assert_eq!(media.rate.fps(), 240.);
        assert_eq!(media.comparable_bitrate, Some(250_000.));
        json["streams"][1]["avg_frame_rate"] = "2/1".into();
        assert_eq!(read(&json).comparable_bitrate, None);
        json["streams"][1]["avg_frame_rate"] = "240/1".into();
        json["streams"][1]["codec_name"] = "hevc".into();
        assert_eq!(read(&json).comparable_bitrate, None);
    }

    #[test]
    fn only_plain_yuv420p_skips_the_conversion() {
        let matrix = |changes: &[(&str, &str)]| {
            let mut video = serde_json::json!({
                "codec_type": "video", "width": 1280, "height": 720, "duration": "3",
                "pix_fmt": "yuv420p", "color_space": "bt709", "color_range": "tv"
            });
            for (key, value) in changes {
                video[*key] = (*value).into();
            }
            let json = serde_json::json!({ "streams": [video] });
            Media::from_probe(Path::new("a.mp4"), 1, &json).unwrap().yuv
        };
        assert_eq!(matrix(&[]), Some(BT709));
        assert_eq!(matrix(&[("sample_aspect_ratio", "1:1")]), Some(BT709));
        assert_eq!(matrix(&[("color_space", "smpte170m")]), Some(BT601));
        assert_eq!(matrix(&[("color_space", "unknown")]), Some(BT709));
        assert_eq!(
            matrix(&[("color_space", "unknown"), ("height", "480")]),
            Some(BT601)
        );
        for change in [
            ("pix_fmt", "yuv420p10le"),
            ("pix_fmt", "yuv444p"),
            ("pix_fmt", "yuvj420p"),
            ("color_range", "pc"),
            ("color_space", "bt2020nc"),
            ("sample_aspect_ratio", "4:3"),
            ("width", "1279"),
        ] {
            assert_eq!(matrix(&[change]), None, "{change:?}");
        }
    }

    #[test]
    fn phone_videos_and_variable_rates_are_understood() {
        let json = serde_json::json!({
            "streams": [
                { "codec_type": "video", "width": 1920, "height": 1080, "duration": "5.5", "r_frame_rate": "90000/1",
                  "avg_frame_rate": "2997/100", "side_data_list": [{ "rotation": -90 }] },
                { "codec_type": "audio" }, { "codec_type": "audio" }
            ],
            "format": { "duration": "6" }
        });
        let media = Media::from_probe(Path::new("a.mp4"), 1, &json).unwrap();
        assert_eq!(media.size(), (1080.0, 1920.0));
        assert_eq!(
            (media.rate, media.duration, media.audio_streams),
            (
                Rate {
                    num: 2997,
                    den: 100
                },
                5.5,
                2
            )
        );
    }
}
