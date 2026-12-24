//! Pointer and keyboard data recorded beside the video, in `<video>.winshot.json`.

mod mstl;
mod placement;
mod shapes;

use crate::model::{Point, Project, Rect};
pub(crate) use mstl::{session_directory, session_take};
pub(crate) use placement::CameraTrack;
use serde::Deserialize;
pub(crate) use shapes::CursorImages;
pub(crate) use shapes::Sprite;
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;

/// Whether the session manifest names this file as its original recording.
pub fn is_recording_take(video: &Path) -> bool {
    session_take(video).as_deref() == Some(video)
}

#[derive(Deserialize)]
#[serde(default)]
struct Sample {
    ms: f64,
    x: f64,
    y: f64,
    click: bool,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            ms: f64::NAN,
            x: f64::NAN,
            y: f64::NAN,
            click: false,
        }
    }
}

#[derive(Deserialize)]
struct RawKey {
    ms: f64,
    label: String,
}

/// The recorder's sidecar. Only `cursor` and `keys` are certain to be there.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct File<'a> {
    cursor: Vec<Sample>,
    keys: Vec<RawKey>,
    /// The recorded region in pixels, when it differs from the video's own size.
    width: Option<f64>,
    height: Option<f64>,
    /// What is already part of the picture, so Studio must not draw it again.
    #[serde(alias = "cursor_in_video")]
    cursor_in_video: bool,
    #[serde(alias = "clicks_in_video")]
    clicks_in_video: bool,
    #[serde(alias = "shortcuts_in_video")]
    shortcuts_in_video: bool,
    /// The recorded display's scale, such as 1.5 for 150%. Sizes the drawn pointer.
    #[serde(alias = "scale", alias = "display_scale")]
    display_scale: Option<f64>,
    #[serde(borrow, alias = "cursor_shapes")]
    cursor_shapes: Option<&'a serde_json::value::RawValue>,
    camera: Option<Camera>,
    #[serde(alias = "camera_frame")]
    camera_frame: Option<Frame>,
    #[serde(alias = "camera_shape")]
    camera_shape: Option<String>,
    /// Decode the optional track separately. A malformed placement must
    /// leave the rest of the recording (including a static frame) usable.
    #[serde(borrow, alias = "camera_placement")]
    camera_placement: Option<&'a serde_json::value::RawValue>,
}

/// The recorder stores a file name plus sibling frame and shape properties.
/// Studio also accepts the original object containing all three properties.
#[derive(Deserialize)]
#[serde(untagged)]
enum Camera {
    Name(String),
    Details(CameraFile),
    Invalid(serde::de::IgnoredAny),
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CameraFile {
    file: String,
    frame: Option<Frame>,
    shape: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Frame {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// A camera recorded to its own file, on the same timeline as the video.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraClip {
    pub path: PathBuf,
    /// Where the bubble was, relative to the video.
    pub frame: Option<Rect>,
    pub rounded: bool,
    /// Movement in the original clip. A fixed frame alone is sufficient
    /// for recordings made before live placement was available.
    pub(crate) placement: Option<CameraTrack>,
}

/// Check Windows file names even when parsing on another operating system.
/// Reject device names, alternate streams and either kind of path separator.
pub(crate) fn valid_file_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub time: f64,
    pub at: Point,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub time: f64,
    pub label: String,
}

/// Telemetry in seconds and 0..1 coordinates of the video.
#[derive(Clone, Debug, PartialEq)]
pub struct Telemetry {
    pub times: Vec<f64>,
    pub points: Vec<Point>,
    pub clicks: Vec<Click>,
    pub keys: Vec<Key>,
    pub cursor_in_video: bool,
    pub clicks_in_video: bool,
    pub shortcuts_in_video: bool,
    pub scale: f64,
    pub(crate) cursor_shapes: CursorImages,
    pub camera: Option<CameraClip>,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self {
            times: vec![],
            points: vec![],
            clicks: vec![],
            keys: vec![],
            cursor_in_video: false,
            clicks_in_video: false,
            shortcuts_in_video: false,
            scale: 1.0,
            cursor_shapes: Default::default(),
            camera: None,
        }
    }
}

