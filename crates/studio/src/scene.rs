//! Where things sit on the output canvas, and how the camera moves over it.

use crate::model::{CameraShape, CameraStyle, FrameStyle, Point, Rect, Zoom, ZoomStyle};
use crate::telemetry::{CameraTrack, CursorTrack, Telemetry, damped};

pub const MAX_DIMENSION: f64 = 4096.0;

/// The output canvas and the place of the recording on it, in output pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub content: (f64, f64),
    pub crop: Rect,
    pub width: f64,
    pub height: f64,
    pub video: Rect,
    pub radius: f64,
    pub background: bool,
}

pub fn even(value: f64) -> f64 {
    ((value.round() as i64) / 2 * 2).max(2) as f64
}

impl Layout {
    pub fn new(content: (f64, f64), crop: Rect, frame: &FrameStyle, scale: f64) -> Self {
        let crop = crop.normalized(0.05);
        let (cw, ch) = (content.0 * crop.w, content.1 * crop.h);
        let margin = if frame.enabled {
            frame.padding * cw.min(ch)
        } else {
            0.0
        };
        let (mut width, mut height) = (cw + 2.0 * margin, ch + 2.0 * margin);
        if let Some(ratio) = frame.aspect.ratio() {
            if width / height < ratio {
                width = height * ratio;
            } else {
                height = width / ratio;
            }
        }
        let fit = scale * (MAX_DIMENSION / width.max(height)).min(1.0);
        let (w, h) = (even(width * fit), even(height * fit));
        let background = frame.draws_background();
        let mut video = Rect::new(0.0, 0.0, w, h);
        let mut radius = 0.0;
        if background {
            let k = (w / width).min(h / height);
            let (vw, vh) = (cw * k, ch * k);
            video = Rect::new((w - vw) / 2.0, (h - vh) / 2.0, vw, vh);
            if frame.enabled {
                radius = (frame.corner_radius * cw.min(ch) / 1080.0 * k).min(vw.min(vh) / 2.0);
            }
        }
        Self {
            content,
            crop,
            width: w,
            height: h,
            video,
            radius,
            background,
        }
    }

    pub fn short_side(&self) -> f64 {
        self.width.min(self.height)
    }

    /// Output pixels per recording pixel.
    pub fn content_scale(&self) -> f64 {
        self.video.w / (self.content.0 * self.crop.w)
    }

    pub fn canvas_point(&self, p: Point) -> Point {
        Point::new(
            self.video.x + (p.x - self.crop.x) / self.crop.w * self.video.w,
            self.video.y + (p.y - self.crop.y) / self.crop.h * self.video.h,
        )
    }

    /// Recording coordinates to 0..1 canvas coordinates.
    pub fn to_scene(self, p: Point) -> Point {
        let p = self.canvas_point(p);
        Point::new(p.x / self.width, p.y / self.height)
    }

    pub fn to_content(self, p: Point) -> Point {
        Point::new(
            self.crop.x + (p.x * self.width - self.video.x) / self.video.w * self.crop.w,
            self.crop.y + (p.y * self.height - self.video.y) / self.video.h * self.crop.h,
        )
    }

    pub fn canvas_rect(&self, r: Rect) -> Rect {
        let a = self.canvas_point(Point::new(r.x, r.y));
        let b = self.canvas_point(Point::new(r.right(), r.bottom()));
        Rect::new(a.x, a.y, b.x - a.x, b.y - a.y)
    }

