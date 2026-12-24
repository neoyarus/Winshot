//! The editable project. The JSON matches the C# Studio's `.project.json` files, so projects
//! saved by earlier Winshot versions still open.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use uuid::Uuid;

pub type Id = Uuid;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

impl Default for Point {
    fn default() -> Self {
        Self::new(0.5, 0.5)
    }
}

impl Serialize for Point {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [self.x, self.y].serialize(s)
    }
}

impl<'de> Deserialize<'de> for Point {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let [x, y] = <[f64; 2]>::deserialize(d)?;
        Ok(Self { x, y })
    }
}

/// A rectangle, normally in 0..1 coordinates of the uncropped recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const UNIT: Self = Self::new(0.0, 0.0, 1.0, 1.0);

    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    /// Clamps the rectangle into the unit square with at least `minimum` on each side.
    pub fn normalized(self, minimum: f64) -> Self {
        if ![self.x, self.y, self.w, self.h]
            .iter()
            .all(|v| v.is_finite())
        {
            return Self::UNIT;
        }
        let x = self.x.clamp(0.0, 1.0 - minimum);
        let y = self.y.clamp(0.0, 1.0 - minimum);
        Self::new(
            x,
            y,
            self.w.max(minimum).min(1.0 - x),
            self.h.max(minimum).min(1.0 - y),
        )
    }
}

impl Default for Rect {
    fn default() -> Self {
        Self::UNIT
    }
}

impl Serialize for Rect {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [[self.x, self.y], [self.w, self.h]].serialize(s)
    }
}

impl<'de> Deserialize<'de> for Rect {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let [[x, y], [w, h]] = <[[f64; 2]; 2]>::deserialize(d)?;
        Ok(Self { x, y, w, h })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Self {
        Self { r, g, b, a }
    }
}

impl Default for Rgba {
    fn default() -> Self {
        Self::BLACK
    }
}

macro_rules! choices {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $label:literal),+ $(,)? } default $default:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
        }

        impl Default for $name {
            fn default() -> Self { Self::$default }
        }
    };
}

choices!(Aspect {
    Auto => "Auto", Wide16x9 => "16:9", Vertical9x16 => "9:16", Square => "1:1",
    Classic4x3 => "4:3", Portrait3x4 => "3:4", Portrait4x5 => "4:5", Wide16x10 => "16:10",
} default Auto);

choices!(BackgroundKind {
    Gradient => "Gradient", Wallpaper => "Wallpaper", Color => "Color", Image => "Image",
} default Gradient);

choices!(CursorAppearance { System => "Windows", Dot => "Dot", Ring => "Ring" } default System);

choices!(ClickEffect {
    None => "None", Ripple => "Ripple", Spotlight => "Spotlight", Ring => "Ring",
} default Ripple);

choices!(ZoomTransition { Gentle => "Gentle", Smooth => "Smooth", Snappy => "Snappy" } default Smooth);

choices!(CameraShape {
    Circle => "Circle", RoundedSquare => "Square", RoundedRect => "Wide", Vertical => "Tall",
} default Circle);

choices!(CensorStyle { Blur => "Blur", Pixelate => "Pixelate", Solid => "Solid" } default Blur);

choices!(TextBackground { None => "None", Solid => "Box", Rounded => "Pill" } default None);

choices!(TextAlignment { Left => "Left", Center => "Center", Right => "Right" } default Center);

choices!(
    /// One of nine anchors for an overlay, in row order.
    Position {
        TopLeft => "Top left", TopCenter => "Top", TopRight => "Top right",
        MiddleLeft => "Left", Center => "Center", MiddleRight => "Right",
        BottomLeft => "Bottom left", BottomCenter => "Bottom", BottomRight => "Bottom right",
    } default BottomCenter
);

impl Aspect {
    pub fn ratio(self) -> Option<f64> {
        Some(match self {
            Self::Auto => return None,
            Self::Wide16x9 => 16.0 / 9.0,
            Self::Vertical9x16 => 9.0 / 16.0,
            Self::Square => 1.0,
            Self::Classic4x3 => 4.0 / 3.0,
            Self::Portrait3x4 => 3.0 / 4.0,
            Self::Portrait4x5 => 4.0 / 5.0,
            Self::Wide16x10 => 16.0 / 10.0,
        })
    }
}