impl Telemetry {
    pub fn path(video: &Path) -> PathBuf {
        video.with_extension("winshot.json")
    }

    /// Reads the file beside `video`. A missing or damaged file means no telemetry.
    pub fn load(video: &Path, width: f64, height: f64) -> Self {
        let take = session_take(video);
        let primary = take.as_deref().unwrap_or(video);
        let named = |path: &Path| {
            read_bounded(&Self::path(path), 256 * 1024 * 1024)
                .and_then(|bytes| Self::parse(&bytes, width, height))
                .or_else(|| {
                    take.as_ref()
                        .and_then(|_| Self::recover_cursor(path, width, height))
                })
        };
        let mut telemetry = named(video)
            .or_else(|| (primary != video).then(|| named(primary)).flatten())
            .or_else(|| {
                take.as_ref()?
                    .parent()
                    .map(|dir| mstl::load(dir, width, height))
            })
            .unwrap_or_default();
        let camera = match telemetry.camera.take() {
            Some(clip) => CameraClip {
                path: video.with_file_name(&clip.path),
                ..clip
            },
            // A matching basename alone does not make a second video a
            // webcam track. Only recover an unnamed camera from a validated
            // recording session, e.g. after a crash before the sidecar commit.
            None if take.is_some() => CameraClip {
                path: primary.with_extension("camera.mp4"),
                frame: None,
                rounded: false,
                placement: None,
            },
            None => return telemetry,
        };
        // A sibling symlink could otherwise redirect Studio outside this folder.
        if camera.path != video
            && std::fs::symlink_metadata(&camera.path).is_ok_and(|m| m.is_file())
        {
            telemetry.camera = Some(camera);
        }
        telemetry
    }

    // A crash can leave a playable fragmented MP4 and an unfinished point
    // array. Accept only the recorder's complete cursor samples, scoped to a
    // validated recording session. Leave the interrupted file untouched.
    fn recover_cursor(video: &Path, width: f64, height: f64) -> Option<Self> {
        let path = Self::path(video).with_extension("partial");
        let mut bytes = read_bounded(&path, 256 * 1024 * 1024)?;
        if !bytes.starts_with(br#"{"cursor":["#) {
            return None;
        }
        let end = bytes.iter().position(|b| *b == b']').unwrap_or(bytes.len());
        let sample = bytes[..end].iter().rposition(|b| *b == b'}')?;
        bytes.truncate(sample + 1);
        bytes.extend_from_slice(b"]}");
        Self::parse(&bytes, width, height)
    }

    pub fn parse(bytes: &[u8], width: f64, height: f64) -> Option<Self> {
        let file: File<'_> = serde_json::from_slice(bytes).ok()?;
        let size = |declared: Option<f64>, video: f64| {
            declared
                .filter(|v| v.is_finite() && *v >= 1.0)
                .unwrap_or(video)
                .max(1.0)
        };
        let (width, height) = (size(file.width, width), size(file.height, height));
        let camera = match file.camera {
            Some(Camera::Name(file)) => Some(CameraFile {
                file,
                ..Default::default()
            }),
            Some(Camera::Details(camera)) => Some(camera),
            Some(Camera::Invalid(_)) | None => None,
        };
        let mut samples = file.cursor;
        samples.retain(|s| s.ms.is_finite() && s.ms >= 0.0 && s.x.is_finite() && s.y.is_finite());
        samples.sort_by(|a, b| a.ms.total_cmp(&b.ms));

        let scale = file
            .display_scale
            .filter(|s| (0.5..=8.0).contains(s))
            .unwrap_or(1.0);
        let mut out = Self {
            cursor_in_video: file.cursor_in_video,
            clicks_in_video: file.clicks_in_video,
            shortcuts_in_video: file.shortcuts_in_video,
            scale,
            cursor_shapes: file
                .cursor_shapes
                .filter(|_| !file.cursor_in_video && !samples.is_empty())
                .and_then(|json| CursorImages::from_recorder(json.get(), scale))
                .unwrap_or_default(),
            camera: camera.filter(|c| valid_file_name(&c.file)).map(|c| {
                let placement = file
                    .camera_placement
                    .and_then(|value| CameraTrack::decode(value.get().as_bytes()));
                let initial = placement
                    .as_ref()
                    .map(|track| track.first_frame(width, height));
                CameraClip {
                    path: c.file.into(),
                    frame: initial.or_else(|| {
                        c.frame
                            .or(file.camera_frame)
                            .filter(|frame| frame.width > 0.0 && frame.height > 0.0)
                            .map(|frame| {
                                Rect::new(
                                    frame.x / width,
                                    frame.y / height,
                                    frame.width / width,
                                    frame.height / height,
                                )
                            })
                    }),
                    rounded: c.shape.or(file.camera_shape).as_deref() == Some("roundedRect"),
                    placement,
                }
            }),
            ..Self::default()
        };
        for sample in &samples {
            let time = sample.ms / 1000.0;
            let at = Point::new(sample.x / width, sample.y / height);
            if sample.click {
                out.clicks.push(Click { time, at });
            }
            if out.times.last() == Some(&time) {
                *out.points.last_mut().unwrap() = at;
            } else {
                out.times.push(time);
                out.points.push(at);
            }
        }
        out.keys = file
            .keys
            .into_iter()
            .filter(|k| k.ms.is_finite() && k.ms >= 0.0 && !k.label.is_empty())
            .map(|k| Key {
                time: k.ms / 1000.0,
                label: k.label,
            })
            .collect();
        out.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        Some(out)
    }

