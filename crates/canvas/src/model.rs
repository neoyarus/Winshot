//! The annotation model. Raw enum values are persisted in annotation JSON, so they are never renumbered.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::color::Color;
use crate::geom::{Pt, Rect, flatten_curve, pt};
use crate::measure::MeasureCalibration;
pub use crate::picture::Picture;

macro_rules! raw_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $variant:ident = $value:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(i32)]
        pub enum $name { $($(#[$doc])* $variant = $value),+ }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_i32(*self as i32)
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let raw = i64::deserialize(d)?;
                Self::from_raw(raw).ok_or_else(|| serde::de::Error::custom("unknown value"))
            }
        }
        impl Default for $name {
            fn default() -> Self {
                Self::ALL[0]
            }
        }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn from_raw(raw: i64) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| *v as i64 == raw)
            }
        }
    };
}

raw_enum!(Tool {
    Pencil = 0,
    Line = 1,
    Arrow = 2,
    Rectangle = 3,
    FilledRectangle = 4,
    Ellipse = 5,
    Marker = 6,
    Text = 7,
    Number = 8,
    /// Censor. The effect is in [`Annotation::censor_mode`].
    Pixelate = 9,
    Blur = 10,
    Measure = 11,
    Loupe = 12,
    Select = 13,
    TranslateOverlay = 14,
    Crop = 15,
    ColorSampler = 16,
    Stamp = 17,
    /// Spotlight: dims everything outside the drawn rectangles.
    Highlight = 18,
});
raw_enum!(LineStyle { Solid = 0, Dashed = 1, Dotted = 2 });
raw_enum!(RectFill { Stroke = 0, StrokeAndFill = 1, Fill = 2 });
raw_enum!(NumberFormat { Decimal = 0, Roman = 1, Alpha = 2, AlphaLower = 3 });
raw_enum!(CensorMode { Pixelate = 0, Blur = 1, Solid = 2, Erase = 3 });
raw_enum!(ArrowStyle { Single = 0, Thick = 1, Double = 2, Open = 3, Tail = 4, Sketchy = 5 });
raw_enum!(
    /// Numbered as the C# app stores it.
    TextAlign { Left = 0, Right = 1, Center = 2, Justify = 3 }
);

impl Tool {
    pub fn is_censor(self) -> bool {
        matches!(self, Tool::Pixelate | Tool::Blur)
    }
    /// Tools edited by their end points instead of a box.
    pub(crate) fn has_waypoints(self) -> bool {
        matches!(self, Tool::Line | Tool::Arrow | Tool::Measure | Tool::Number)
    }
}

impl NumberFormat {
    pub fn format(self, n: i32) -> String {
        match self {
            NumberFormat::Decimal => n.to_string(),
            NumberFormat::Roman => {
                const VALUES: [(i32, &str); 13] = [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ];
                let mut rest = n.clamp(1, 3999);
                let mut out = String::new();
                for (value, numeral) in VALUES {
                    while rest >= value {
                        out += numeral;
                        rest -= value;
                    }
                }
                out
            }
            NumberFormat::Alpha | NumberFormat::AlphaLower => {
                let base = if self == NumberFormat::Alpha { b'A' } else { b'a' };
                ((base + ((n.max(1) - 1) % 26) as u8) as char).to_string()
            }
        }
    }
}

/// The look of a stretch of text. `None` falls back to the annotation's own font, size or color.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextStyle {
    pub font_family: Option<Arc<str>>,
    pub font_size: Option<f64>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub color: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub style: TextStyle,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichText {
    pub runs: Vec<TextRun>,
    pub align: TextAlign,
}

impl RichText {
    pub fn plain(text: impl Into<String>, style: TextStyle, align: TextAlign) -> Self {
        RichText { runs: vec![TextRun { text: text.into(), style }], align }
    }
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub(crate) id: u64,
    /// Unrecognized layer metadata from a newer writer. Copies and undo steps share it.
    pub(crate) extra_fields: Option<Arc<serde_json::Map<String, serde_json::Value>>>,
    pub tool: Tool,
    pub start: Pt,
    pub end: Pt,
    pub color: Color,
    pub stroke_width: f64,
    pub line_style: LineStyle,
    /// Outline drawn around lines, arrows, shapes and numbers; the ring color of a loupe.
    pub outline_color: Option<Color>,
    /// Clockwise, in radians.
    pub rotation: f64,