impl Position {
    pub fn anchor(self) -> Point {
        let i = self as usize;
        Point::new((i % 3) as f64 / 2.0, (i / 3) as f64 / 2.0)
    }
}

impl ZoomTransition {
    pub fn duration(self) -> f64 {
        match self {
            Self::Gentle => 1.2,
            Self::Smooth => 0.85,
            Self::Snappy => 0.5,
        }
    }
}

macro_rules! style {
    ($name:ident { $($field:ident: $ty:ty = $value:expr),+ $(,)? }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        pub struct $name { $(pub $field: $ty),+ }

        impl Default for $name {
            fn default() -> Self { Self { $($field: $value),+ } }
        }
    };
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackgroundStyle {
    pub kind: BackgroundKind,
    #[serde(rename = "gradientID")]
    pub gradient_id: String,
    pub color: Rgba,
    /// An absolute path for a wallpaper, or a file name inside the project directory for an image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_name: Option<String>,
    pub blur: f64,
}

impl Default for BackgroundStyle {
    fn default() -> Self {
        Self {
            kind: BackgroundKind::Gradient,
            gradient_id: "linear-0".into(),
            color: Rgba::new(0.11, 0.11, 0.13, 1.0),
            image_name: None,
            blur: 0.0,
        }
    }
}

style!(FrameStyle {
    enabled: bool = false,
    background: BackgroundStyle = BackgroundStyle::default(),
    aspect: Aspect = Aspect::Auto,
    padding: f64 = 0.08,
    corner_radius: f64 = 14.0,
    shadow: f64 = 0.6,
    border: bool = false,
});

impl FrameStyle {
    pub fn draws_background(&self) -> bool {
        self.enabled || self.aspect != Aspect::Auto
    }
}

style!(CursorStyle {
    show: bool = true,
    appearance: CursorAppearance = CursorAppearance::System,
    size: f64 = 1.4,
    smoothing: f64 = 0.5,
    hide_when_idle: bool = false,
    idle_delay: f64 = 2.0,
    hide_while_typing: bool = false,
    click_effect: ClickEffect = ClickEffect::Ripple,
    click_color: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.9),
    press_bounce: bool = true,
    motion_blur: f64 = 0.35,
    loop_to_start: bool = false,
    sway: f64 = 0.0,
});

style!(ZoomStyle {
    default_level: f64 = 1.8,
    transition: ZoomTransition = ZoomTransition::Smooth,
    connect_zooms: bool = true,
    motion_blur: f64 = 0.5,
    follow_dead_zone: f64 = 0.45,
});

style!(KeystrokeStyle {
    show: bool = true,
    shortcuts_only: bool = false,
    position: Position = Position::BottomCenter,
    size: f64 = 1.0,
    light_appearance: bool = false,
});

style!(CameraStyle {
    show: bool = true,
    shape: CameraShape = CameraShape::Circle,
    size: f64 = 0.24,
    position: Position = Position::BottomRight,
    mirror: bool = true,
    shrink_on_zoom: bool = true,
    shadow: bool = true,
    follows_recording: bool = false,
});

style!(CaptionStyle {
    show: bool = true,
    font_size: f64 = 44.0,
    position: Position = Position::BottomCenter,
    background: bool = true,
    max_words: usize = 7,
});

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Look {
    pub frame: FrameStyle,
    pub cursor: CursorStyle,
    pub zoom: ZoomStyle,
    pub keystrokes: KeystrokeStyle,
    pub camera: CameraStyle,
    pub captions: CaptionStyle,
}

style!(Zoom {
    id: Id = Uuid::new_v4(),
    start_time: f64 = 0.0,
    end_time: f64 = 0.0,
    zoom_level: f64 = 2.0,
    center: Point = Point::new(0.5, 0.5),
    fade_in: f64 = 0.35,
    fade_out: f64 = 0.35,
    follows_cursor: bool = false,
    is_automatic: bool = false,
});