    pub fn has_pointer(&self) -> bool {
        !self.times.is_empty()
    }

    /// WPF's camera.mp4 and imported videos contain original pixels. The
    /// recorder's named <take>.camera.mp4 already has the mirror applied.
    pub(crate) fn camera_mirror_baked(&self, project: &Project) -> bool {
        self.camera.as_ref().is_some_and(|clip| {
            project.camera_path.as_ref().is_none_or(|replacement| {
                replacement
                    .as_os_str()
                    .eq_ignore_ascii_case(clip.path.as_os_str())
            }) && clip.path.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".camera.mp4")
            })
        })
    }

    /// The recorded motion belongs to the original camera clip only.
    pub(crate) fn camera_track(&self, project: &Project) -> Option<&CameraTrack> {
        if project.camera_path.is_some() {
            return None;
        }
        self.camera.as_ref()?.placement.as_ref()
    }

    pub fn raw_position(&self, time: f64) -> Option<Point> {
        interpolate(&self.times, &self.points, time)
    }
}

/// Limit reads even if a sidecar grows after its initial size check.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(meta.len() as usize).ok()?;
    std::fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// The last index whose time is at or before `time`.
fn index(times: &[f64], time: f64) -> Option<usize> {
    times.partition_point(|t| *t <= time).checked_sub(1)
}

fn mix(a: Point, b: Point, w: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * w, a.y + (b.y - a.y) * w)
}

fn interpolate(times: &[f64], points: &[Point], time: f64) -> Option<Point> {
    let first = *points.first()?;
    let Some(i) = index(times, time) else {
        return Some(first);
    };
    let Some(next) = points.get(i + 1) else {
        return Some(points[i]);
    };
    Some(mix(
        points[i],
        *next,
        (time - times[i]) / (times[i + 1] - times[i]),
    ))
}

/// One step of a critically damped spring. Returns the new position and velocity.
pub fn damped(position: f64, velocity: f64, target: f64, omega: f64, dt: f64) -> (f64, f64) {
    let offset = position - target;
    let decay = (-omega * dt).exp();
    let temp = (velocity + omega * offset) * dt;
    (
        target + (offset + temp) * decay,
        (velocity - omega * temp) * decay,
    )
}

/// The pointer's path after smoothing, and the periods in which it moved.
#[derive(Clone, Debug, Default)]
pub struct CursorTrack {
    start: f64,
    interval: f64,
    smooth: Vec<[f32; 2]>,
    times: Vec<f64>,
    points: Vec<Point>,
    burst_starts: Vec<f64>,
    burst_ends: Vec<f64>,
}

