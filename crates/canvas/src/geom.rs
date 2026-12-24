//! Double precision geometry in canvas units (image pixels divided by the image scale), y down.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

pub const fn pt(x: f64, y: f64) -> Pt {
    Pt { x, y }
}

impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, k: f64) -> Pt {
        pt(self.x * k, self.y * k)
    }
}
impl Div<f64> for Pt {
    type Output = Pt;
    fn div(self, k: f64) -> Pt {
        pt(self.x / k, self.y / k)
    }
}
impl Neg for Pt {
    type Output = Pt;
    fn neg(self) -> Pt {
        pt(-self.x, -self.y)
    }
}
impl AddAssign for Pt {
    fn add_assign(&mut self, o: Pt) {
        *self = *self + o;
    }
}
impl SubAssign for Pt {
    fn sub_assign(&mut self, o: Pt) {
        *self = *self - o;
    }
}

impl Pt {
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn len_sq(self) -> f64 {
        self.x * self.x + self.y * self.y
    }
    pub fn dot(self, o: Pt) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn unit(self) -> Pt {
        self / self.len().max(0.001)
    }
    /// The perpendicular pointing left of the direction on a y-down canvas.
    pub fn normal(self) -> Pt {
        pt(self.y, -self.x)
    }
    pub fn lerp(self, o: Pt, t: f64) -> Pt {
        self + (o - self) * t
    }
    pub fn rotated(self, radians: f64) -> Pt {
        let (s, c) = radians.sin_cos();
        pt(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn rotated_about(self, center: Pt, radians: f64) -> Pt {
        center + (self - center).rotated(radians)
    }
    pub fn distance_to_segment(self, a: Pt, b: Pt) -> f64 {
        let (edge, delta) = (b - a, self - a);
        if edge.len_sq() < 0.001 {
            delta.len()
        } else {
            (delta - edge * (delta.dot(edge) / edge.len_sq()).clamp(0.0, 1.0)).len()
        }
    }
}

/// An axis aligned rectangle with non-negative size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn from_points(a: Pt, b: Pt) -> Rect {
        Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
    }
    pub fn around(center: Pt, radius: f64) -> Rect {
        Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0)
    }
    pub fn left(self) -> f64 {
        self.x
    }
    pub fn top(self) -> f64 {
        self.y
    }
    pub fn right(self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(self) -> f64 {
        self.y + self.h
    }
    pub fn min(self) -> Pt {
        pt(self.x, self.y)
    }
    pub fn max(self) -> Pt {
        pt(self.right(), self.bottom())
    }
    pub fn center(self) -> Pt {
        pt(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn has_area(self) -> bool {
        self.w > 0.0 && self.h > 0.0
    }
    pub fn expand(self, by: f64) -> Rect {
        self.expand2(by, by)
    }
    pub fn expand2(self, dx: f64, dy: f64) -> Rect {
        Rect::new(self.x - dx, self.y - dy, (self.w + 2.0 * dx).max(0.0), (self.h + 2.0 * dy).max(0.0))
    }
    pub fn offset(self, d: Pt) -> Rect {
        Rect::new(self.x + d.x, self.y + d.y, self.w, self.h)
    }
    pub fn scaled(self, k: f64) -> Rect {
        Rect::new(self.x * k, self.y * k, self.w * k, self.h * k)
    }
    pub fn union(self, o: Rect) -> Rect {
        let (a, b) =
            (pt(self.x.min(o.x), self.y.min(o.y)), pt(self.right().max(o.right()), self.bottom().max(o.bottom())));
        Rect::from_points(a, b)
    }
    pub fn union_pt(self, p: Pt) -> Rect {
        self.union(Rect::new(p.x, p.y, 0.0, 0.0))
    }
    pub fn intersect(self, o: Rect) -> Option<Rect> {
        let (l, t) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (r > l && b > t).then(|| Rect::new(l, t, r - l, b - t))
    }
    /// True when the rectangles touch or overlap, even if one of them has no area.
    pub fn touches(self, o: Rect) -> bool {
        self.x <= o.right() && o.x <= self.right() && self.y <= o.bottom() && o.y <= self.bottom()
    }
    pub fn contains(self, p: Pt) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }
    pub fn clamp(self, p: Pt) -> Pt {
        pt(p.x.clamp(self.x, self.right()), p.y.clamp(self.y, self.bottom()))
    }
    pub fn corners(self) -> [Pt; 4] {
        [self.min(), pt(self.right(), self.y), self.max(), pt(self.x, self.bottom())]
    }
    /// The bounds of this rectangle after a clockwise rotation about its center.
    pub fn rotated_bounds(self, radians: f64) -> Rect {
        if radians == 0.0 {
            return self;
        }
        let c = self.center();
        let points = self.corners().map(|p| p.rotated_about(c, radians));
        points.iter().fold(Rect::from_points(points[0], points[0]), |r, p| r.union_pt(*p))
    }
}

/// Moves `p` back along the ray from `from` until it is inside `rect`.
pub fn clamp_along_ray(p: Pt, from: Pt, rect: Rect) -> Pt {
    let d = p - from;
    let mut t: f64 = 1.0;
    if d.x != 0.0 {
        t = t.min(((if d.x > 0.0 { rect.right() } else { rect.left() }) - from.x) / d.x);
    }
    if d.y != 0.0 {
        t = t.min(((if d.y > 0.0 { rect.bottom() } else { rect.top() }) - from.y) / d.y);
    }
    from + d * t.max(0.0)
}

/// Snaps the direction from `from` to a multiple of 45°, keeping the length.
pub fn snap45(p: Pt, from: Pt) -> Pt {
    let d = p - from;
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (d.y.atan2(d.x) / step).round() * step;
    from + pt(angle.cos(), angle.sin()) * d.len()
}

pub fn snap_square(p: Pt, from: Pt) -> Pt {
    let d = p - from;
    let side = d.x.abs().max(d.y.abs());
    from + pt(if d.x >= 0.0 { side } else { -side }, if d.y >= 0.0 { side } else { -side })
}

#[derive(Clone, Copy, Debug)]
pub struct Cubic {
    pub a: Pt,
    pub c1: Pt,
    pub c2: Pt,
    pub b: Pt,
}

impl Cubic {
    pub fn sample(self, t: f64) -> Pt {
        let u = 1.0 - t;
        self.a * (u * u * u) + self.c1 * (3.0 * u * u * t) + self.c2 * (3.0 * u * t * t) + self.b * (t * t * t)
    }
    pub fn tangent(self, t: f64) -> Pt {
        let u = 1.0 - t;
        (self.c1 - self.a) * (3.0 * u * u) + (self.c2 - self.c1) * (6.0 * u * t) + (self.b - self.c2) * (3.0 * t * t)
    }
}

/// Segment `i` of the Catmull-Rom spline through `points`, as a cubic.
pub fn spline_segment(points: &[Pt], i: usize) -> Cubic {
    let (a, b) = (points[i], points[i + 1]);
    let before = points[i.saturating_sub(1)];
    let after = points[(i + 2).min(points.len() - 1)];
    Cubic { a, c1: a + (b - before) / 6.0, c2: b - (after - a) / 6.0, b }
}

/// The curve the line and arrow tools draw: a bend through one control point, or a spline through anchors.
pub fn curve_segments(points: &[Pt], control: Option<Pt>) -> Vec<Cubic> {
    match (points, control) {
        ([a, b], Some(c)) => vec![Cubic { a: *a, c1: c, c2: c, b: *b }],
        _ => (0..points.len().saturating_sub(1)).map(|i| spline_segment(points, i)).collect(),
    }
}

/// The curve flattened to a polyline fine enough for measuring, hit testing and dashing.
pub fn flatten_curve(points: &[Pt], control: Option<Pt>) -> Vec<Pt> {
    if points.len() == 2 && control.is_none() {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    for segment in curve_segments(points, control) {
        let span = (segment.c1 - segment.a).len() + (segment.c2 - segment.c1).len() + (segment.b - segment.c2).len();
        let steps = ((span / 4.0) as usize).clamp(24, 200);
        out.extend((1..=steps).map(|s| segment.sample(s as f64 / steps as f64)));
    }
    out
}

pub fn polyline_length(points: &[Pt]) -> f64 {
    points.windows(2).map(|w| (w[1] - w[0]).len()).sum()
}

/// Position and tangent at fraction `t` of the parameter range of a curve.
pub fn sample_path(points: &[Pt], control: Option<Pt>, t: f64) -> (Pt, Pt) {
    let last = points.len() - 1;
    if points.len() > 2 {
        let position = t * last as f64;
        let index = (position as usize).min(last - 1);
        let segment = spline_segment(points, index);
        let f = position - index as f64;
        return (segment.sample(f), segment.tangent(f));
    }
    let (first, end) = (points[0], points[last]);
    match control {
        Some(c) => {
            let (a, b) = (first.lerp(c, t), c.lerp(end, t));
            (a.lerp(b, t), (b - a) * 2.0)
        }
        None => (first.lerp(end, t), end - first),
    }
}

pub fn chaikin(points: &[Pt], iterations: usize) -> Vec<Pt> {
    let mut points = points.to_vec();
    if points.len() <= 2 {
        return points;
    }
    for _ in 0..iterations {
        let mut next = Vec::with_capacity(points.len() * 2);
        next.push(points[0]);
        for w in points.windows(2) {
            next.push(w[0].lerp(w[1], 0.25));
            next.push(w[0].lerp(w[1], 0.75));
        }
        next.push(points[points.len() - 1]);
        points = next;
    }
    points
}

pub fn moving_average(points: &[Pt], window: usize) -> Vec<Pt> {
    if points.len() <= 2 || window <= 1 {
        return points.to_vec();
    }
    let mut sum = Pt::default();
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            sum += *p;
            if i >= window {
                sum -= points[i - window];
            }
            sum / (i + 1).min(window) as f64
        })
        .collect()
}

pub fn interpolate_to_count(values: &[f64], count: usize) -> Vec<f64> {
    if values.len() < 2 || count < 2 || count == values.len() {
        return values.to_vec();
    }
    (0..count)
        .map(|i| {
            let index = i as f64 * (values.len() - 1) as f64 / (count - 1) as f64;
            let lower = (index as usize).min(values.len() - 2);
            let f = index - lower as f64;
            values[lower] * (1.0 - f) + values[lower + 1] * f
        })
        .collect()
}
