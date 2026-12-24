use serde::{Deserialize, Serialize};

/// Everything a recording can be asked to do. Unknown or missing JSON fields fall back to the defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Highest frame rate to record, 1 to 120. A still screen produces fewer frames.
    pub fps: u32,
    pub quality: Quality,
    /// Video bitrate in bits per second. `None` picks one from the size, frame rate and quality.
    pub bitrate: Option<u32>,
    /// Allows the graphics card's encoder. Drivers known to crash still use the software encoder.
    pub hardware_encoder: bool,

    /// Records what the computer plays, without this process's own sounds.
    pub system_audio: bool,
    pub microphone: bool,
    /// An ID from [`crate::microphones`]. `None` uses the default microphone.
    pub microphone_device: Option<String>,
    /// How the two sources are stored when both are recorded.
    pub audio_tracks: AudioTracks,
    /// Volumes used when mixing, 0 to 2.
    pub system_volume: f32,
    pub microphone_volume: f32,

    /// Draws the pointer into the video. Turn this off when Studio draws it from the sidecar.
    pub show_cursor: bool,
    /// Draws a fading ring at each click into the video.
    pub highlight_clicks: bool,
    /// Draws pressed shortcuts, such as `Ctrl + C`, into the video.
    pub show_shortcuts: bool,
    /// Show ordinary keys and held modifiers as well as shortcuts.
    pub show_all_keystrokes: bool,
    /// Writes `<name>.winshot.json` next to an MP4.
    pub write_sidecar: bool,
    /// Adds shortcut labels to the sidecar. Typed text is never collected.
    pub record_shortcuts: bool,

    pub webcam: Option<Webcam>,
    pub gif: Gif,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            fps: 30,
            quality: Quality::High,
            bitrate: None,
            hardware_encoder: true,
            system_audio: false,
            microphone: false,
            microphone_device: None,
            audio_tracks: AudioTracks::Separate,
            system_volume: 1.0,
            microphone_volume: 1.0,
            show_cursor: true,
            highlight_clicks: false,
            show_shortcuts: false,
            show_all_keystrokes: false,
            write_sidecar: true,
            record_shortcuts: false,
            webcam: None,
            gif: Gif::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
}

impl Quality {
    /// H.264 bitrate for a size and frame rate.
    pub fn bitrate(self, width: u32, height: u32, fps: u32) -> u32 {
        let (factor, min, max) = match self {
            Self::Low => (0.12, 1_000_000.0, 12_000_000.0),
            Self::Medium => (0.22, 4_000_000.0, 30_000_000.0),
            Self::High => (0.40, 10_000_000.0, 80_000_000.0),
        };
        let pixels = f64::from(width) * f64::from(height);
        let taper = if pixels > 3840.0 * 2160.0 {
            0.80
        } else if pixels > 1920.0 * 1080.0 {
            0.92
        } else {
            1.0
        };
        (pixels * f64::from(fps) * factor * taper).clamp(min, max) as u32
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioTracks {
    /// Microphone first, then system audio, so each can be adjusted later. Most players play only the first.
    #[default]
    Separate,
    /// One track with both sources, mixed when the recording stops.
    Mixed,
}

/// Settings for a recording whose path ends in `.gif`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gif {
    /// 5 to 30.
    pub fps: u32,
    /// Output size relative to the region, 0.1 to 1.
    pub scale: f32,
}

impl Default for Gif {
    fn default() -> Self {
        Self {
            fps: 15,
            scale: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Webcam {
    /// An ID from [`crate::cameras`]. `None` uses the first camera.
    pub device: Option<String>,
    pub output: WebcamOutput,
    pub shape: WebcamShape,
    pub position: WebcamPosition,
    /// Side of the square bubble in physical pixels. It is reduced to fit a small region.
    pub size: u32,
    /// Mirrors the picture left to right.
    pub mirror: bool,
}

impl Default for Webcam {
    fn default() -> Self {
        Self {
            device: None,
            output: WebcamOutput::Baked,
            shape: WebcamShape::Circle,
            position: WebcamPosition::BottomRight,
            size: 180,
            mirror: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WebcamOutput {
    /// Drawn into the recording.
    #[default]
    Baked,
    /// Saved as `<name>.camera.mp4` on the same timeline and described in the sidecar.
    SeparateFile,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WebcamShape {
    #[default]
    Circle,
    RoundedRect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WebcamPosition {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
    /// Centre of the bubble as a fraction of the region, from the top left.
    Free {
        x: f32,
        y: f32,
    },
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Webcam {
    /// Where the bubble goes inside a recording of this size.
    pub fn frame(&self, width: u32, height: u32) -> Region {
        const PADDING: i32 = 12;
        let (w, h) = (width as i32, height as i32);
        let room = (w.min(h) - 2 * PADDING).max(2);
        let side = (self.size.clamp(2, 4096) as i32).min(room);
        let (right, bottom) = (w - side - PADDING, h - side - PADDING);
        let (x, y) = match self.position {
            WebcamPosition::TopLeft => (PADDING, PADDING),
            WebcamPosition::TopRight => (right, PADDING),
            WebcamPosition::BottomLeft => (PADDING, bottom),
            WebcamPosition::BottomRight => (right, bottom),
            WebcamPosition::Free { x, y } => (
                (x * width as f32) as i32 - side / 2,
                (y * height as f32) as i32 - side / 2,
            ),
        };
        let inside = |value: i32, last: i32, length: i32| {
            if last < PADDING {
                ((length - side) / 2).max(0)
            } else {
                value.clamp(PADDING, last)
            }
        };
        Region {
            x: inside(x, right, w),
            y: inside(y, bottom, h),
            width: side as u32,
            height: side as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_uses_defaults() {
        let config: Config = serde_json::from_str(
            r#"{"fps":60,"webcam":{"shape":"roundedRect","position":{"free":{"x":0.5,"y":0.5}}}}"#,
        )
        .unwrap();
        assert_eq!(config.fps, 60);
        assert!(!config.record_shortcuts && !config.microphone && !config.system_audio);
        assert_eq!(
            config.webcam.as_ref().unwrap().shape,
            WebcamShape::RoundedRect
        );
        let text = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn bitrate_stays_in_range() {
        assert_eq!(Quality::High.bitrate(100, 100, 30), 10_000_000);
        assert_eq!(Quality::High.bitrate(3840, 2160, 120), 80_000_000);
        assert_eq!(Quality::Medium.bitrate(1920, 1080, 30), 13_685_760);
    }

    #[test]
    fn webcam_always_fits() {
        for position in [
            WebcamPosition::TopLeft,
            WebcamPosition::BottomRight,
            WebcamPosition::Free { x: 9.0, y: -3.0 },
        ] {
            for (w, h) in [(2, 2), (30, 200), (1920, 1080)] {
                let camera = Webcam {
                    position,
                    ..Default::default()
                };
                let frame = camera.frame(w, h);
                assert!(frame.x >= 0 && frame.y >= 0, "{frame:?}");
                assert!(frame.x as u32 + frame.width <= w, "{frame:?} in {w}x{h}");
                assert!(frame.y as u32 + frame.height <= h, "{frame:?} in {w}x{h}");
            }
        }
    }
}