impl CursorTrack {
    pub fn new(telemetry: &Telemetry, smoothing: f64) -> Self {
        let (times, points) = (telemetry.times.clone(), telemetry.points.clone());
        let mut track = Self {
            interval: 1.0 / 120.0,
            ..Self::default()
        };
        for i in 1..times.len() {
            let moved = (points[i].x - points[i - 1].x)
                .abs()
                .max((points[i].y - points[i - 1].y).abs());
            if moved <= 0.0008 {
                continue;
            }
            match track.burst_ends.last_mut() {
                Some(end) if times[i] - *end <= 0.25 => *end = times[i],
                _ => {
                    track.burst_starts.push(times[i - 1]);
                    track.burst_ends.push(times[i]);
                }
            }
        }
        if smoothing > 0.001 && times.len() >= 2 {
            let omega = 34.0 - 27.0 * smoothing.clamp(0.0, 1.0);
            let first = times[0];
            let duration = times[times.len() - 1] - first + 4.0 / omega;
            // Bounds the allocation for a damaged file with a timestamp days away.
            let interval = track.interval.max(duration / 3_000_000.0);
            let count = (duration / interval).ceil() as usize + 1;
            let dt = interval / 4.0;
            let (mut px, mut py, mut vx, mut vy) = (points[0].x, points[0].y, 0.0, 0.0);
            let mut i = 0;
            track.smooth.reserve(count);
            for n in 0..count {
                for s in 1..=if n > 0 { 4 } else { 0 } {
                    let t = first + (n - 1) as f64 * interval + s as f64 * dt;
                    while i + 1 < times.len() && times[i + 1] <= t {
                        i += 1;
                    }
                    let target = match points.get(i + 1) {
                        Some(next) => {
                            mix(points[i], *next, (t - times[i]) / (times[i + 1] - times[i]))
                        }
                        None => points[i],
                    };
                    (px, vx) = damped(px, vx, target.x, omega, dt);
                    (py, vy) = damped(py, vy, target.y, omega, dt);
                }
                track.smooth.push([px as f32, py as f32]);
            }
            track.start = first;
            track.interval = interval;
        }
        track.times = times;
        track.points = points;
        track
    }

    pub fn position(&self, time: f64) -> Option<Point> {
        let point = |p: [f32; 2]| Point::new(p[0] as f64, p[1] as f64);
        let (Some(first), Some(last)) = (self.smooth.first(), self.smooth.last()) else {
            return interpolate(&self.times, &self.points, time);
        };
        let f = (time - self.start) / self.interval;
        if f <= 0.0 {
            return Some(point(*first));
        }
        let i = f as usize;
        Some(match self.smooth.get(i + 1) {
            Some(next) => mix(point(self.smooth[i]), point(*next), f - i as f64),
            None => point(*last),
        })
    }

    pub fn idle_opacity(&self, time: f64, delay: f64) -> f64 {
        let fade = |elapsed: f64| {
            if elapsed <= delay {
                1.0
            } else {
                (1.0 - (elapsed - delay) / 0.35).max(0.0)
            }
        };
        let Some(first) = self.times.first() else {
            return 1.0;
        };
        let Some(i) = index(&self.burst_starts, time) else {
            return fade(time - first);
        };
        let appear = if i == 0 {
            1.0
        } else {
            ((time - self.burst_starts[i]) / 0.12).clamp(0.0, 1.0)
        };
        if time <= self.burst_ends[i] {
            appear
        } else {
            fade(time - self.burst_ends[i]).min(appear)
        }
    }

    /// Hidden from a key press until the pointer moves again.
    pub fn typing_opacity(&self, time: f64, keys: &[Key]) -> f64 {
        const FADE: f64 = 0.15;
        let Some(key) = keys
            .partition_point(|k| k.time <= time)
            .checked_sub(1)
            .map(|i| keys[i].time)
        else {
            return 1.0;
        };
        if let Some(burst) = index(&self.burst_starts, time) {
            if self.burst_starts[burst] > key {
                return ((time - self.burst_starts[burst]) / FADE).min(1.0);
            }
            if self.burst_ends[burst] > key {
                return 1.0;
            }
        }
        (1.0 - (time - key) / FADE).max(0.0)
    }