    /// Freehand points of the pencil and marker.
    pub points: Option<Vec<Pt>>,
    pub pressures: Option<Vec<f64>>,
    /// Bends a two-point line or arrow.
    pub control: Option<Pt>,
    /// Waypoints of a line or arrow with more than two of them, ends included.
    pub anchors: Option<Vec<Pt>>,
    pub arrow_style: ArrowStyle,
    pub arrow_reversed: bool,
    /// Keeps a hand-drawn arrow's wobble the same every time it is drawn.
    pub random_seed: u32,

    pub fill: RectFill,
    pub corner_radius: f64,
    pub is_rounded: bool,

    pub text: Option<String>,
    pub rich_text: Option<RichText>,
    /// Only kept for saved text that has no text content of its own.
    pub text_image: Option<Picture>,
    pub text_rect: Option<Rect>,
    pub font_family: Option<Arc<str>>,
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub align: TextAlign,
    pub text_background: Option<Color>,
    pub text_outline: Option<Color>,
    pub text_stroke: Option<Color>,

    pub number: Option<i32>,
    pub number_format: NumberFormat,

    pub stamp: Option<Picture>,
    /// An added picture (paste, add capture) rather than a stamp. These lie under the censors.
    pub is_image_layer: bool,

    pub censor_mode: CensorMode,
    /// The censor's finished pixels, so the covered ones are never needed again.
    pub baked: Option<Picture>,

    pub loupe_magnification: f64,
    /// The magnified place, when the lens was dragged away from it.
    pub loupe_source: Option<Rect>,
    pub loupe_outline: bool,

    pub measure_in_points: bool,
    pub calibration: Option<MeasureCalibration>,

    pub dim_opacity: f64,
    pub group: Option<String>,
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn next_seed() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::hash::RandomState::new().build_hasher();
    hasher.write_u64(next_id());
    (hasher.finish() as u32).max(1)
}

impl Annotation {
    pub const DEFAULT_DIM: f64 = 0.55;