style!(Censor {
    id: Id = Uuid::new_v4(),
    start_time: f64 = 0.0,
    end_time: f64 = 0.0,
    rect: Rect = Rect::new(0.35, 0.35, 0.3, 0.3),
    style: CensorStyle = CensorStyle::Blur,
    fade_in: f64 = 0.0,
    fade_out: f64 = 0.0,
});

style!(Text {
    id: Id = Uuid::new_v4(),
    start_time: f64 = 0.0,
    end_time: f64 = 0.0,
    rect: Rect = Rect::new(0.1, 0.78, 0.8, 0.14),
    text: String = String::new(),
    font_size: f64 = 48.0,
    bold: bool = true,
    italic: bool = false,
    font_family: String = "System".into(),
    text_color: Rgba = Rgba::WHITE,
    bg_style: TextBackground = TextBackground::Rounded,
    bg_color: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.7),
    outline_enabled: bool = false,
    outline_color: Rgba = Rgba::BLACK,
    outline_width: f64 = 2.0,
    alignment: TextAlignment = TextAlignment::Center,
    fade_in: f64 = 0.25,
    fade_out: f64 = 0.25,
});

style!(Cut {
    id: Id = Uuid::new_v4(),
    start_time: f64 = 0.0,
    end_time: f64 = 0.0,
});

style!(Speed {
    id: Id = Uuid::new_v4(),
    start_time: f64 = 0.0,
    end_time: f64 = 0.0,
    speed_factor: f64 = 2.0,
});

style!(Freeze {
    id: Id = Uuid::new_v4(),
    at_time: f64 = 0.0,
    hold_duration: f64 = 1.0,
});

style!(Caption {
    id: Id = Uuid::new_v4(),
    start_time: f64 = 0.0,
    end_time: f64 = 0.0,
    text: String = String::new(),
});

pub const MIN_ZOOM: f64 = 1.2;
pub const MAX_ZOOM: f64 = 5.0;
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 10.0;
pub const MIN_HOLD: f64 = 0.1;
pub const MAX_HOLD: f64 = 30.0;

/// The opacity of an effect that fades at both ends. A fade never takes more than half the effect.
pub fn fade_opacity(time: f64, start: f64, end: f64, fade_in: f64, fade_out: f64) -> f64 {
    if time < start || time >= end {
        return 0.0;
    }
    let half = (end - start) / 2.0;
    let ramp = |elapsed: f64, fade: f64| {
        let fade = fade.clamp(0.0, half);
        if fade <= 0.0 {
            1.0
        } else {
            (elapsed / fade).min(1.0)
        }
    };
    ramp(time - start, fade_in).min(ramp(end - time, fade_out))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Project {
    pub version: u32,
    pub source_duration: f64,
    pub trim_start: f64,
    pub trim_end: f64,
    pub muted: bool,
    pub crop: Rect,
    pub look: Look,
    #[serde(deserialize_with = "valid_items")]
    pub zooms: Vec<Zoom>,
    #[serde(deserialize_with = "valid_items")]
    pub censors: Vec<Censor>,
    #[serde(deserialize_with = "valid_items")]
    pub texts: Vec<Text>,
    #[serde(deserialize_with = "valid_items")]
    pub cuts: Vec<Cut>,
    #[serde(deserialize_with = "valid_items")]
    pub speeds: Vec<Speed>,
    #[serde(deserialize_with = "valid_items")]
    pub freezes: Vec<Freeze>,
    #[serde(deserialize_with = "valid_items")]
    pub captions: Vec<Caption>,
    /// A camera video the user chose. `None` uses the one recorded beside the video.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_path: Option<std::path::PathBuf>,
    /// Seconds into the recording at which the camera video starts.
    pub camera_offset: f64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            source_duration: 0.0,
            trim_start: 0.0,
            // Replaced by the duration in `sanitize` when the file does not say.
            trim_end: f64::MAX,
            muted: false,
            crop: Rect::UNIT,
            look: Look::default(),
            zooms: vec![],
            censors: vec![],
            texts: vec![],
            cuts: vec![],
            speeds: vec![],
            freezes: vec![],
            captions: vec![],
            camera_path: None,
            camera_offset: 0.0,
        }
    }
}