    /// The tilt, in radians, of a pointer that leans into its movement.
    pub fn sway(&self, time: f64, amount: f64, aspect: f64) -> f64 {
        if amount <= 0.001 {
            return 0.0;
        }
        let (Some(a), Some(b)) = (self.position(time - 0.04), self.position(time)) else {
            return 0.0;
        };
        -((b.x - a.x) / 0.04 * aspect * 0.9).tanh() * 0.24 * amount
    }
}

/// The latest click still animating at `time`, with its progress from 0 to 1.
pub fn active_click(time: f64, clicks: &[Click]) -> Option<(Click, f64)> {
    let click = clicks[clicks.partition_point(|c| c.time <= time).checked_sub(1)?];
    let progress = (time - click.time) / 0.5;
    (progress < 1.0).then_some((click, progress))
}

/// How far the pointer shrinks while a button is pressed.
pub fn press_scale(time: f64, clicks: &[Click]) -> f64 {
    const PRESS: f64 = 0.07;
    let Some(i) = clicks.partition_point(|c| c.time <= time).checked_sub(1) else {
        return 1.0;
    };
    const HELD: f64 = 0.12;
    let local = time - clicks[i].time;
    if local < PRESS {
        return 1.0 - 0.18 * local / PRESS;
    }
    if local < HELD {
        return 0.82;
    }
    let r = (local - HELD) / 0.18;
    if r >= 1.0 {
        1.0
    } else {
        0.82 + 0.18 * (1.0 - (1.0 - r).powi(3)) + 0.06 * (r * std::f64::consts::PI).sin()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

const MODIFIERS: [&str; 5] = ["Ctrl", "Alt", "AltGr", "Shift", "Win"];

/// Splits "Ctrl+Shift+S" into its modifiers and its key. The key itself may be "+".
fn split_shortcut(label: &str) -> (Vec<&str>, &str) {
    let mut modifiers = vec![];
    let mut rest = label.trim();
    while let Some((head, tail)) = rest.split_once('+') {
        let Some(name) = MODIFIERS
            .iter()
            .find(|m| m.eq_ignore_ascii_case(head.trim()))
        else {
            break;
        };
        if tail.trim().is_empty() {
            break;
        }
        modifiers.push(*name);
        rest = tail.trim();
    }
    (modifiers, rest)
}

/// Groups key presses into the labels shown on screen. Ordinary typing joins into words.
pub fn key_labels(keys: &[Key], shortcuts_only: bool) -> Vec<Label> {
    const HOLD: f64 = 1.4;
    const JOIN: f64 = 1.3;
    const MAX_TYPED: usize = 24;
    let space = winshot_resources::tr("Space");
    let mut labels: Vec<Label> = vec![];
    let mut typing: Option<(f64, String)> = None;
    let flush = |typing: &mut Option<(f64, String)>, labels: &mut Vec<Label>| {
        if let Some((last, text)) = typing.take() {
            labels.push(Label {
                start: last,
                end: last + HOLD,
                text,
            });
        }
    };
    for key in keys {
        let (modifiers, name) = split_shortcut(&key.label);
        let shortcut = modifiers.iter().any(|m| *m != "Shift");
        let character = if name == "Space" || name == space {
            " "
        } else {
            name
        };
        let command = matches!(
            name,
            "Backspace"
                | "Tab"
                | "Enter"
                | "Esc"
                | "Page Up"
                | "Page Down"
                | "End"
                | "Home"
                | "Delete"
                | "↩"
                | "⇥"
                | "⌫"
                | "⌦"
                | "⎋"
                | "↑"
                | "↓"
                | "←"
                | "→"
                | "↖"
                | "↘"
                | "⇞"
                | "⇟"
        ) || name
            .strip_prefix('F')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=24).contains(&number));
        if shortcut || command {
            flush(&mut typing, &mut labels);
            if shortcut || !shortcuts_only {
                let name = if name.graphemes(true).count() == 1 {
                    name.chars()
                        .map(|c| {
                            let mut upper = c.to_uppercase();
                            let first = upper.next().unwrap_or(c);
                            if upper.next().is_none() { first } else { c }
                        })
                        .collect::<String>()
                } else {
                    name.into()
                };
                let text = modifiers
                    .iter()
                    .map(|m| m.to_string())
                    .chain([name])
                    .collect::<Vec<_>>()
                    .join(" ");
                labels.push(Label {
                    start: key.time,
                    end: key.time + HOLD,
                    text,
                });
            }
            continue;
        }
        if shortcuts_only {
            continue;
        }
        typing = Some(match typing.take() {
            Some((last, text)) if key.time - last <= JOIN => {
                labels.push(Label {
                    start: last,
                    end: key.time,
                    text: text.clone(),
                });
                let text = text + character;
                let starts: Vec<_> = text
                    .grapheme_indices(true)
                    .map(|(start, _)| start)
                    .collect();
                let text = if starts.len() > MAX_TYPED {
                    format!("…{}", &text[starts[starts.len() - MAX_TYPED + 1]..])
                } else {
                    text
                };
                (key.time, text)
            }
            mut other => {
                flush(&mut other, &mut labels);
                (key.time, character.to_string())
            }
        });
    }
    flush(&mut typing, &mut labels);
    labels.sort_by(|a, b| a.start.total_cmp(&b.start));
    for i in 1..labels.len() {
        labels[i - 1].end = labels[i - 1].end.min(labels[i].start);
    }
    labels.retain(|l| l.end > l.start && !l.text.trim().is_empty());
    labels
}

