//! `<name>.winshot.json`: pointer movement and shortcut labels for Studio.

use crate::{
    clock::{self, SECOND, Timeline},
    config::{Region, WebcamShape},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Labels are kept in memory until the recording ends, so their number is limited.
const MAX_KEYS: usize = 100_000;

/// The whole sidecar file. Only `cursor` and `keys` are certain to be there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidecar {
    /// In time order. The pointer rests at the last sample until the next one.
    pub cursor: Vec<CursorSample>,
    /// Editable pointers only. The image table never contains native handles.
    #[serde(skip_serializing_if = "CursorShapes::is_empty", alias = "cursorShapes")]
    pub cursor_shapes: CursorShapes,
    pub keys: Vec<KeyLabel>,
    #[serde(flatten, deserialize_with = "read_info")]
    pub info: SidecarInfo,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorShapes {
    pub images: Vec<CursorImage>,
    pub events: Vec<CursorChange>,
}

impl CursorShapes {
    fn is_empty(&self) -> bool {
        self.images.is_empty() || self.events.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorImage {
    /// Offset from the upper left in physical pixels.
    pub hotspot: [u32; 2],
    /// A small, base64-encoded RGBA PNG.
    pub png: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorChange {
    pub ms: u64,
    /// One-based image number. Zero restores the default arrow.
    pub id: u32,
}

impl Sidecar {
    /// Where a video's sidecar is stored.
    pub fn path_for(video: &Path) -> PathBuf {
        video.with_extension("winshot.json")
    }

    pub fn load(video: &Path) -> Result<Self> {
        let path = Self::path_for(video);
        let text =
            std::fs::read(&path).with_context(|| format!("could not open {}", path.display()))?;
        serde_json::from_slice(&text).with_context(|| format!("{} is damaged", path.display()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorSample {
    /// Milliseconds from the start of the video, without paused time.
    pub ms: u64,
    /// Physical pixels from the region's top left, which are also video pixels. Can lie outside the video.
    pub x: i32,
    pub y: i32,
    /// True only on the sample where a mouse button goes down.
    pub click: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyLabel {
    pub ms: u64,
    /// For example `Ctrl+Shift+S`.
    pub label: String,
}

/// One editable camera position in recording coordinates. The origin is the
/// upper left. Pauses do not advance the recording clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraPlacement {
    /// Seconds from the first video frame.
    pub t: f64,
    /// Horizontal and vertical center as fractions of the recorded rectangle.
    pub x: f64,
    pub y: f64,
    /// Side of the square as a fraction of the shorter recording dimension.
    pub s: f64,
}

/// The writer emits the documented v1 names. Also read Studio's camelCase keys.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidecarInfo {
    pub version: u32,
    /// Size of the video and the region, in pixels.
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// The recorded screen's scale, such as 1.5 for 150%.
    #[serde(alias = "displayScale", alias = "display_scale")]
    pub scale: f32,
    #[serde(alias = "durationMs")]
    pub duration_ms: u64,
    /// What is already drawn into the video, so it is not drawn twice.
    #[serde(alias = "cursorInVideo")]
    pub cursor_in_video: bool,
    #[serde(alias = "clicksInVideo")]
    pub clicks_in_video: bool,
    #[serde(alias = "shortcutsInVideo")]
    pub shortcuts_in_video: bool,
    /// `microphone` and `system`, in the video's track order. One `mixed` entry when they were combined.
    pub audio: Vec<String>,
    /// File name of a separately recorded camera in the video's folder, on the same timeline.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Where the camera bubble was meant to go, in video pixels.
    #[serde(alias = "cameraFrame", skip_serializing_if = "Option::is_none")]
    pub camera_frame: Option<Region>,
    #[serde(alias = "cameraShape", skip_serializing_if = "Option::is_none")]
    pub camera_shape: Option<WebcamShape>,
    /// Starts at time zero for an editable camera. Omitted for baked video.
    #[serde(alias = "cameraPlacement", skip_serializing_if = "Vec::is_empty")]
    pub camera_placement: Vec<CameraPlacement>,
}

/// Studio's earlier camera object combines the three fields that the recorder
/// stores separately. Deserialize just these fields without buffering events.
fn read_info<'de, D: serde::Deserializer<'de>>(input: D) -> Result<SidecarInfo, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Camera {
        Name(String),
        Details {
            file: String,
            frame: Option<Region>,
            shape: Option<WebcamShape>,
        },
    }

    #[derive(Deserialize)]
    struct Metadata {
        camera: Option<Camera>,
        #[serde(flatten)]
        info: SidecarInfo,
    }
    let Metadata { camera, mut info } = Metadata::deserialize(input)?;
    match camera {
        Some(Camera::Name(name)) => info.camera = Some(name),
        Some(Camera::Details { file, frame, shape }) => {
            info.camera = Some(file);
            info.camera_frame = frame.or(info.camera_frame);
            info.camera_shape = shape.or(info.camera_shape);
        }
        None => {}
    }
    Ok(info)
}

/// Streams pointer samples to disk, so long recordings do not use more memory.
pub struct SidecarWriter {
    out: BufWriter<File>,
    staging: PathBuf,
    path: PathBuf,
    timeline: Arc<Mutex<Timeline>>,
    origin: (i32, i32),
    last: Option<CursorSample>,
    keys: Vec<KeyLabel>,
    pub(crate) shapes: CursorShapes,
}

impl SidecarWriter {
    pub fn new(video: &Path, timeline: Arc<Mutex<Timeline>>, origin: (i32, i32)) -> Result<Self> {
        let path = Sidecar::path_for(video);
        let staging = path.with_extension("partial");
        let mut out = BufWriter::new(
            File::create_new(&staging)
                .with_context(|| format!("could not create {}", staging.display()))?,
        );
        out.write_all(b"{\"cursor\":[")?;
        Ok(Self {
            out,
            staging,
            path,
            timeline,
            origin,
            last: None,
            keys: Vec::new(),
            shapes: Default::default(),
        })
    }

    pub(crate) fn media_ms(&self, host: i64) -> Option<u64> {
        let media = clock::lock(&self.timeline).media(host)?;
        Some((media / (SECOND / 1000)) as u64)
    }

    /// Adds the pointer's screen position at a host time. Nothing is written while it rests.
    pub fn pointer(&mut self, host: i64, x: i32, y: i32, click: bool) -> Result<()> {
        let Some(ms) = self.media_ms(host) else {
            return Ok(());
        };
        let mut sample = CursorSample {
            ms,
            x: x - self.origin.0,
            y: y - self.origin.1,
            click,
        };
        match self.last {
            None => {
                sample.ms = if click { ms } else { 0 };
            }
            Some(last) => {
                sample.ms = ms.max(last.ms);
                let still = (last.x, last.y) == (sample.x, sample.y);
                if still && !click {
                    return Ok(());
                }
                // Marks how long the pointer rested, so readers do not interpolate across the pause.
                if !still && sample.ms - last.ms > 20 {
                    self.write(CursorSample {
                        ms: sample.ms - 8,
                        click: false,
                        ..last
                    })?;
                }
            }
        }
        self.write(sample)
    }

    fn write(&mut self, sample: CursorSample) -> Result<()> {
        if self.last.is_some() {
            self.out.write_all(b",")?;
        }
        serde_json::to_writer(&mut self.out, &sample)?;
        self.last = Some(sample);
        Ok(())
    }

    pub fn key(&mut self, host: i64, label: String) {
        if let Some(ms) = self.media_ms(host)
            && self.keys.len() < MAX_KEYS
        {
            self.keys.push(KeyLabel { ms, label });
        }
    }

    pub fn finish(mut self, info: &SidecarInfo) -> Result<()> {
        self.out.write_all(b"],\"keys\":")?;
        serde_json::to_writer(&mut self.out, &self.keys)?;
        if !self.shapes.is_empty() && !info.cursor_in_video {
            self.out.write_all(b",\"cursor_shapes\":")?;
            serde_json::to_writer(&mut self.out, &self.shapes)?;
        }
        // The rest of the object follows without its opening brace.
        let info = serde_json::to_vec(info)?;
        self.out.write_all(b",")?;
        self.out.write_all(&info[1..])?;
        self.out.flush()?;
        std::fs::rename(&self.staging, &self.path)
            .with_context(|| format!("could not save {}", self.path.display()))
    }
}

impl Drop for SidecarWriter {
    fn drop(&mut self) {
        // Already renamed after a successful finish.
        let _ = std::fs::remove_file(&self.staging);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn the_streaming_writer_only_keeps_images_for_editable_pointers() {
        let dir = TempDir::new("icons");
        let shapes = CursorShapes {
            images: vec![CursorImage {
                hotspot: [9, 2],
                png: "test".into(),
            }],
            events: vec![CursorChange { ms: 15, id: 1 }],
        };
        for baked in [true, false] {
            let video = dir.file(if baked { "baked.mp4" } else { "editable.mp4" });
            let mut writer = SidecarWriter::new(&video, Default::default(), (0, 0)).unwrap();
            writer.shapes = shapes.clone();
            writer
                .finish(&SidecarInfo {
                    cursor_in_video: baked,
                    ..Default::default()
                })
                .unwrap();
            let loaded = Sidecar::load(&video).unwrap();
            let expected = if baked {
                CursorShapes::default()
            } else {
                shapes.clone()
            };
            assert_eq!(loaded.cursor_shapes, expected);
            let disk = std::fs::read(Sidecar::path_for(&video)).unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&disk).unwrap(),
                serde_json::to_value(loaded).unwrap()
            );
        }
    }

    #[test]
    fn writes_what_studio_expects() {
        let dir = TempDir::new("sidecar");
        let video = dir.file("Recording 1.5.mp4");
        let timeline = Arc::new(Mutex::new(Timeline::default()));
        let ms = SECOND / 1000;
        let mut writer = SidecarWriter::new(&video, timeline.clone(), (100, 200)).unwrap();
        writer.pointer(5, 0, 0, true).unwrap();
        timeline.lock().unwrap().begin(1000 * ms);
        writer.pointer(1003 * ms, 110, 220, false).unwrap();
        writer.pointer(1008 * ms, 110, 220, false).unwrap();
        writer.pointer(1100 * ms, 90, 230, false).unwrap();
        writer.pointer(1105 * ms, 90, 230, true).unwrap();
        writer.key(1110 * ms, "Ctrl+C".into());
        timeline.lock().unwrap().pause(1200 * ms);
        writer.pointer(1300 * ms, 500, 500, true).unwrap();
        writer.key(1300 * ms, "Ctrl+V".into());
        timeline.lock().unwrap().resume(2200 * ms);
        writer.pointer(2210 * ms, 100, 200, false).unwrap();
        let info = SidecarInfo {
            version: 1,
            width: 640,
            height: 480,
            fps: 30,
            scale: 1.5,
            duration_ms: 220,
            cursor_in_video: true,
            clicks_in_video: true,
            camera: Some("Recording 1.5.camera.mp4".into()),
            camera_frame: Some(Region {
                x: 12,
                y: 16,
                width: 80,
                height: 80,
            }),
            camera_shape: Some(WebcamShape::RoundedRect),
            ..Default::default()
        };
        writer.finish(&info).unwrap();

        assert!(dir.file("Recording 1.5.winshot.json").exists());
        let sample = |ms, x, y, click| CursorSample { ms, x, y, click };
        let sidecar = Sidecar::load(&video).unwrap();
        assert_eq!(
            sidecar.cursor,
            [
                sample(0, 10, 20, false),
                sample(92, 10, 20, false),
                sample(100, -10, 30, false),
                sample(105, -10, 30, true),
                sample(202, -10, 30, false),
                sample(210, 0, 0, false),
            ]
        );
        assert_eq!(sidecar.keys.len(), 1);
        assert_eq!(
            (sidecar.keys[0].ms, &*sidecar.keys[0].label),
            (110, "Ctrl+C")
        );
        assert_eq!(sidecar.info, info);
        // The streaming writer and the public Sidecar type must emit the
        // same schema, which the app tests against Studio's actual parser.
        let bytes = std::fs::read(Sidecar::path_for(&video)).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            serde_json::to_value(&sidecar).unwrap()
        );
    }

    #[test]
    fn reads_studio_camera_and_flag_spelling() {
        let sidecar: Sidecar = serde_json::from_str(
            r#"{
            "displayScale":1.25,"durationMs":1234,"cursorInVideo":true,
            "clicksInVideo":true,"shortcutsInVideo":true,
            "camera":{"file":"clip.mp4","shape":"roundedRect",
                      "frame":{"x":16,"y":24,"width":128,"height":128}}
        }"#,
        )
        .unwrap();
        let info = sidecar.info;
        assert_eq!((info.scale, info.duration_ms), (1.25, 1234));
        assert!(info.cursor_in_video && info.clicks_in_video && info.shortcuts_in_video);
        assert_eq!(info.camera.as_deref(), Some("clip.mp4"));
        assert_eq!(info.camera_frame.unwrap().x, 16);
        assert_eq!(info.camera_shape, Some(WebcamShape::RoundedRect));
    }

    #[test]
    fn an_abandoned_sidecar_leaves_nothing() {
        let dir = TempDir::new("sidecar-drop");
        let video = dir.file("a.mp4");
        drop(SidecarWriter::new(&video, Default::default(), (0, 0)).unwrap());
        assert_eq!(
            std::fs::read_dir(video.parent().unwrap()).unwrap().count(),
            0
        );
    }

    #[test]
    fn a_previous_incomplete_pointer_track_is_never_truncated() {
        let dir = TempDir::new("sidecar-collision");
        let video = dir.file("a.mp4");
        let partial = dir.file("a.winshot.partial");
        std::fs::write(&partial, b"old measurements").unwrap();
        assert!(SidecarWriter::new(&video, Default::default(), (0, 0)).is_err());
        assert_eq!(std::fs::read(partial).unwrap(), b"old measurements");
    }

    #[test]
    fn minimal_files_load() {
        let sidecar: Sidecar = serde_json::from_str(
            r#"{"cursor":[{"ms":0,"x":1,"y":2,"click":false}],"keys":[],"other":1}"#,
        )
        .unwrap();
        assert_eq!(sidecar.cursor.len(), 1);
    }
}
