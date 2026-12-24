//! Renders the edited video to an MP4 or GIF file on its own thread.

use crate::audio::{Mixer, Track};
use crate::media::{Cancelled, Process, Rate, Temp, YUV_FILTER, check, ffmpeg, file_arg};
use crate::model::Project;
use crate::raster::Image;
use crate::render::{Options, layout};
use crate::source::{Quality, Renderer, Source};
use crate::timing::TimeMap;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, LazyLock};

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
    result: Receiver<Result<PathBuf>>,
}

impl Job {
    pub fn start(
        source: Arc<Source>,
        project: Arc<Project>,
        settings: Settings,
        to: PathBuf,
        repaint: impl Fn() + Send + 'static,
    ) -> Self {
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, result) = sync_channel(1);
        let (shared, stop) = (progress.clone(), cancel.clone());
        std::thread::Builder::new()
            .name("studio export".into())
            .spawn(move || {
                let report = |value: f64| {
                    let step = (value.clamp(0.0, 1.0) * 1000.0) as u32;
                    if shared.swap(step, Ordering::Relaxed) != step {
                        repaint();
                    }
                };
                let work = std::panic::AssertUnwindSafe(|| {
                    run(&source, project, settings, &to, &stop, &report)
                });
                let outcome = std::panic::catch_unwind(work)
                    .unwrap_or_else(|_| Err(anyhow!("The export stopped unexpectedly.")));
                let _ = sender.send(outcome.map(|()| to));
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

    pub fn finished(&self) -> Option<Result<PathBuf>> {
        self.result.try_recv().ok()
    }

    #[cfg(test)]
    pub fn wait(self) -> Result<PathBuf> {
        self.result.recv().unwrap()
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
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    let same = |a: &Path, b: &Path| {
        std::fs::canonicalize(a)
            .ok()
            .is_some_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
    };
    if same(to, &source.media.path) {
        bail!("Choose another name. The recording itself is not overwritten.");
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
        std::fs::copy(&source.media.path, &partial.0).context("Could not save the video")?;
    } else {
        let mut renderer = Renderer::new(
            source.clone(),
            project.clone(),
            Options::export(settings.scale),
            Quality::Export,
        );
        match settings.format {
            Format::Mp4 => mp4(
                source,
                &project,
                &map,
                settings,
                &mut renderer,
                &partial.0,
                cancel,
                progress,
            )?,
            Format::Gif => gif(&map, settings, &mut renderer, &partial.0, cancel, progress)?,
        }
    }
    check(cancel)?;
    std::fs::rename(&partial.0, to).with_context(|| format!("Could not save {}", to.display()))?;
    progress(1.0);
    Ok(())
}

/// The software encoders this FFmpeg has. Hardware encoders are avoided: a faulty driver takes
/// the whole export down, and x264 is fast enough.
static ENCODER: LazyLock<&'static str> = LazyLock::new(|| {
    let output = ffmpeg().arg("-encoders").stdout(Stdio::piped()).output();
    let list = output
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if list.contains(" libx264 ") {
        "libx264"
    } else {
        "h264_mf"
    }
});

fn encoder_args(quality: Fidelity, (w, h): (f64, f64), fps: f64) -> Vec<String> {
    let args: &[&str] = match (*ENCODER, quality) {
        ("libx264", Fidelity::High) => &["-preset", "fast", "-crf", "17"],
        ("libx264", Fidelity::Medium) => &["-preset", "fast", "-crf", "23"],
        ("libx264", Fidelity::Low) => &["-preset", "fast", "-crf", "29"],
        _ => {
            let bits = match quality {
                Fidelity::High => 0.40,
                Fidelity::Medium => 0.22,
                Fidelity::Low => 0.12,
            };
            let rate = (w * h * fps * bits).clamp(1e6, 8e7) as u64;
            return [
                "-c:v",
                "h264_mf",
                "-hw_encoding",
                "0",
                "-b:v",
                &rate.to_string(),
            ]
            .map(String::from)
            .to_vec();
        }
    };
    ["-c:v", "libx264"]
        .iter()
        .chain(args)
        .map(|s| s.to_string())
        .collect()
}

/// Draws frames and feeds them to an encoder on another thread, so both work at once.
fn feed(
    mut encoder: Process,
    frames: impl Iterator<Item = Result<Image>>,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut pipe = encoder.stdin()?;
    let (sender, images) = sync_channel::<Image>(3);
    let writer =
        std::thread::spawn(move || images.iter().all(|image| pipe.write_all(&image.px).is_ok()));
    let mut drawn = Ok(());
    for frame in frames {
        match check(cancel).and(frame) {
            // The encoder has stopped. Its own message, read below, says why.
            Ok(image) => {
                if sender.send(image).is_err() {
                    break;
                }
            }
            Err(error) => {
                drawn = Err(error);
                break;
            }
        }
    }
    drop(sender);
    if drawn.is_err() {
        // Ending the encoder first unblocks the writer.
        drop(encoder);
        let _ = writer.join();
        return drawn;
    }
    let _ = writer.join();
    encoder.finish(cancel)
}

fn raw_input(width: f64, height: f64, rate: Rate) -> [String; 10] {
    [
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{width}x{height}"),
        "-r",
        &rate.to_string(),
        "-i",
        "pipe:0",
    ]
    .map(String::from)
}

#[allow(clippy::too_many_arguments)]
fn mp4(
    source: &Source,
    project: &Project,
    map: &TimeMap,
    settings: Settings,
    renderer: &mut Renderer,
    to: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(f64),
) -> Result<()> {
    let sound = if source.media.audio_streams > 0 && !project.muted {
        let file = Temp::new("mix.wav")?;
        let track = Track::load(&source.media, cancel)?;
        Mixer::new(Arc::new(track), map.clone()).write(&file.0, cancel)?;
        Some(file)
    } else {
        None
    };
    let rate = source.media.rate;
    let size = (renderer.scene.layout.width, renderer.scene.layout.height);
    let mut command = ffmpeg();
    command.args(raw_input(size.0, size.1, rate));
    if let Some(sound) = &sound {
        command
            .arg("-i")
            .arg(file_arg(&sound.0))
            .args(["-map", "1:a", "-c:a", "aac", "-b:a", "192k"]);
    }
    command
        .args(["-map", "0:v", "-vf", YUV_FILTER])
        .args(encoder_args(settings.quality, size, rate.fps()))
        .args([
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
    let count = ((map.duration() * rate.fps()).round() as usize).max(1);
    let frames = (0..count).map(|i| {
        progress(i as f64 / count as f64 * 0.99);
        renderer.render(map.source(i as f64 / rate.fps()))
    });
    feed(Process::spawn(command)?, frames, cancel)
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
    let count = ((map.duration() * rate.fps()).round() as usize).max(1);

    // One palette for the whole GIF, from a sample of its frames. Reading every frame first
    // would hold them all in memory.
    let palette = Temp::new("palette.png")?;
    let samples = count.min(40);
    let mut command = ffmpeg();
    command
        .args(raw_input(size.0, size.1, rate))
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
    let frames = (0..samples).map(|i| {
        progress(i as f64 / samples as f64 * 0.2);
        renderer.render(map.source((i * count / samples) as f64 / rate.fps()))
    });
    feed(Process::spawn(command)?, frames, cancel)?;

    let mut command = ffmpeg();
    command
        .args(raw_input(size.0, size.1, rate))
        .args(["-f", "image2", "-pattern_type", "none", "-i"])
        .arg(file_arg(&palette.0))
        .args([
            "-lavfi",
            "[0:v][1:v]paletteuse=dither=sierra2_4a:diff_mode=rectangle",
        ])
        .args(["-loop", "0", "-f", "gif", "-y"])
        .arg(file_arg(to))
        .stdin(Stdio::piped());
    let frames = (0..count).map(|i| {
        progress(0.2 + i as f64 / count as f64 * 0.79);
        renderer.render(map.source(i as f64 / rate.fps()))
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
    use crate::telemetry::Telemetry;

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
            &NEVER,
            &|_| {},
        );
        assert!(export.unwrap_err().to_string().contains("nothing left"));
    }
}