/// Keeps the segments that parse, so one damaged entry does not lose the whole project.
fn valid_items<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

fn limit(value: &mut f64, min: f64, max: f64, fallback: f64) {
    *value = if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    };
}

impl Project {
    pub fn new(duration: f64, look: Look) -> Self {
        Self {
            source_duration: duration,
            trim_end: duration,
            look,
            ..Self::default()
        }
    }

    /// True when the output would differ from the recording itself.
    pub fn has_edits(&self) -> bool {
        self.trim_start > 0.01
            || self.source_duration - self.trim_end > 0.01
            || self.muted
            || self.crop != Rect::UNIT
            || self.look.frame.draws_background()
            || !(self.zooms.is_empty()
                && self.censors.is_empty()
                && self.texts.is_empty()
                && self.cuts.is_empty()
                && self.speeds.is_empty()
                && self.freezes.is_empty()
                && self.captions.is_empty())
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut project: Self = serde_json::from_slice(bytes).ok()?;
        if !(project.source_duration > 0.0 && project.source_duration.is_finite()) {
            return None;
        }
        project.sanitize();
        Some(project)
    }

    pub fn encoded(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a project always serializes")
    }

    /// Brings every value into the range the renderer and the controls accept.
    pub fn sanitize(&mut self) {
        let duration = self.source_duration;
        limit(&mut self.trim_start, 0.0, duration, 0.0);
        limit(&mut self.trim_end, self.trim_start, duration, duration);
        if self.trim_end - self.trim_start < 0.1 {
            (self.trim_start, self.trim_end) = (0.0, duration);
        }
        self.crop = self.crop.normalized(0.05);
        limit(&mut self.camera_offset, -3600.0, 3600.0, 0.0);

        let look = &mut self.look;
        limit(&mut look.frame.padding, 0.0, 0.35, 0.08);
        limit(&mut look.frame.corner_radius, 0.0, 64.0, 14.0);
        limit(&mut look.frame.shadow, 0.0, 1.0, 0.6);
        limit(&mut look.frame.background.blur, 0.0, 1.0, 0.0);
        limit(&mut look.cursor.size, 0.5, 4.0, 1.4);
        limit(&mut look.cursor.smoothing, 0.0, 1.0, 0.5);
        limit(&mut look.cursor.idle_delay, 0.5, 10.0, 2.0);
        limit(&mut look.cursor.motion_blur, 0.0, 1.0, 0.35);
        limit(&mut look.cursor.sway, 0.0, 1.0, 0.0);
        limit(&mut look.zoom.default_level, MIN_ZOOM, MAX_ZOOM, 1.8);
        limit(&mut look.zoom.motion_blur, 0.0, 1.0, 0.5);
        limit(&mut look.zoom.follow_dead_zone, 0.1, 0.9, 0.45);
        limit(&mut look.keystrokes.size, 0.5, 2.5, 1.0);
        limit(&mut look.camera.size, 0.08, 0.6, 0.24);
        limit(&mut look.captions.font_size, 16.0, 120.0, 44.0);
        look.captions.max_words = look.captions.max_words.clamp(2, 20);

        let range = |start: &mut f64, end: &mut f64| {
            let valid = start.is_finite()
                && end.is_finite()
                && *start >= 0.0
                && *end > *start
                && *start < duration;
            *end = end.min(duration);
            valid
        };
        self.zooms
            .retain_mut(|z| range(&mut z.start_time, &mut z.end_time));
        self.censors
            .retain_mut(|c| range(&mut c.start_time, &mut c.end_time));
        self.texts
            .retain_mut(|t| range(&mut t.start_time, &mut t.end_time));
        self.cuts
            .retain_mut(|c| range(&mut c.start_time, &mut c.end_time));
        self.speeds
            .retain_mut(|s| range(&mut s.start_time, &mut s.end_time));
        self.captions
            .retain_mut(|c| range(&mut c.start_time, &mut c.end_time));
        self.freezes
            .retain(|f| f.at_time.is_finite() && f.at_time >= 0.0 && f.at_time < duration);

        for zoom in &mut self.zooms {
            limit(&mut zoom.zoom_level, MIN_ZOOM, MAX_ZOOM, 2.0);
            limit(&mut zoom.center.x, 0.0, 1.0, 0.5);
            limit(&mut zoom.center.y, 0.0, 1.0, 0.5);
            limit(&mut zoom.fade_in, 0.0, 10.0, 0.35);
            limit(&mut zoom.fade_out, 0.0, 10.0, 0.35);
        }
        for censor in &mut self.censors {
            censor.rect = censor.rect.normalized(0.02);
        }
        for text in &mut self.texts {
            text.rect = text.rect.normalized(0.04);
            limit(&mut text.font_size, 6.0, 400.0, 48.0);
            limit(&mut text.outline_width, 0.0, 40.0, 2.0);
        }
        for speed in &mut self.speeds {
            limit(&mut speed.speed_factor, MIN_SPEED, MAX_SPEED, 2.0);
        }
        for freeze in &mut self.freezes {
            limit(&mut freeze.hold_duration, MIN_HOLD, MAX_HOLD, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_from_the_csharp_studio_open_and_survive_a_round_trip() {
        let json = br#"{"captions":[{"endTime":2,"id":"5b3f7e8a-0f0e-4f6f-9c55-2f6d3a4b5c6d","startTime":1,"text":"Hi"}],
            "crop":[[0.1,0.2],[0.5,0.6]],"look":{"frame":{"aspect":"wide16x9","enabled":true,
            "background":{"gradientID":"mesh-3","kind":"gradient","color":{"a":1,"b":0.2,"g":0.3,"r":0.4}}},
            "camera":{"followsRecording":true,"position":"topLeft"}},
            "sourceDuration":10,"trimEnd":9,"trimStart":1,"version":1,
            "zooms":[{"center":[0.2,0.3],"startTime":2,"endTime":4,"zoomLevel":9},{"center":"broken"}],
            "speeds":[{"startTime":50,"endTime":60,"speedFactor":2}]}"#;
        let project = Project::decode(json).unwrap();
        assert_eq!(project.crop, Rect::new(0.1, 0.2, 0.5, 0.6));
        assert_eq!(project.look.frame.aspect, Aspect::Wide16x9);
        assert_eq!(project.look.frame.background.gradient_id, "mesh-3");
        assert_eq!(project.look.camera.position, Position::TopLeft);
        assert!(project.look.camera.follows_recording);
        assert_eq!(project.zooms.len(), 1, "the damaged zoom is dropped");
        assert_eq!(project.zooms[0].zoom_level, MAX_ZOOM);
        assert!(
            project.speeds.is_empty(),
            "a segment past the end is dropped"
        );
        assert_eq!(Project::decode(&project.encoded()).unwrap(), project);
    }

    #[test]
    fn a_missing_trim_end_means_the_whole_recording() {
        let project = Project::decode(br#"{"sourceDuration":4}"#).unwrap();
        assert_eq!((project.trim_start, project.trim_end), (0.0, 4.0));
        assert!(!project.look.camera.follows_recording);
        assert!(!project.has_edits());
        assert!(Project::decode(b"{}").is_none());
        assert!(Project::decode(b"not json").is_none());
    }

    #[test]
    fn fades_never_overlap() {
        assert_eq!(fade_opacity(0.0, 0.0, 1.0, 0.0, 0.0), 1.0);
        assert_eq!(fade_opacity(1.0, 0.0, 1.0, 0.0, 0.0), 0.0);
        assert!((fade_opacity(0.5, 0.0, 1.0, 5.0, 5.0) - 1.0).abs() < 1e-9);
        assert!((fade_opacity(0.25, 0.0, 1.0, 0.5, 0.0) - 0.5).abs() < 1e-9);
    }
}