    /// The camera bubble's rectangle in output pixels at a camera clip time.
    pub fn camera_rect(
        &self,
        style: &CameraStyle,
        zoom: f64,
        track: Option<&CameraTrack>,
        time: f64,
    ) -> Rect {
        let short = self.short_side();
        let aspect = match style.shape {
            CameraShape::RoundedRect => 16.0 / 9.0,
            CameraShape::Vertical => 3.0 / 4.0,
            _ => 1.0,
        };
        let shrink = if style.shrink_on_zoom && zoom > 1.001 {
            1.0 - 0.35 * ((zoom - 1.0) / 0.8).min(1.0)
        } else {
            1.0
        };
        if style.follows_recording
            && let Some(track) = track
        {
            let sample = track.at(time);
            // The recording uses the original video's shorter side. A crop
            // repositions the center and clamps the bubble inside the canvas.
            let content_short = self.content.0.min(self.content.1) * self.content_scale();
            let h = (sample.size * content_short * shrink).min(short);
            let w = (h * aspect).min(self.width);
            let center = self.canvas_point(sample.center);
            return Rect::new(
                (center.x - w / 2.).clamp(0., self.width - w),
                (center.y - h / 2.).clamp(0., self.height - h),
                w,
                h,
            );
        }
        let margin = short * 0.035;
        let h = style.size * short * shrink;
        let w = (h * aspect).min(self.width - 2.0 * margin);
        let anchor = style.position.anchor();
        Rect::new(
            margin + (self.width - w - 2.0 * margin) * anchor.x,
            margin + (self.height - h - 2.0 * margin) * anchor.y,
            w,
            h,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub zoom: f64,
    pub focus: Point,
}

impl Camera {
    pub const IDENTITY: Self = Self {
        zoom: 1.0,
        focus: Point::new(0.5, 0.5),
    };

    /// Keeps the view inside the canvas.
    pub fn clamp_focus(focus: Point, zoom: f64) -> Point {
        let half = 0.5 / zoom.max(1.0);
        Point::new(
            focus.x.clamp(half, 1.0 - half),
            focus.y.clamp(half, 1.0 - half),
        )
    }

    /// The scale and offset that map canvas pixels to output pixels.
    pub fn transform(&self, layout: &Layout) -> Transform {
        if self.zoom <= 1.0001 {
            return Transform {
                scale: 1.0,
                dx: 0.0,
                dy: 0.0,
            };
        }
        let focus = Self::clamp_focus(self.focus, self.zoom);
        Transform {
            scale: self.zoom,
            dx: layout.width * (0.5 - focus.x * self.zoom),
            dy: layout.height * (0.5 - focus.y * self.zoom),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub scale: f64,
    pub dx: f64,
    pub dy: f64,
}

impl Transform {
    pub fn point(&self, p: Point) -> Point {
        Point::new(p.x * self.scale + self.dx, p.y * self.scale + self.dy)
    }

    pub fn rect(&self, r: Rect) -> Rect {
        Rect::new(
            r.x * self.scale + self.dx,
            r.y * self.scale + self.dy,
            r.w * self.scale,
            r.h * self.scale,
        )
    }
}

struct Span {
    start: f64,
    interval: f64,
    samples: Vec<[f32; 3]>,
}

/// The sampled camera movement of a whole project.
#[derive(Default)]
pub struct CameraPath {
    spans: Vec<Span>,
}

const SAMPLE_RATE: f64 = 60.0;
/// Zooms closer together than this pan from one to the next instead of zooming out.
const CONNECT_GAP: f64 = 1.2;
const MINIMUM_BLEND: f64 = 0.6;

impl CameraPath {
    pub fn new(
        zooms: &[Zoom],
        layout: &Layout,
        cursor: Option<&CursorTrack>,
        style: &ZoomStyle,
    ) -> Self {
        let mut ordered: Vec<Zoom> = zooms
            .iter()
            .filter(|z| z.end_time > z.start_time)
            .cloned()
            .collect();
        ordered.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        let mut chains: Vec<Vec<Zoom>> = vec![];
        for mut zoom in ordered {
            let last_end = chains.last().and_then(|c| c.last()).map(|z| z.end_time);
            match last_end {
                Some(end) if style.connect_zooms && zoom.start_time - end <= CONNECT_GAP => {
                    chains.last_mut().unwrap().push(zoom);
                }
                Some(end) if zoom.end_time <= end => {}
                _ => {
                    zoom.start_time = zoom.start_time.max(last_end.unwrap_or(0.0));
                    chains.push(vec![zoom]);
                }
            }
        }
        Self {
            spans: chains
                .iter()
                .map(|chain| span(chain, layout, cursor, style.follow_dead_zone))
                .collect(),
        }
    }

    pub fn state(&self, time: f64) -> Camera {
        let Some(i) = self
            .spans
            .partition_point(|s| s.start <= time)
            .checked_sub(1)
        else {
            return Camera::IDENTITY;
        };
        let span = &self.spans[i];
        let f = (time - span.start) / span.interval;
        let i = f as usize;
        let (Some(a), Some(b)) = (span.samples.get(i), span.samples.get(i + 1)) else {
            return Camera::IDENTITY;
        };
        let at = |k: usize| a[k] as f64 + (b[k] - a[k]) as f64 * (f - i as f64);
        Camera {
            zoom: at(0),
            focus: Point::new(at(1), at(2)),
        }
    }
}

fn span(chain: &[Zoom], layout: &Layout, cursor: Option<&CursorTrack>, dead_zone: f64) -> Span {
    let start = chain[0].start_time;
    let end = chain[chain.len() - 1].end_time;
    let interval = (1.0 / SAMPLE_RATE).max((end - start) / 1_500_000.0);
    let count = (((end - start) / interval).ceil() as usize + 1).max(2);
    let mut focus = layout.to_scene(chain[0].center);
    let mut follow = focus;
    let (mut vx, mut vy) = (0.0, 0.0);
    let samples = (0..count)
        .map(|n| {
            let t = end.min(start + n as f64 * interval);
            let (level, index, gap) = zoom_level(t, chain);
            let active = &chain[if gap {
                (index + 1).min(chain.len() - 1)
            } else {
                index
            }];
            let zoom = level.max(1.0);
            let pointer = active
                .follows_cursor
                .then(|| cursor.and_then(|c| c.position(t)))
                .flatten();
            let (target, omega) = match pointer {
                Some(point) => {
                    let scene = layout.to_scene(point);
                    let zone = 0.5 / zoom * dead_zone;
                    if n == 0 || (scene.x - follow.x).abs() > zone {
                        follow.x = scene.x;
                    }
                    if n == 0 || (scene.y - follow.y).abs() > zone {
                        follow.y = scene.y;
                    }
                    (follow, 4.2)
                }
                None => {
                    follow = layout.to_scene(active.center);
                    (follow, 5.5)
                }
            };
            if n == 0 {
                focus = target;
            } else {
                (focus.x, vx) = damped(focus.x, vx, target.x, omega, interval);
                (focus.y, vy) = damped(focus.y, vy, target.y, omega, interval);
            }
            let clamped = Camera::clamp_focus(focus, zoom);
            if clamped.x != focus.x {
                vx = 0.0;
            }
            if clamped.y != focus.y {
                vy = 0.0;
            }
            focus = clamped;
            [zoom as f32, focus.x as f32, focus.y as f32]
        })
        .collect();
    Span {
        start,
        interval,
        samples,
    }
}

/// The zoom level at `time`, the active zoom, and whether the camera is already heading to the next.
fn zoom_level(time: f64, chain: &[Zoom]) -> (f64, usize, bool) {
    for i in 1..chain.len() {
        let (previous, next) = (&chain[i - 1], &chain[i]);
        let gap = (next.start_time - previous.end_time).max(0.0);
        let pad = ((MINIMUM_BLEND - gap) / 2.0).max(0.0);
        let (from, to) = (previous.end_time - pad, next.start_time + pad);
        if time < from || time >= to {
            continue;
        }
        let p = (time - from) / (to - from).max(0.0001);
        let level = previous.zoom_level + (next.zoom_level - previous.zoom_level) * smootherstep(p);
        return (level, i - 1, time >= previous.end_time || p >= 0.5);
    }
    let last = chain.len() - 1;
    let i = chain
        .iter()
        .position(|z| time <= z.end_time)
        .unwrap_or(last);
    let zoom = &chain[i];
    if time < zoom.start_time && i > 0 {
        return (chain[i - 1].zoom_level, i - 1, true);
    }
    let half = (zoom.end_time - zoom.start_time) / 2.0;
    let mut amount: f64 = 1.0;
    let ramp_in = zoom.fade_in.min(half);
    if i == 0 && ramp_in > 0.0 {
        amount = amount.min(smootherstep((time - zoom.start_time) / ramp_in));
    }
    let ramp_out = zoom.fade_out.min(half);
    if i == last && ramp_out > 0.0 {
        amount = amount.min(smootherstep((zoom.end_time - time) / ramp_out));
    }
    (1.0 + (zoom.zoom_level - 1.0) * amount, i, false)
}

pub fn smootherstep(value: f64) -> f64 {
    let t = value.clamp(0.0, 1.0);
    t * t * t * (t * (6.0 * t - 15.0) + 10.0)
}

/// Plans zooms around clicks and typing. Zooms the user made are left alone.
pub fn auto_zooms(
    telemetry: &Telemetry,
    track: &CursorTrack,
    range: (f64, f64),
    style: &ZoomStyle,
    avoid: &[(f64, f64)],
) -> Vec<Zoom> {
    let visible = |p: &Point| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y);
    let inside = |t: f64| t >= range.0 && t <= range.1;
    let mut events: Vec<(f64, Point)> = telemetry
        .clicks
        .iter()
        .filter(|c| inside(c.time) && visible(&c.at))
        .map(|c| (c.time, c.at))
        .collect();
    let mut last_key = f64::NEG_INFINITY;
    for key in telemetry.keys.iter().filter(|k| inside(k.time)) {
        if key.time - last_key > 0.8
            && let Some(p) = track.position(key.time).filter(visible)
        {
            events.push((key.time, p));
        }
        last_key = key.time;
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut plans: Vec<(f64, f64, Point, f64)> = vec![];
    for group in events.chunk_by(|a, b| b.0 - a.0 <= 2.4) {
        let (first, last) = (group[0], group[group.len() - 1]);
        let start = first.0 - 0.7;
        let end = (last.0 + 1.5).max(start + 2.0).min(range.1);
        let start = start.max(range.0);
        if end - start < 0.6 {
            continue;
        }
        if let Some(previous) = plans.last_mut()
            && start < previous.1
        {
            previous.1 = previous.1.max(end);
            continue;
        }
        let extent = |axis: fn(&Point) -> f64| {
            let values = group.iter().map(|e| axis(&e.1));
            values.clone().fold(f64::MIN, f64::max) - values.fold(f64::MAX, f64::min)
        };
        let spread = extent(|p| p.x).max(extent(|p| p.y)) + 0.18;
        plans.push((
            start,
            end,
            first.1,
            style.default_level.min((1.0 / spread).max(1.25)),
        ));
    }
    plans.retain(|p| !avoid.iter().any(|r| r.0 < p.1 && r.1 > p.0));
    let transition = style.transition.duration();
    plans
        .into_iter()
        .map(|(start_time, end_time, center, zoom_level)| Zoom {
            start_time,
            end_time,
            center,
            zoom_level,
            fade_in: transition,
            fade_out: transition * 0.85,
            follows_cursor: true,
            is_automatic: true,
            ..Zoom::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Aspect;
    use crate::telemetry::Click;

    fn zoom(start_time: f64, end_time: f64, x: f64) -> Zoom {
        Zoom {
            start_time,
            end_time,
            zoom_level: 2.0,
            center: Point::new(x, 0.5),
            ..Default::default()
        }
    }

    #[test]
    fn canvas_sizes_are_even_and_bounded() {
        let plain = Layout::new((1919.0, 1079.0), Rect::UNIT, &FrameStyle::default(), 1.0);
        assert_eq!(
            (plain.width, plain.height, plain.radius),
            (1918.0, 1078.0, 0.0)
        );
        let frame = FrameStyle {
            enabled: true,
            aspect: Aspect::Vertical9x16,
            ..Default::default()
        };
        let tall = Layout::new((1920.0, 1080.0), Rect::UNIT, &frame, 1.0);
        assert!((tall.width / tall.height - 9.0 / 16.0).abs() < 0.002);
        assert!(tall.height <= MAX_DIMENSION);
        let back = tall.to_content(tall.to_scene(Point::new(0.3, 0.7)));
        assert!((back.x - 0.3).abs() < 1e-9 && (back.y - 0.7).abs() < 1e-9);
    }

    #[test]
    fn camera_placement_uses_recording_coordinates_and_the_cropped_canvas() {
        let track = CameraTrack::decode(
            br#"[{"t":0,"x":0.3,"y":0.4,"s":0.25},
            {"t":1,"x":1,"y":0,"s":0.7}]"#,
        )
        .unwrap();
        let mut style = CameraStyle {
            follows_recording: true,
            ..Default::default()
        };
        let layout = Layout::new((1600., 900.), Rect::UNIT, &FrameStyle::default(), 1.);
        let first = layout.camera_rect(&style, 1., Some(&track), 0.);
        assert_eq!(first, Rect::new(367.5, 247.5, 225., 225.));
        let zoomed = layout.camera_rect(&style, 2., Some(&track), 0.);
        assert_eq!(zoomed.w, first.w * 0.65);
        assert_eq!(
            (zoomed.x + zoomed.w / 2., zoomed.y + zoomed.h / 2.),
            (480., 360.)
        );
        let crop = Layout::new(
            (1600., 900.),
            Rect::new(0.25, 0.25, 0.5, 0.5),
            &FrameStyle::default(),
            1.,
        );
        assert_eq!(
            crop.camera_rect(&style, 1., Some(&track), 1.),
            Rect::new(350., 0., 450., 450.)
        );
        style.shape = CameraShape::RoundedRect;
        assert_eq!(
            crop.camera_rect(&style, 1., Some(&track), 1.),
            Rect::new(0., 0., 800., 450.)
        );
        style.follows_recording = false;
        assert_eq!(
            layout.camera_rect(&style, 1., Some(&track), 0.),
            layout.camera_rect(&style, 1., None, 0.)
        );
    }

    #[test]
    fn the_camera_eases_in_and_returns_to_rest() {
        let layout = Layout::new((1000.0, 500.0), Rect::UNIT, &FrameStyle::default(), 1.0);
        let path = CameraPath::new(&[zoom(1.0, 4.0, 0.9)], &layout, None, &ZoomStyle::default());
        assert_eq!(path.state(0.5), Camera::IDENTITY);
        assert!(path.state(1.1).zoom < 1.5);
        let middle = path.state(2.5);
        assert!((middle.zoom - 2.0).abs() < 1e-6);
        assert!(
            (middle.focus.x - 0.75).abs() < 0.01,
            "the view stays inside the canvas"
        );
        assert!(path.state(3.999).zoom < 1.01);
        assert_eq!(path.state(9.0), Camera::IDENTITY);
    }

    #[test]
    fn nearby_zooms_pan_without_zooming_out() {
        let layout = Layout::new((1000.0, 500.0), Rect::UNIT, &FrameStyle::default(), 1.0);
        let zooms = [zoom(1.0, 3.0, 0.3), zoom(3.5, 6.0, 0.7)];
        let mut style = ZoomStyle::default();
        assert!(
            (CameraPath::new(&zooms, &layout, None, &style)
                .state(3.25)
                .zoom
                - 2.0)
                .abs()
                < 1e-6
        );
        style.connect_zooms = false;
        assert_eq!(
            CameraPath::new(&zooms, &layout, None, &style)
                .state(3.25)
                .zoom,
            1.0
        );
    }

    #[test]
    fn auto_zoom_groups_clicks_and_skips_manual_zooms() {
        let click = |time| Click {
            time,
            at: Point::new(0.4, 0.4),
        };
        let telemetry = Telemetry {
            times: vec![0.0, 20.0],
            points: vec![Point::new(0.4, 0.4); 2],
            clicks: vec![click(2.0), click(3.0), click(12.0)],
            ..Default::default()
        };
        let track = CursorTrack::new(&telemetry, 0.0);
        let plan = |avoid: &[(f64, f64)]| {
            auto_zooms(
                &telemetry,
                &track,
                (0.0, 20.0),
                &ZoomStyle::default(),
                avoid,
            )
        };
        let zooms = plan(&[]);
        assert_eq!(zooms.len(), 2);
        assert!((zooms[0].start_time - 1.3).abs() < 1e-9 && (zooms[0].end_time - 4.5).abs() < 1e-9);
        assert_eq!(plan(&[(11.0, 12.0)]).len(), 1);
    }
}