    pub fn new(tool: Tool, start: Pt, end: Pt, color: Color, stroke_width: f64) -> Self {
        Annotation {
            id: next_id(),
            extra_fields: None,
            tool,
            start,
            end,
            color,
            stroke_width,
            line_style: LineStyle::Solid,
            outline_color: None,
            rotation: 0.0,
            points: None,
            pressures: None,
            control: None,
            anchors: None,
            arrow_style: ArrowStyle::Single,
            arrow_reversed: false,
            random_seed: next_seed(),
            fill: RectFill::Stroke,
            corner_radius: 0.0,
            is_rounded: false,
            text: None,
            rich_text: None,
            text_image: None,
            text_rect: None,
            font_family: None,
            font_size: 20.0,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            align: TextAlign::Left,
            text_background: None,
            text_outline: None,
            text_stroke: None,
            number: None,
            number_format: NumberFormat::Decimal,
            stamp: None,
            is_image_layer: false,
            censor_mode: CensorMode::Pixelate,
            baked: None,
            loupe_magnification: 2.0,
            loupe_source: None,
            loupe_outline: false,
            measure_in_points: false,
            calibration: None,
            dim_opacity: Self::DEFAULT_DIM,
            group: None,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// A copy that counts as a different annotation.
    pub fn duplicate(&self) -> Self {
        Annotation { id: next_id(), ..self.clone() }
    }

    pub fn is_movable(&self) -> bool {
        !matches!(self.tool, Tool::Select | Tool::TranslateOverlay)
    }

    pub fn supports_rotation(&self) -> bool {
        matches!(
            self.tool,
            Tool::Rectangle | Tool::FilledRectangle | Tool::Ellipse | Tool::Stamp | Tool::Text | Tool::Number
        )
    }

    pub fn waypoints(&self) -> Vec<Pt> {
        match &self.anchors {
            Some(a) if a.len() >= 2 => a.clone(),
            _ => vec![self.start, self.end],
        }
    }

    /// The bend control applies only while there are no extra waypoints.
    pub(crate) fn bend(&self) -> Option<Pt> {
        self.control.filter(|_| self.anchors.as_ref().is_none_or(|a| a.len() < 3))
    }

    pub fn effective_censor(&self) -> CensorMode {
        if self.tool == Tool::Blur { CensorMode::Blur } else { self.censor_mode }
    }

    pub fn bounds(&self) -> Rect {
        if self.tool == Tool::Number {
            return Rect::around(self.start, self.number_radius())
                .union(Rect::around(self.end, self.stroke_width.max(2.0)));
        }
        let mut r = Rect::from_points(self.start, self.end);
        for p in self.anchors.iter().flatten().chain(&self.control) {
            r = r.union_pt(*p);
        }
        r
    }

    pub(crate) fn number_radius(&self) -> f64 {
        8.0 + self.stroke_width * 3.0
    }

    pub(crate) fn stroke_reach(&self) -> f64 {
        if self.tool == Tool::Marker { self.stroke_width * 6.0 } else { self.stroke_width }
    }

    pub fn loupe_lens(&self) -> Rect {
        let b = self.bounds();
        Rect::around(b.center(), b.w.min(b.h) / 2.0)
    }

    /// The square the lens magnifies.
    pub fn loupe_sample(&self) -> Rect {
        let lens = self.loupe_lens();
        let center = self.loupe_source.map_or(lens.center(), Rect::center);
        Rect::around(center, lens.w / self.loupe_magnification.max(1.1) / 2.0)
    }

    pub(crate) fn sync_loupe_source(&mut self) {
        if self.loupe_source.is_some() {
            self.loupe_source = Some(self.loupe_sample());
        }
    }

    /// Everything the annotation can paint on, rotation and decorations included. May be larger than needed.
    pub fn visual_bounds(&self) -> Rect {
        let b = self.bounds();
        let outline = if self.outline_color.is_some() { 3.0 } else { 0.0 };
        let r = match self.tool {
            Tool::Pencil | Tool::Marker => {
                let points = self.points.as_deref().unwrap_or_default();
                let Some(first) = points.first() else { return Rect::default() };
                points
                    .iter()
                    .fold(Rect::new(first.x, first.y, 0.0, 0.0), |r, p| r.union_pt(*p))
                    .expand(self.stroke_reach() / 2.0 + 1.0)
            }
            Tool::Line | Tool::Arrow => {
                let head = match self.tool {
                    Tool::Arrow => (self.stroke_width * 6.0).max(26.0),
                    _ => self.stroke_width / 2.0 + 1.0,
                };
                flatten_curve(&self.waypoints(), self.bend())
                    .iter()
                    .fold(b, |r, p| r.union_pt(*p))
                    .expand(head + outline)
            }
            Tool::Loupe => {
                let lens = self.loupe_lens().expand(34.0);
                self.loupe_source.map_or(lens, |s| lens.union(s.expand(4.0)))
            }
            // The label is short: digits, a unit and two sides.
            Tool::Measure => b.expand2(130.0, 40.0),
            Tool::Text => self.text_rect.unwrap_or(b).expand(6.0),
            Tool::Number => b.expand(outline + 1.0),
            _ => b.expand(self.stroke_width / 2.0 + outline + 2.0),
        };
        if self.supports_rotation() && self.rotation != 0.0 {
            // Rotation is about the center of `bounds`, which decorations are symmetric around.
            let c = b.center();
            let p = r.corners().map(|p| p.rotated_about(c, self.rotation));
            return p.iter().fold(Rect::from_points(p[0], p[0]), |r, p| r.union_pt(*p));
        }
        r
    }

    pub fn translate(&mut self, d: Pt) {
        self.start += d;
        self.end += d;
        for p in self.points.iter_mut().flatten().chain(self.anchors.iter_mut().flatten()).chain(&mut self.control) {
            *p += d;
        }
        self.text_rect = self.text_rect.map(|r| r.offset(d));
        // A rooted loupe keeps sampling the same place while its lens moves.
    }

    /// Runs `f` over every coordinate, including the loupe's root.
    pub(crate) fn map_points(&mut self, f: impl Fn(Pt) -> Pt) {
        self.start = f(self.start);
        self.end = f(self.end);
        for p in self.points.iter_mut().flatten().chain(self.anchors.iter_mut().flatten()).chain(&mut self.control) {
            *p = f(*p);
        }
        let rect = |r: Rect| Rect::from_points(f(r.min()), f(r.max()));
        self.text_rect = self.text_rect.map(rect);
        self.loupe_source = self.loupe_source.map(rect);
    }

    /// Stretches the geometry so its bounds become `next`.
    pub(crate) fn fit_to(&mut self, next: Rect) {
        let prior = self.bounds();
        let root = self.loupe_source;
        self.map_points(|p| {
            pt(
                next.x + (p.x - prior.x) * next.w / prior.w.max(1.0),
                next.y + (p.y - prior.y) * next.h / prior.h.max(1.0),
            )
        });
        self.loupe_source = root;
        if self.tool == Tool::Text {
            self.text_rect = Some(next);
        }
        self.sync_loupe_source();
    }

    pub fn hit_test(&self, p: Pt, threshold: f64) -> bool {
        let b = self.bounds();
        let p = if self.rotation != 0.0 && self.supports_rotation() {
            p.rotated_about(b.center(), -self.rotation)
        } else {
            p
        };
        match self.tool {
            Tool::Pencil | Tool::Marker => {
                let reach = threshold.max(self.stroke_reach() / 2.0);
                match self.points.as_deref() {
                    Some([only]) => (p - *only).len() < reach,
                    Some(points) => points.windows(2).any(|w| p.distance_to_segment(w[0], w[1]) < reach),
                    None => false,
                }
            }
            Tool::Arrow | Tool::Line | Tool::Measure => {
                let mut threshold = threshold;
                if self.tool == Tool::Arrow && self.arrow_style == ArrowStyle::Thick {
                    let scale = ((self.end - self.start).len() / 120.0).clamp(0.2, 1.0);
                    threshold = threshold.max((self.stroke_width * 1.5).max(4.0) * scale + 4.0);
                } else {
                    threshold = threshold.max(self.stroke_width / 2.0);
                }
                flatten_curve(&self.waypoints(), self.bend())
                    .windows(2)
                    .any(|w| p.distance_to_segment(w[0], w[1]) < threshold)
            }
            Tool::Rectangle | Tool::FilledRectangle => {
                b.expand(threshold).contains(p)
                    && (self.tool == Tool::FilledRectangle
                        || self.fill != RectFill::Stroke
                        || b.w < 2.0 * threshold
                        || b.h < 2.0 * threshold
                        || !b.expand(-threshold).contains(p))
            }
            Tool::Ellipse | Tool::Loupe => {
                if !b.has_area() {
                    return false;
                }
                let d = p - b.center();
                let (rx, ry) = (b.w / 2.0, b.h / 2.0);
                let normalized = (d.x / rx).powi(2) + (d.y / ry).powi(2);
                let tolerance = threshold / rx.min(ry);
                if self.tool == Tool::Ellipse {
                    return match self.fill {
                        RectFill::Stroke => (normalized - 1.0).abs() < tolerance * 2.0,
                        _ => normalized <= 1.0 + tolerance,
                    };
                }
                normalized <= (1.0 + tolerance).powi(2)
                    || self
                        .loupe_source
                        .is_some_and(|s| s.has_area() && (p - s.center()).len() <= s.w.min(s.h) / 2.0 + threshold)
            }
            Tool::Text => self.text_rect.unwrap_or(b).expand(threshold).contains(p),
            Tool::Number => {
                (p - self.start).len() < self.number_radius() + threshold
                    || (self.end - self.start).len() > 4.0
                        && p.distance_to_segment(self.start, self.end) < threshold.max(self.stroke_width * 2.0)
            }
            Tool::Stamp | Tool::Pixelate | Tool::Blur | Tool::Highlight => b.expand(threshold).contains(p),
            _ => false,
        }
    }

    /// Inserts a waypoint on the segment nearest to `p`.
    pub(crate) fn add_anchor(&mut self, p: Pt) {
        let mut points = self.waypoints();
        let mut best = (f64::INFINITY, 1, p);
        for i in 1..points.len() {
            let (start, d) = (points[i - 1], points[i] - points[i - 1]);
            let f = if d.len_sq() < 0.001 { 0.5 } else { (p - start).dot(d) / d.len_sq() };
            let distance = (start + d * f.clamp(0.0, 1.0) - p).len_sq();
            if distance < best.0 {
                best = (distance, i, start + d * f.clamp(0.05, 0.95));
            }
        }
        points.insert(best.1, best.2);
        self.anchors = Some(points);
        self.control = None;
    }

    pub fn default_text_style(&self) -> TextStyle {
        TextStyle {
            font_family: self.font_family.clone(),
            font_size: Some(self.font_size),
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strikethrough: self.strikethrough,
            color: Some(self.color),
        }
    }

    /// The text to draw, from either the styled runs or the plain text.
    pub(crate) fn has_text(&self) -> bool {
        self.rich_text.is_some() || self.text.as_ref().is_some_and(|s| !s.is_empty())
    }

    pub(crate) fn styled_text(&self) -> Option<RichText> {
        self.rich_text.clone().or_else(|| {
            let text = self.text.as_deref().filter(|t| !t.is_empty())?;
            Some(RichText::plain(text, self.default_text_style(), self.align))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(tool: Tool, from: (f64, f64), to: (f64, f64)) -> Annotation {
        Annotation::new(tool, pt(from.0, from.1), pt(to.0, to.1), Color::RED, 4.0)
    }

    #[test]
    fn hits_follow_the_drawn_curve() {
        let mut bent = make(Tool::Line, (0.0, 0.0), (100.0, 0.0));
        bent.control = Some(pt(50.0, 100.0));
        assert_eq!(bent.bounds(), Rect::new(0.0, 0.0, 100.0, 100.0));
        assert!(bent.hit_test(pt(50.0, 74.0), 8.0) && !bent.hit_test(pt(50.0, 50.0), 8.0));
        let mut arrow = make(Tool::Arrow, (0.0, 0.0), (100.0, 100.0));
        arrow.add_anchor(pt(60.0, 40.0));
        assert_eq!(arrow.anchors.as_ref().unwrap()[1], pt(50.0, 50.0));
        arrow.anchors.as_mut().unwrap()[1] = pt(100.0, 0.0);
        assert!(arrow.hit_test(pt(50.0, -8.0), 8.0) && !arrow.hit_test(pt(40.0, 60.0), 8.0));
    }

    #[test]
    fn hollow_shapes_let_clicks_through_and_turn_clockwise() {
        let mut r = make(Tool::Rectangle, (130.0, 80.0), (50.0, 60.0));
        assert!(r.hit_test(pt(50.0, 70.0), 2.0) && !r.hit_test(pt(90.0, 70.0), 2.0));
        r.rotation = std::f64::consts::FRAC_PI_2;
        assert!(r.hit_test(pt(90.0, 30.0), 2.0) && !r.hit_test(pt(50.0, 70.0), 2.0));
        r.fill = RectFill::Fill;
        assert!(r.hit_test(pt(90.0, 70.0), 2.0));
        let e = make(Tool::Ellipse, (0.0, 0.0), (200.0, 100.0));
        assert!(e.hit_test(pt(100.0, 100.0), 8.0));
        assert!(!e.hit_test(pt(2.0, 98.0), 8.0) && !e.hit_test(pt(100.0, 50.0), 8.0));
        let n = make(Tool::Number, (30.0, 30.0), (150.0, 80.0));
        assert!(n.hit_test(pt(115.0, 65.0), 2.0) && !n.hit_test(pt(140.0, 25.0), 2.0));
    }

    #[test]
    fn a_loupe_moves_without_its_root() {
        let mut a = make(Tool::Loupe, (0.0, 20.0), (80.0, 80.0));
        a.loupe_source = Some(Rect::new(120.0, 100.0, 30.0, 30.0));
        assert_eq!(a.loupe_lens(), Rect::new(10.0, 20.0, 60.0, 60.0));
        a.translate(pt(15.0, 20.0));
        a.loupe_magnification = 3.0;
        a.sync_loupe_source();
        assert_eq!((a.start, a.loupe_source), (pt(15.0, 40.0), Some(Rect::new(125.0, 105.0, 20.0, 20.0))));
        assert!(a.hit_test(pt(135.0, 115.0), 8.0));
    }

    #[test]
    fn numbers_count_in_every_format() {
        let format = |f: NumberFormat| [1, 14, 27].map(|n| f.format(n));
        assert_eq!(format(NumberFormat::Decimal), ["1", "14", "27"]);
        assert_eq!(format(NumberFormat::Roman), ["I", "XIV", "XXVII"]);
        assert_eq!(format(NumberFormat::Alpha), ["A", "N", "A"]);
        assert_eq!(format(NumberFormat::AlphaLower), ["a", "n", "a"]);
    }
}
