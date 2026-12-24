//! Read-only import of the WPF recorder's MSTL v1 stream.

use super::{CameraClip, CameraTrack, Click, Key, Point, Telemetry, read_bounded, valid_file_name};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

const MAX_TRACK: u64 = 64 * 1024 * 1024;
const MAX_HEADER: usize = 64 * 1024;
const MAX_SHAPE: usize = 4 * 1024 * 1024;
const MAX_SAMPLES: usize = 3_000_000;
const MAX_CLICKS: usize = 250_000;
const MAX_KEYS: usize = 100_000;

#[derive(Deserialize)]
struct Session {
    version: u32,
    filename: String,
}

pub(crate) fn session_directory(video: &Path) -> Option<&Path> {
    session_take(video)?;
    video.parent()
}

/// Find the recording named by the manifest, even when opening its audio mix.
pub(crate) fn session_take(video: &Path) -> Option<PathBuf> {
    let dir = video.parent()?;
    let id = dir.file_name()?.to_str()?;
    let name = video.file_name()?.to_str()?;
    if id.len() != 36
        || uuid::Uuid::parse_str(id).is_err()
        || !video.extension()?.eq_ignore_ascii_case("mp4")
        || name.eq_ignore_ascii_case("camera.mp4")
        || !std::fs::symlink_metadata(dir).ok()?.is_dir()
        || !std::fs::symlink_metadata(video).ok()?.is_file()
    {
        return None;
    }
    let manifest = read_bounded(&dir.join("session.json"), 64 * 1024)?;
    let session: Session =
        serde_json::from_slice(manifest.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&manifest)).ok()?;
    if session.version != 1 || !valid_file_name(&session.filename) {
        return None;
    }
    if name.eq_ignore_ascii_case(&session.filename) {
        return Some(video.to_owned());
    }
    let take = dir.join(&session.filename);
    let stem = take.file_stem()?.to_str()?;
    let mixed_stem = video.file_stem()?.to_str()?;
    let (base, suffix) = mixed_stem.split_at_checked(stem.len())?;
    let (tag, id) = suffix.split_at_checked("_mixed_".len())?;
    if !base.eq_ignore_ascii_case(stem)
        || !tag.eq_ignore_ascii_case("_mixed_")
        || id.len() != 36
        || uuid::Uuid::parse_str(id).is_err()
        || !take.extension()?.eq_ignore_ascii_case("mp4")
        || session.filename.eq_ignore_ascii_case("camera.mp4")
        || !std::fs::symlink_metadata(&take).ok()?.is_file()
    {
        return None;
    }
    // WPF mixes predate the link file. Their manifest and sibling names
    // identify the original take.
    let link = video.with_extension("mix.json");
    match std::fs::symlink_metadata(&link) {
        Ok(_) => {
            let bytes = read_bounded(&link, 64 * 1024)?;
            let mix: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            if !mix["source"]
                .as_str()?
                .eq_ignore_ascii_case(&session.filename)
            {
                return None;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    Some(take)
}

pub(super) fn load(dir: &Path, width: f64, height: f64) -> Telemetry {
    let mut telemetry = read_bounded(&dir.join("cursor.mstl"), MAX_TRACK)
        .and_then(|bytes| decode(&bytes))
        .unwrap_or_default();
    if std::fs::symlink_metadata(dir.join("camera.mp4")).is_ok_and(|m| m.is_file()) {
        let placement = CameraTrack::load(&dir.join("camera-placement.json"), width, height);
        telemetry.camera = Some(CameraClip {
            path: "camera.mp4".into(),
            frame: placement
                .as_ref()
                .map(|track| track.first_frame(width, height)),
            rounded: false,
            placement,
        });
    }
    telemetry
}

enum Event<'a> {
    Start(f64),
    Pause,
    Resume(f64),
    Shape(f64, u32),
    Definition {
        id: u32,
        hot: [f32; 2],
        size: [f32; 2],
        png: &'a [u8],
    },
    Position {
        host: f64,
        at: Point,
        button: Option<bool>,
    },
    Key {
        host: f64,
        code: u16,
        modifiers: u32,
    },
    Ignore,
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    bytes.split_off(..N)?.try_into().ok()
}

/// Events have no length prefix. Stop at a truncated or unknown record, as
/// guessing the next tag could mistake arbitrary payload bytes for events.
fn event<'a>(bytes: &mut &'a [u8]) -> Option<Event<'a>> {
    let [tag] = take(bytes)?;
    if tag == 4 {
        let id = u32::from_le_bytes(take(bytes)?);
        let mut pair = || {
            Some([
                f32::from_le_bytes(take(bytes)?),
                f32::from_le_bytes(take(bytes)?),
            ])
        };
        let hot = pair()?;
        let size = pair()?;
        let len = u32::from_le_bytes(take(bytes)?) as usize;
        if len > MAX_SHAPE {
            return None;
        }
        return Some(Event::Definition {
            id,
            hot,
            size,
            png: bytes.split_off(..len)?,
        });
    }
    let host = f64::from_le_bytes(take(bytes)?);
    let record = match tag {
        1 | 2 => {
            let button = if tag == 2 {
                let [_button, down] = take(bytes)?;
                Some(down != 0)
            } else {
                None
            };
            let x = f32::from_le_bytes(take(bytes)?) as f64;
            let y = f32::from_le_bytes(take(bytes)?) as f64;
            if x.is_finite() && y.is_finite() {
                Event::Position {
                    host,
                    at: Point::new(x, y),
                    button,
                }
            } else {
                Event::Ignore
            }
        }
        3 => Event::Shape(host, u32::from_le_bytes(take(bytes)?)),
        5 => {
            let [down] = take(bytes)?;
            let code = u16::from_le_bytes(take(bytes)?);
            let modifiers = u32::from_le_bytes(take(bytes)?);
            let [length] = take(bytes)?;
            // WPF included typed characters. Never decode them, even for shortcuts.
            bytes.split_off(..usize::from(length))?;
            if down != 0 {
                Event::Key {
                    host,
                    code,
                    modifiers,
                }
            } else {
                Event::Ignore
            }
        }
        6 => Event::Start(host),
        7 => Event::Pause,
        8 => {
            let duration = f64::from_le_bytes(take(bytes)?);
            if duration.is_finite() {
                Event::Resume(duration.max(0.))
            } else {
                Event::Ignore
            }
        }
        _ => return None,
    };
    Some(if host.is_finite() {
        record
    } else {
        Event::Ignore
    })
}