/// The label at `time` and its opacity. Labels that follow each other directly do not fade.
pub fn active_label(time: f64, labels: &[Label]) -> Option<(&Label, f64)> {
    let i = labels.partition_point(|l| l.start <= time).checked_sub(1)?;
    let label = &labels[i];
    if time >= label.end {
        return None;
    }
    let joined = |a: Option<&Label>, b: Option<&Label>| matches!((a, b), (Some(a), Some(b)) if (a.end - b.start).abs() < 1e-4);
    let appear = if joined(i.checked_sub(1).map(|i| &labels[i]), Some(label)) {
        1.0
    } else {
        ((time - label.start) / 0.1).min(1.0)
    };
    let vanish = if joined(Some(label), labels.get(i + 1)) {
        1.0
    } else {
        ((label.end - time) / 0.25).min(1.0)
    };
    Some((label, appear.min(vanish).max(0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &[u8] =
        br#"{"cursor":[{"ms":0,"x":0,"y":0,"click":false},{"ms":500,"x":100,"y":50,"click":true},
        {"ms":520,"x":110,"y":50,"click":false},{"ms":600,"x":110,"y":50,"click":false},{"ms":550},
        {"ms":2000,"x":200,"y":100,"click":true}],
        "keys":[{"ms":900,"label":"Ctrl+C"},{"ms":100,"label":"a"}]}"#;

    #[test]
    fn recorder_metadata_becomes_seconds_and_unit_coordinates() {
        let t = Telemetry::parse(JSON, 200.0, 100.0).unwrap();
        assert_eq!(t.times.len(), 5, "the sample without a position is skipped");
        assert_eq!(t.raw_position(0.25), Some(Point::new(0.25, 0.25)));
        assert_eq!(
            t.clicks.iter().map(|c| c.time).collect::<Vec<_>>(),
            [0.5, 2.0]
        );
        assert_eq!(t.keys[0].label, "a", "keys are sorted");
        assert!(!t.cursor_in_video && t.camera.is_none());
        let camera = |file: &str| {
            let json = format!(
                r#"{{"cursorInVideo":true,"camera":{{"file":"{file}","frame":{{"x":100,"y":50,"width":50,"height":50}},"shape":"roundedRect"}}}}"#
            );
            Telemetry::parse(json.as_bytes(), 200.0, 100.0).unwrap()
        };
        let t = camera("a.camera.mp4");
        assert!(t.cursor_in_video);
        assert_eq!(
            t.camera.unwrap().frame,
            Some(Rect::new(0.5, 0.5, 0.25, 0.5))
        );
        assert!(
            camera("..\\\\private.mp4").camera.is_none(),
            "a sidecar stays in its folder"
        );
        assert!(Telemetry::parse(b"{\"cursor\":", 1.0, 1.0).is_none());
    }

    #[test]
    fn live_camera_placement_uses_the_same_coordinates_as_an_imported_session() {
        let file = br#"{
            "width":1920,"height":1080,"camera":"clip.camera.mp4","camera_shape":"roundedRect",
            "camera_frame":{"x":1500,"y":930,"width":100,"height":100},
            "camera_placement":[
                {"t":0,"x":0.375,"y":0.25,"s":0.25},
                {"t":2,"x":0.375,"y":0.75,"s":0.25},
                {"t":2.125,"x":0.625,"y":0.75,"s":0.125}
            ]
        }"#;
        let clip = Telemetry::parse(file, 480., 270.).unwrap().camera.unwrap();
        assert!(clip.rounded);
        let w = 0.25 * 1080. / 1920.;
        assert_eq!(clip.frame, Some(Rect::new(0.375 - w / 2., 0.125, w, 0.25)));
        let track = clip.placement.unwrap();
        assert_eq!(track.at(1.9).center, Point::new(0.375, 0.25));
        assert_eq!(track.at(2.0625).center, Point::new(0.5, 0.75));
        assert_eq!(track.at(2.0625).size, 0.1875);
        assert_eq!(track.at(3.).center, Point::new(0.625, 0.75));
    }

    #[test]
    fn optional_camera_data_cannot_break_pointer_and_static_placement() {
        for track in ["{}", "null", "5", r#""bad""#, "[{},null]", "[]"] {
            let raw = format!(
                r#"{{
                "cursor":[{{"ms":50,"x":10,"y":20}}],
                "camera":"test.camera.mp4","cameraPlacement":{track},
                "camera_frame":{{"x":10,"y":25,"width":10,"height":10}}
            }}"#
            );
            let parsed = Telemetry::parse(raw.as_bytes(), 100., 100.).unwrap();
            assert_eq!(parsed.times, [0.05]);
            let clip = parsed.camera.unwrap();
            assert_eq!(clip.frame, Some(Rect::new(0.1, 0.25, 0.1, 0.1)));
            assert!(clip.placement.is_none());
        }
    }

    #[test]
    fn both_camera_schemas_preserve_the_same_recording() {
        let flat = br#"{
            "width":640,"height":480,"scale":1.75,
            "cursor_in_video":false,"clicks_in_video":true,"shortcuts_in_video":true,
            "camera":"clip camera.mp4","camera_shape":"roundedRect",
            "camera_frame":{"x":320,"y":120,"width":160,"height":120}
        }"#;
        let nested = br#"{
            "width":640,"height":480,"displayScale":1.75,
            "cursorInVideo":false,"clicksInVideo":true,"shortcutsInVideo":true,
            "camera":{"file":"clip camera.mp4","shape":"roundedRect",
                      "frame":{"x":320,"y":120,"width":160,"height":120}}
        }"#;
        let parsed = Telemetry::parse(flat, 320., 240.).unwrap();
        assert_eq!(Some(&parsed), Telemetry::parse(nested, 320., 240.).as_ref());
        assert_eq!(parsed.scale, 1.75);
        assert!(!parsed.cursor_in_video && parsed.clicks_in_video && parsed.shortcuts_in_video);
        let camera = parsed.camera.unwrap();
        assert!(camera.rounded);
        assert!(camera.placement.is_none());
        assert_eq!(camera.frame, Some(Rect::new(0.5, 0.25, 0.25, 0.25)));
    }

    #[test]
    fn unsafe_or_invalid_camera_does_not_drop_input_events() {
        let parse = |camera: serde_json::Value| {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "camera":camera,
                "cursor":[{"ms":500,"x":20,"y":10,"click":true}],
                "keys":[{"ms":650,"label":"Ctrl+S"}]
            }))
            .unwrap();
            let parsed = Telemetry::parse(&bytes, 100., 100.).unwrap();
            assert_eq!(parsed.clicks[0].time, 0.5);
            assert_eq!(parsed.keys[0].time, 0.65);
            parsed.camera
        };
        for name in [
            "",
            ".",
            "..",
            "../other.mp4",
            r"..\other.mp4",
            r"\\host\video.mp4",
            r"C:\video.mp4",
            "C:video.mp4",
            "file:stream",
            "NUL.mp4",
            "com1.mov",
            "a.mp4 ",
            "a.mp4.",
            "a\0.mp4",
        ] {
            assert!(parse(serde_json::json!(name)).is_none(), "{name:?}");
            assert!(
                parse(serde_json::json!({"file":name})).is_none(),
                "{name:?}"
            );
        }
        assert!(parse(serde_json::json!(123)).is_none());
        assert!(parse(serde_json::json!({"file":false})).is_none());
        assert!(parse(serde_json::json!("Камера 1.2.mp4")).is_some());
    }

    #[test]
    fn smoothing_trails_the_pointer_and_settles_on_it() {
        let t = Telemetry::parse(JSON, 200.0, 100.0).unwrap();
        let (raw, smooth) = (CursorTrack::new(&t, 0.0), CursorTrack::new(&t, 1.0));
        assert_eq!(raw.position(0.5), Some(Point::new(0.5, 0.5)));
        let lagging = smooth.position(0.5).unwrap().x;
        assert!(lagging > 0.05 && lagging < 0.5, "{lagging}");
        assert!((smooth.position(5.0).unwrap().x - 1.0).abs() < 0.05);
        assert_eq!(raw.idle_opacity(10.0, 2.0), 0.0);
    }

    #[test]
    fn commands_keep_their_own_labels_and_respect_shortcuts_only() {
        let keys = ["←", "Shift+→", "↩", "F5", "Ctrl+↑", "Shift+Tab"]
            .into_iter()
            .enumerate()
            .map(|(index, label)| Key {
                time: index as f64 * 0.2,
                label: label.into(),
            })
            .collect::<Vec<_>>();
        let labels = key_labels(&keys, false);
        assert_eq!(
            labels.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["←", "Shift →", "↩", "F5", "Ctrl ↑", "Shift Tab"]
        );
        assert!(labels.windows(2).all(|pair| pair[0].end == pair[1].start));
        let filtered = key_labels(&keys, true);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].text, "Ctrl ↑");
    }

    #[test]
    fn typing_joins_and_shortcuts_stand_alone() {
        let keys: Vec<_> = [
            (0.0, "h"),
            (0.2, "i"),
            (0.4, "Space"),
            (3.0, "ctrl+shift+s"),
            (6.0, "Enter"),
            (9.0, "Ctrl++"),
        ]
        .map(|(time, label)| Key {
            time,
            label: label.into(),
        })
        .into();
        let labels = key_labels(&keys, false);
        let texts: Vec<_> = labels.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["h", "hi", "hi ", "Ctrl Shift S", "Enter", "Ctrl +"]);
        assert_eq!(key_labels(&keys, true).len(), 2);
        assert_eq!(active_label(0.25, &labels).unwrap().0.text, "hi");
        assert_eq!(
            active_label(0.2, &labels).unwrap().1,
            1.0,
            "joined labels do not flicker"
        );
        assert!(active_label(2.5, &labels).is_none());
    }

    #[test]
    fn editable_keystrokes_join_layout_text_without_splitting_graphemes() {
        let glyph = "a\u{301}";
        let mut keys = (0..25)
            .map(|i| Key {
                time: f64::from(i) / 10.0,
                label: glyph.into(),
            })
            .collect::<Vec<_>>();
        keys.push(Key {
            time: 3.0,
            label: "Shift+F24".into(),
        });
        keys.push(Key {
            time: 3.1,
            label: "Ctrl+Alt+@".into(),
        });
        let labels = key_labels(&keys, false);
        assert_eq!(labels[23].text, glyph.repeat(24));
        assert_eq!(labels[24].text, format!("…{}", glyph.repeat(23)));
        assert_eq!(labels[25].text, "Shift F24");
        assert_eq!(labels[26].text, "Ctrl Alt @");
        let shortcuts = key_labels(&keys, true);
        assert_eq!(shortcuts.len(), 1);
        assert_eq!(shortcuts[0].text, "Ctrl Alt @");
    }
}