/// The first frame can follow several samples. Look for its anchor before
/// falling back to the first pointer event in a stream without a start tag.
fn origin(mut bytes: &[u8]) -> Option<f64> {
    let mut fallback = None;
    while let Some(record) = event(&mut bytes) {
        match record {
            Event::Start(time) => return Some(time),
            Event::Position { host, .. } | Event::Shape(host, _) => {
                fallback.get_or_insert(host);
            }
            _ => {}
        }
    }
    fallback
}

fn decode(mut bytes: &[u8]) -> Option<Telemetry> {
    if bytes.split_off(..4)? != b"MSTL" || u32::from_le_bytes(take(&mut bytes)?) != 1 {
        return None;
    }
    let size = u32::from_le_bytes(take(&mut bytes)?) as usize;
    if size > MAX_HEADER {
        return None;
    }
    let header: serde_json::Value = serde_json::from_slice(bytes.split_off(..size)?).ok()?;
    let header = header.as_object()?;
    let width = |key: &str| {
        let size = header.get(key)?;
        size.get(0)
            .or_else(|| size.get("width"))?
            .as_f64()
            .filter(|w| *w > 0.)
    };
    let overlays = header.get("overlaysInTelemetry").and_then(|v| v.as_bool()) == Some(true);
    let mut out = Telemetry {
        scale: width("pixelSize")
            .zip(width("sourcePointSize"))
            .map(|(px, pt)| px / pt)
            .filter(|v| (0.5..=8.).contains(v))
            .unwrap_or(2.),
        cursor_in_video: header.get("cursorHiddenInVideo").and_then(|v| v.as_bool()) != Some(true),
        clicks_in_video: !overlays,
        shortcuts_in_video: !overlays,
        ..Default::default()
    };
    let start = origin(bytes)?;
    let mut paused = false;
    let mut removed = 0.;
    let mut shapes = super::shapes::Builder::default();
    while let Some(record) = event(&mut bytes) {
        match record {
            Event::Definition { id, hot, size, png } if !out.cursor_in_video => {
                shapes.image(id, hot, Some(size), 1., png);
            }
            Event::Shape(host, id) if !paused && !out.cursor_in_video => {
                shapes.change(host - start - removed, id);
            }
            Event::Pause => paused = true,
            Event::Resume(duration) if paused => {
                removed += duration;
                paused = false;
            }
            Event::Position { host, at, button } if !paused => {
                let time = host - start - removed;
                if !time.is_finite() || (time < -0.5 && button.is_none()) {
                    continue;
                }
                let time = time.max(0.);
                if out.times.last().is_some_and(|last| time <= *last) {
                    *out.points.last_mut()? = at;
                } else {
                    if out.times.len() == MAX_SAMPLES {
                        break;
                    }
                    out.times.push(time);
                    out.points.push(at);
                }
                if button == Some(true) && out.clicks.len() < MAX_CLICKS {
                    out.clicks.push(Click { time, at });
                }
            }
            Event::Key {
                host,
                code,
                modifiers,
            } if !paused && out.keys.len() < MAX_KEYS => {
                let time = host - start - removed;
                if time.is_finite()
                    && time >= 0.
                    && let Some(label) = shortcut(code, modifiers)
                {
                    out.keys.push(Key { time, label });
                }
            }
            _ => {}
        }
    }
    out.cursor_shapes = shapes.finish();
    out.clicks.sort_by(|a, b| a.time.total_cmp(&b.time));
    out.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    Some(out)
}

/// WPF stores Windows virtual keys with the original MSTL modifier bits.
/// Ctrl+Alt is indistinguishable from AltGr on some layouts, so skip it.
fn shortcut(code: u16, modifiers: u32) -> Option<String> {
    const SHIFT: u32 = 1 << 17;
    const CTRL: u32 = 1 << 18;
    const ALT: u32 = 1 << 19;
    const WIN: u32 = 1 << 20;
    if modifiers & (CTRL | ALT) == CTRL | ALT {
        return None;
    }
    let chord = modifiers & (CTRL | ALT | WIN) != 0;
    let key = match code {
        0x30..=0x39 | 0x41..=0x5a if chord => char::from(code as u8).to_string(),
        0x70..=0x87 => format!("F{}", code - 0x6f),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0d => "Enter".into(),
        0x1b => "Esc".into(),
        0x20 if chord => "Space".into(),
        0x21 => "Page Up".into(),
        0x22 => "Page Down".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        0x2e => "Delete".into(),
        _ => return None,
    };
    let mut label = String::new();
    for (mask, name) in [
        (CTRL, "Ctrl+"),
        (ALT, "Alt+"),
        (SHIFT, "Shift+"),
        (WIN, "Win+"),
    ] {
        if modifiers & mask != 0 {
            label.push_str(name);
        }
    }
    label.push_str(&key);
    Some(label)
}
