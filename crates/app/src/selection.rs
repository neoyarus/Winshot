//! A selection lives in screenshot pixels. Only the last step maps its four
//! edges to egui points. This avoids rounding the origin and size separately
//! when the desktop crosses a monitor with a different scale factor.
use crate::{
    platform::{
        desktop::{Region, SnapWindow},
        elements::Elements,
    },
    style,
};
use crate::{
    preferences::Prefs,
    settings::{ToolAction, tool_action},
};
use egui::*;
use winshot_imaging::BoundarySnapIndex;
use winshot_resources::{icon_button, tr};

const RATIOS: [(u32, u32); 9] = [
    (1, 1),
    (4, 3),
    (3, 2),
    (16, 10),
    (16, 9),
    (21, 9),
    (5, 1),
    (3, 4),
    (9, 16),
];
const SIZES: [(u32, u32); 7] = [
    (1920, 1080),
    (1920, 384),
    (1280, 720),
    (1080, 1080),
    (1080, 1920),
    (800, 600),
    (640, 480),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Window,
    Element,
    Off,
}
impl Mode {
    fn next(self) -> Self {
        match self {
            Self::Window => Self::Off,
            Self::Off => Self::Element,
            Self::Element => Self::Window,
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Window => "Click a window  ·  Drag for custom area  ·  F for full screen",
            Self::Off => "Drag to select  ·  Click for full screen",
            Self::Element => "Click an element  ·  Drag for custom area  ·  F for full screen",
        }
    }
}
#[derive(Default, Copy, Clone, PartialEq, Debug)]
pub enum Preset {
    #[default]
    Free,
    Ratio(u32, u32),
    Exact(u32, u32),
}
impl Preset {
    fn label(self) -> String {
        match self {
            Self::Free => tr("Freeform"),
            Self::Ratio(w, h) => format!("{w} : {h}"),
            Self::Exact(w, h) => format!("{w} × {h}"),
        }
    }
    fn ratio(self) -> Option<f32> {
        match self {
            Self::Ratio(w, h) if w > 0 && h > 0 => Some(w as f32 / h as f32),
            _ => None,
        }
    }
    fn persisted_ratio(self) -> f64 {
        match self {
            Self::Ratio(w, h) if h > 0 => f64::from(w) / f64::from(h),
            _ => 0.,
        }
    }
    fn from_ratio(ratio: f64) -> Self {
        if !ratio.is_finite() || ratio <= 0. {
            return Self::Free;
        }
        for (a, b) in RATIOS {
            if (f64::from(a) / f64::from(b) - ratio).abs() < 1e-6 {
                return Self::Ratio(a, b);
            }
        }
        // Older settings may contain a ratio outside the preset catalogue.
        let units = (1_000_000_f64.min(f64::from(u32::MAX) / ratio) as u32).max(1);
        Self::Ratio(((ratio * f64::from(units)).round() as u32).max(1), units)
    }
}

/// An explicit preselection, including freeform, takes priority over the
/// remembered ratio. Adjusting the current box never changes that choice.
#[derive(Default, Clone, Copy, PartialEq)]
struct Presets {
    before: Option<Preset>,
    keep: bool,
    remembered: Preset,
    points: bool,
}
impl Presets {
    fn load(prefs: &Prefs) -> Self {
        let before = match prefs.int("preSelectionResolutionPresetKind", 0) {
            1 => Some(Preset::Free),
            2 => Some(Preset::from_ratio(
                prefs.num("preSelectionResolutionPresetAspect", 0.),
            )),
            3 => {
                let w = prefs.int("preSelectionResolutionPresetWidth", 0);
                let h = prefs.int("preSelectionResolutionPresetHeight", 0);
                (w >= 2 && h >= 2).then_some(Preset::Exact(w as u32, h as u32))
            }
            _ => None,
        };
        Self {
            before,
            keep: prefs.flag("keepAspectRatio", false),
            remembered: Preset::from_ratio(prefs.num("keepAspectRatioValue", 0.)),
            points: prefs.flag("resolutionUnitIsPoints", false),
        }
    }

    fn initial(self) -> Preset {
        self.before.unwrap_or(if self.keep {
            self.remembered
        } else {
            Preset::Free
        })
    }

    fn save(self, previous: Self, prefs: &mut Prefs) {
        if self.before != previous.before
            && let Some(preset) = self.before
        {
            if let Preset::Exact(w, h) = preset {
                prefs.set("preSelectionResolutionPresetKind", 3);
                prefs.set("preSelectionResolutionPresetWidth", w);
                prefs.set("preSelectionResolutionPresetHeight", h);
            } else {
                prefs.set(
                    "preSelectionResolutionPresetKind",
                    if preset == Preset::Free { 1 } else { 2 },
                );
                prefs.set(
                    "preSelectionResolutionPresetAspect",
                    preset.persisted_ratio(),
                );
            }
        }
        if self.keep != previous.keep {
            prefs.set("keepAspectRatio", self.keep);
        }
        if self.remembered != previous.remembered {
            prefs.set("keepAspectRatioValue", self.remembered.persisted_ratio());
        }
        if self.points != previous.points {
            prefs.set("resolutionUnitIsPoints", self.points);
        }
    }
}
#[derive(Copy, Clone, Debug, PartialEq)]
enum Kind {
    Draw,
    Move,
    KeyboardMove,
    Resize(i8, i8),
}
#[derive(Copy, Clone)]
struct Drag {
    kind: Kind,
    /// A right click can set the first corner without holding the button.
    anchored: bool,
    original: Region,
    screen: Region,
    scale: f32,
    anchor: (i32, i32),
    last: (i32, i32),
    moved: bool,
    guides: [Option<u32>; 2],
}

/// Query the original capture in pixel coordinates and remember the matched
/// boundaries for the guides shown during this pointer event.
struct EdgeSnap<'a> {
    index: Option<&'a BoundarySnapIndex>,
    scale: f32,
    guides: [Option<u32>; 2],
}

impl<'a> EdgeSnap<'a> {
    fn new(index: Option<&'a BoundarySnapIndex>, scale: f32) -> Self {
        Self {
            index,
            scale,
            guides: [None; 2],
        }
    }

    fn radius(&self) -> f32 {
        4. * self.scale
    }
}
#[derive(Copy, Clone, Default, Debug, PartialEq)]
pub enum Change {
    #[default]
    Idle,
    Dragging,
    Committed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adjustment {
    Adjusted,
    Aligned,
    NoEdges,
}

#[derive(Default)]
pub struct Selection {
    pub rect: Option<Region>,
    /// Open-after-selection is for ordinary mouse selections only. Restoring
    /// an area, selecting a whole display and anchored clicks stay in place.
    pub allow_detach: bool,
    pub mode: Mode,
    pub moving: bool,
    pub snapped_window: Option<SnapWindow>,
    pub preset: Preset,
    pub hover: Option<Region>,
    pub adjust_requested: bool,
    pub is_crop: bool,
    pub pixel_scale: f32,
    move_key: Option<Key>,
    adjust_key: String,
    options: Presets,
    saved: Presets,
    drag: Option<Drag>,
    hover_window: Option<SnapWindow>,
    elements: Option<Elements>,
    /// The display scale of the last frame.
    scale: f32,
}

pub struct Surface<'a> {
    pub bounds: Rect,
    pub desktop: Region,
    pub monitor: Region,
    pub cursor: Option<(i32, i32)>,
    pub windows: &'a [SnapWindow],
    pub edges: Option<&'a BoundarySnapIndex>,
    pub crop: bool,
}
impl Surface<'_> {
    fn local(&self) -> Region {
        Region::new(0, 0, self.desktop.w, self.desktop.h)
    }
    fn point(&self, p: Pos2) -> (i32, i32) {
        let p = emath::RectTransform::from_to(
            self.bounds,
            Rect::from_min_size(
                Pos2::ZERO,
                vec2(self.desktop.w as f32, self.desktop.h as f32),
            ),
        )
        .transform_pos(p);
        (
            p.x.round().clamp(0., self.desktop.w as f32) as i32,
            p.y.round().clamp(0., self.desktop.h as f32) as i32,
        )
    }
    pub fn pointer_pixel(&self, p: Pos2) -> (i32, i32) {
        // egui's pointer can still be in the previous scale on the first pass after a zoom change.
        self.cursor.map_or_else(
            || self.point(p),
            |(x, y)| {
                (
                    (x - self.desktop.x).clamp(0, self.desktop.w as i32),
                    (y - self.desktop.y).clamp(0, self.desktop.h as i32),
                )
            },
        )
    }
    pub fn map(&self, r: Region) -> Rect {
        let transform = emath::RectTransform::from_to(
            Rect::from_min_size(
                Pos2::ZERO,
                vec2(self.desktop.w as f32, self.desktop.h as f32),
            ),
            self.bounds,
        );
        transform.transform_rect(Rect::from_min_max(
            pos2(r.x as f32, r.y as f32),
            pos2(r.right() as f32, r.bottom() as f32),
        ))
    }
    fn fullscreen(&self) -> Region {
        self.monitor
            .clip(self.desktop)
            .map(|r| r.local(self.desktop))
            .unwrap_or_else(|| self.local())
    }
}

fn handle(rect: Rect, p: Pos2) -> Option<(i8, i8)> {
    for (point, grip) in [
        (rect.left_top(), (-1, -1)),
        (rect.right_top(), (1, -1)),
        (rect.left_bottom(), (-1, 1)),
        (rect.right_bottom(), (1, 1)),
    ] {
        let by = (p - point).abs();
        if by.x <= 7. && by.y <= 7. {
            return Some(grip);
        }
    }
    let x = rect.x_range().contains(p.x);
    let y = rect.y_range().contains(p.y);
    [
        (x, p.y - rect.top(), (0, -1)),
        (x, p.y - rect.bottom(), (0, 1)),
        (y, p.x - rect.left(), (-1, 0)),
        (y, p.x - rect.right(), (1, 0)),
    ]
    .into_iter()
    .find_map(|(on_edge, distance, grip)| (on_edge && distance.abs() <= 3.).then_some(grip))
}

fn crop_handle(rect: Rect, p: Pos2) -> Option<(i8, i8)> {
    let tol = 6.;
    if !rect.expand(tol).contains(p) {
        return None;
    }
    let axis = |coord: f32, start: f32, end: f32| {
        if (coord - start).abs().min((coord - end).abs()) > tol {
            0
        } else if (coord - start).abs() < (coord - end).abs() {
            -1
        } else {
            1
        }
    };
    let (x, y) = (
        axis(p.x, rect.left(), rect.right()),
        axis(p.y, rect.top(), rect.bottom()),
    );
    (x != 0 || y != 0).then_some((x, y))
}
fn cursor_for((x, y): (i8, i8)) -> CursorIcon {
    match (x, y) {
        (0, _) => CursorIcon::ResizeVertical,
        (_, 0) => CursorIcon::ResizeHorizontal,
        _ if x == y => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// Fit the moving corner to a ratio before clipping, so a fixed corner does
/// not drift as the pointer reaches an edge of the desktop.
fn constrained(
    anchor: (i32, i32),
    target: (i32, i32),
    bounds: Region,
    ratio: Option<f32>,
) -> Region {
    let (ax, ay) = anchor;
    let mut x = target.0.clamp(bounds.x, bounds.right());
    let mut y = target.1.clamp(bounds.y, bounds.bottom());
    if let Some(q) = ratio {
        let sx = if x >= ax { 1 } else { -1 };
        let sy = if y >= ay { 1 } else { -1 };
        let max_x = if sx == 1 {
            bounds.right() - ax
        } else {
            ax - bounds.x
        };
        let max_y = if sy == 1 {
            bounds.bottom() - ay
        } else {
            ay - bounds.y
        };
        let w = ((x - ax).abs() as f32)
            .max((y - ay).abs() as f32 * q)
            .min(max_x as f32)
            .min(max_y as f32 * q);
        x = ax + sx * w.round() as i32;
        y = ay + sy * (w / q).round() as i32;
    }
    Region::new(ax.min(x), ay.min(y), ax.abs_diff(x), ay.abs_diff(y))
}
fn resized(
    original: Region,
    delta: (i32, i32),
    axes: (i8, i8),
    bounds: Region,
    ratio: Option<f32>,
    snap: &mut EdgeSnap<'_>,
) -> Region {
    let (sx, sy) = axes;
    let (ax, ay) = (
        if sx < 0 { original.right() } else { original.x },
        if sy < 0 {
            original.bottom()
        } else {
            original.y
        },
    );
    let mut tx =
        if sx < 0 { original.x } else { original.right() } + if sx != 0 { delta.0 } else { 0 };
    let mut ty = if sy < 0 {
        original.y
    } else {
        original.bottom()
    } + if sy != 0 { delta.1 } else { 0 };
    // Both axes use the pre-drag span. Otherwise diagonally stretching a
    // selection makes a real edge stop qualifying halfway through a drag.
    if let Some(index) = snap.index
        && ratio.is_none()
    {
        if sx != 0
            && let Some(x) = index.vertical(
                tx as f32,
                original.y as f32,
                original.bottom() as f32,
                snap.radius(),
            )
        {
            snap.guides[0] = Some(x);
            tx = x as i32;
        }
        if sy != 0
            && let Some(y) = index.horizontal(
                ty as f32,
                original.x as f32,
                original.right() as f32,
                snap.radius(),
            )
        {
            snap.guides[1] = Some(y);
            ty = y as i32;
        }
    }
    // WPF limits a grip to ten logical units before the opposite side.
    // Crossing the fixed edge must not flip which corner is being dragged.
    let min = (10. * snap.scale).round().max(1.) as i32;
    if sx < 0 {
        tx = tx.min(ax - min);
    }
    if sx > 0 {
        tx = tx.max(ax + min);
    }
    if sy < 0 {
        ty = ty.min(ay - min);
    }
    if sy > 0 {
        ty = ty.max(ay + min);
    }
    if let Some(q) = ratio
        && (sx == 0 || sy == 0)
    {
        // The opposite side stays put. The perpendicular dimension expands
        // symmetrically around the selection center, just like the WPF grips.
        let (cx, cy) = original.center();
        let q = f64::from(q);
        let (w, h) = if sx == 0 {
            let h = f64::from((ty.clamp(bounds.y, bounds.bottom()) - ay) * i32::from(sy));
            (h * q, h)
        } else {
            let w = f64::from((tx.clamp(bounds.x, bounds.right()) - ax) * i32::from(sx));
            (w, w / q)
        };
        if w < 2. || h < 2. {
            return original;
        }
        let factor = (f64::from(min) / w.min(h)).max(1.);
        let mut next = centered(bounds, (cx, cy), factor * w, factor * h);
        if sx != 0 {
            next.x = if sx < 0 { ax - next.w as i32 } else { ax };
        }
        if sy != 0 {
            next.y = if sy < 0 { ay - next.h as i32 } else { ay };
        }
        return next.inside(bounds);
    }
    let r = constrained((ax, ay), (tx, ty), bounds, ratio);
    if r.w < 2 || r.h < 2 { original } else { r }
}

/// Size entries and fixed-size presets use the current center and scale
/// proportionally if the requested dimensions exceed the capture.
fn centered(bounds: Region, center: (i32, i32), w: f64, h: f64) -> Region {
    let scale = 1_f64
        .min(f64::from(bounds.w) / w)
        .min(f64::from(bounds.h) / h);
    let width = ((w * scale).round() as u32).max(2).min(bounds.w);
    let height = ((h * scale).round() as u32).max(2).min(bounds.h);
    Region::new(
        center.0 - (width / 2) as i32,
        center.1 - (height / 2) as i32,
        width,
        height,
    )
    .inside(bounds)
}

fn move_snap(rect: Region, bounds: Region, snap: &mut EdgeSnap<'_>) -> Region {
    let Some(index) = snap.index else {
        return rect.inside(bounds);
    };
    let radius = snap.radius();
    let (l, r, t, b) = (rect.x, rect.right(), rect.y, rect.bottom());
    let nearest = |p: i32, q: i32, find: &dyn Fn(f32) -> Option<u32>| {
        [p, q]
            .into_iter()
            .filter_map(|v| find(v as f32).map(|hit| (hit as i32 - v, Some(hit))))
            .min_by_key(|(n, _)| n.abs())
            .unwrap_or((0, None))
    };
    let (dx, x) = nearest(l, r, &|x| index.vertical(x, t as f32, b as f32, radius));
    let (dy, y) = nearest(t, b, &|y| index.horizontal(y, l as f32, r as f32, radius));
    snap.guides = [x, y];
    Region {
        x: rect.x + dx,
        y: rect.y + dy,
        ..rect
    }
    .inside(bounds)
}

impl Selection {
    pub fn load_presets(&mut self, prefs: &Prefs) {
        self.options = Presets::load(prefs);
        self.saved = self.options;
        self.preset = if self.is_crop {
            Preset::Free
        } else {
            self.options.initial()
        };
        self.move_key = Key::from_name(&ToolAction::Move.key(prefs))
            .filter(|&key| tool_action(prefs, key) == Some(ToolAction::Move));
        self.adjust_key = ToolAction::AdjustSelection.key(prefs).to_uppercase();
    }

    pub fn save_presets(&mut self, prefs: &mut Prefs) {
        if !self.is_crop {
            self.options.save(self.saved, prefs);
            self.saved = self.options;
        }
    }

    fn scale(&self) -> f32 {
        if self.pixel_scale.is_finite() && self.pixel_scale > 0. {
            self.pixel_scale
        } else {
            1.
        }
    }

    /// Search each side independently over the central 70% of its span, so
    /// rounded corners and nearby toolbars don't dominate the measurement.
    pub fn auto_adjust(&mut self, index: &BoundarySnapIndex, bounds: Region) -> Option<Adjustment> {
        self.adjust_requested = false;
        let rect = self.rect?;
        let scale = self.scale();
        let minimum = (4. * scale).ceil() as i32;
        if self.is_crop || self.dragging() || rect.w < minimum as u32 || rect.h < minimum as u32 {
            return None;
        }
        let (w, h) = (rect.w as f32, rect.h as f32);
        let radius = |size: f32| (size * 0.30).clamp(48. * scale, 160. * scale);
        let vertical = |x: i32| {
            index.vertical(
                x as f32,
                rect.y as f32 + h * 0.15,
                rect.bottom() as f32 - h * 0.15,
                radius(w),
            )
        };
        let horizontal = |y: i32| {
            index.horizontal(
                y as f32,
                rect.x as f32 + w * 0.15,
                rect.right() as f32 - w * 0.15,
                radius(h),
            )
        };
        let mut found_edges = false;
        let mut adjust =
            |start: i32, end: i32, lo: i32, hi: i32, find: &dyn Fn(i32) -> Option<u32>| {
                let (a, b) = (find(start), find(end));
                found_edges |= a.is_some() || b.is_some();
                let a = a.map_or(start, |v| v as i32).max(lo);
                let b = b.map_or(end, |v| v as i32).min(hi);
                if b - a < minimum {
                    (start, end)
                } else {
                    (a, b)
                }
            };
        let (left, right) = adjust(rect.x, rect.right(), bounds.x, bounds.right(), &vertical);
        let (top, bottom) = adjust(
            rect.y,
            rect.bottom(),
            bounds.y,
            bounds.bottom(),
            &horizontal,
        );
        let next = Region::new(left, top, left.abs_diff(right), top.abs_diff(bottom));
        if next == rect {
            return Some(if found_edges {
                Adjustment::Aligned
            } else {
                Adjustment::NoEdges
            });
        }
        self.rect = Some(next);
        self.hover = None;
        self.snapped_window = None;
        self.preset = Preset::Free;
        Some(Adjustment::Adjusted)
    }

    pub fn new(mode: i32, moving: bool) -> Self {
        Self {
            pixel_scale: 1.,
            move_key: Some(Key::Space),
            adjust_key: "S".into(),
            mode: match mode {
                1 => Mode::Element,
                2 => Mode::Off,
                _ => Mode::Window,
            },
            moving,
            ..Self::default()
        }
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn anchored(&self) -> bool {
        self.drag.is_some_and(|drag| drag.anchored)
    }
    pub fn drawing(&self) -> bool {
        self.drag.is_some_and(|d| d.kind == Kind::Draw)
    }

    fn begin_drag(&mut self, kind: Kind, anchored: bool, xy: (i32, i32), screen: Region) {
        self.allow_detach = false;
        self.drag = Some(Drag {
            kind,
            anchored,
            original: self.rect.unwrap_or_default(),
            screen,
            scale: self.scale(),
            anchor: xy,
            last: xy,
            moved: false,
            guides: [None; 2],
        });
    }

    pub fn begin_move(&mut self, xy: (i32, i32)) {
        if self.rect.is_some() && !self.dragging() {
            self.begin_drag(Kind::Move, false, xy, Region::default());
        }
    }

    fn candidate(&mut self, ui: &Ui, s: &Surface, pixel: (i32, i32)) -> Option<Region> {
        self.hover_window = None;
        if self.mode == Mode::Off || s.crop {
            return None;
        }
        let p = (pixel.0 + s.desktop.x, pixel.1 + s.desktop.y);
        let window = *s.windows.iter().find(|w| w.bounds.contains(p.0, p.1))?;
        let screen = s.fullscreen().global(s.desktop);
        let frame = window.bounds.clip(screen)?;
        let rect = if self.mode == Mode::Element && window.allow_elements {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(60));
            self.elements
                .get_or_insert_with(Elements::start)
                .at(window, p)
                .clip(frame)
                .unwrap_or(frame)
        } else {
            frame
        };
        self.hover_window = (self.mode == Mode::Window).then_some(window);
        Some(rect.local(s.desktop))
    }

    pub fn interact(
        &mut self,
        ui: &mut Ui,
        s: &Surface,
        blocked: bool,
        mark_control: impl FnOnce(Pos2) -> bool,
    ) -> Change {
        self.is_crop = s.crop;
        let ctx = ui.ctx();
        let (pos, pressed_at, press, release, mods, space, tab, full, move_pressed, move_held) = ui
            .input(|i| {
                (
                    i.pointer.interact_pos(),
                    i.pointer.press_origin(),
                    i.pointer.primary_pressed(),
                    i.pointer.primary_released(),
                    i.modifiers,
                    i.key_down(Key::Space),
                    i.key_pressed(Key::Tab),
                    i.key_pressed(Key::F),
                    self.move_key.is_some_and(|key| i.key_pressed(key))
                        && !i.pointer.primary_down(),
                    self.move_key.is_some_and(|key| i.key_down(key)),
                )
            });
        // The pointer can move on before the frame that shows the press, but in a new scale its
        // earlier positions mean nothing.
        let scale = ctx.pixels_per_point();
        let same_scale = std::mem::replace(&mut self.scale, scale) == scale;
        let pressed_at = pressed_at.filter(|_| press && same_scale);
        let bounds = s.local();
        let keyboard = !blocked
            && !s.crop
            && !ctx.wants_keyboard_input()
            && !Popup::is_any_open(ctx)
            && !mods.command
            && !mods.alt;
        if keyboard && self.rect.is_none() && self.drag.is_none() {
            if tab {
                self.mode = self.mode.next();
            }
            if full {
                self.rect = Some(s.fullscreen());
                self.hover = None;
                self.snapped_window = None;
                self.preset = Preset::Free;
                return Change::Committed;
            }
        }
        let secondary = ui.input(|i| i.pointer.secondary_pressed());
        let finish = match self.drag {
            Some(Drag { anchored: true, .. }) => {
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                    self.drag = None;
                    self.hover = None;
                    self.rect = None;
                    self.preset = self.options.initial();
                    self.snapped_window = None;
                    return Change::Committed;
                }
                press || secondary
            }
            Some(Drag {
                kind: Kind::KeyboardMove,
                ..
            }) => !move_held,
            _ => release,
        };
        let Some(p) = pos else {
            if finish && self.drag.take().is_some() {
                return Change::Committed;
            }
            return Change::Idle;
        };
        let xy = pressed_at.map_or_else(|| s.pointer_pixel(p), |p| s.point(p));
        let p = if s.cursor.is_some() || pressed_at.is_some() {
            s.map(Region::new(xy.0, xy.1, 0, 0)).min
        } else {
            p
        };
        let local_rect = self.rect.map(|r| s.map(r));
        let grips = local_rect
            .and_then(|r| {
                if s.crop {
                    crop_handle(r, p)
                } else {
                    handle(r, p)
                }
            })
            .filter(|_| !mark_control(p));
        let inside = local_rect.is_some_and(|r| r.contains(p));
        let can_start = !blocked
            && ctx.layer_id_at(p).is_none_or(|id| id == ui.layer_id())
            && (s.bounds.contains(p) || grips.is_some());
        if self.drag.is_none() {
            if !can_start {
                return Change::Idle;
            }
            if self.rect.is_none() {
                self.hover = if let Preset::Exact(w, h) = self.preset {
                    self.hover_window = None;
                    Some(centered(s.fullscreen(), xy, w.into(), h.into()))
                } else {
                    self.candidate(ui, s, xy)
                };
            }
            let kind = if keyboard && move_pressed && self.rect.is_some() {
                Kind::KeyboardMove
            } else if let Some((x, y)) = grips {
                ctx.set_cursor_icon(cursor_for((x, y)));
                Kind::Resize(x, y)
            } else if inside && (move_held || self.moving || s.crop) {
                ctx.set_cursor_icon(CursorIcon::Grab);
                Kind::Move
            } else if !inside && (self.rect.is_none() || s.crop) {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
                Kind::Draw
            } else {
                return Change::Idle;
            };
            let anchored = secondary && kind == Kind::Draw && self.rect.is_none() && !s.crop;
            if !press && !anchored && kind != Kind::KeyboardMove {
                return Change::Idle;
            }
            self.begin_drag(kind, anchored, xy, s.fullscreen());
        }
        let mut snap = EdgeSnap::new(
            if mods.alt || s.crop { None } else { s.edges },
            self.scale(),
        );
        let d = self.drag.as_mut().unwrap();
        match d.kind {
            Kind::Draw => ctx.set_cursor_icon(CursorIcon::Crosshair),
            Kind::Resize(x, y) => ctx.set_cursor_icon(cursor_for((x, y))),
            Kind::Move | Kind::KeyboardMove => {}
        }
        let mut delta = (xy.0 - d.anchor.0, xy.1 - d.anchor.1);
        let preset = self.preset;
        let ratio = preset.ratio().or_else(|| mods.shift.then_some(1.));
        let moved = d.moved;
        d.moved |= if s.crop {
            delta.0.abs() >= 3 || delta.1.abs() >= 3
        } else {
            delta != (0, 0)
        };
        if matches!(d.kind, Kind::Draw | Kind::Resize(..))
            && space
            && moved
            && let Some(prev) = self.rect
        {
            let delta_step = (xy.0 - d.last.0, xy.1 - d.last.1);
            let next = move_snap(
                Region {
                    x: prev.x + delta_step.0,
                    y: prev.y + delta_step.1,
                    ..prev
                },
                bounds,
                &mut snap,
            );
            if d.kind == Kind::Draw {
                d.anchor.0 += next.x - prev.x;
                d.anchor.1 += next.y - prev.y;
            } else {
                d.original = next;
                d.anchor = xy;
            }
            self.rect = Some(next);
        } else if d.moved || !s.crop && d.kind == Kind::Draw {
            self.snapped_window = None;
            self.rect = Some(match d.kind {
                Kind::Move | Kind::KeyboardMove => {
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                    move_snap(
                        Region {
                            x: d.original.x + delta.0,
                            y: d.original.y + delta.1,
                            ..d.original
                        },
                        bounds,
                        &mut snap,
                    )
                }
                Kind::Resize(x, y) => resized(d.original, delta, (x, y), bounds, ratio, &mut snap),
                Kind::Draw => {
                    if let Preset::Exact(w, h) = preset {
                        centered(d.screen, xy, w.into(), h.into())
                    } else {
                        if let Some(q) = ratio {
                            let w = (delta.0.abs() as f32).min(delta.1.abs() as f32 * q);
                            delta = (
                                delta.0.signum() * w.round() as i32,
                                delta.1.signum() * (w / q).round() as i32,
                            );
                        } else if let Some(index) = snap.index {
                            let (x, y) = xy;
                            let (ax, ay) = d.anchor;
                            let radius = snap.radius();
                            if let Some(edge) =
                                index.vertical(x as f32, ay as f32, y as f32, radius)
                            {
                                delta.0 = edge as i32 - ax;
                                snap.guides[0] = Some(edge);
                            }
                            if let Some(edge) =
                                index.horizontal(y as f32, ax as f32, x as f32, radius)
                            {
                                delta.1 = edge as i32 - ay;
                                snap.guides[1] = Some(edge);
                            }
                        }
                        let mut rect = constrained(
                            d.anchor,
                            (d.anchor.0 + delta.0, d.anchor.1 + delta.1),
                            bounds,
                            None,
                        );
                        if !s.crop {
                            let min = d.scale.ceil().max(1.) as u32;
                            rect.w = rect.w.max(min);
                            rect.h = rect.h.max(min);
                            rect = rect.inside(bounds);
                        }
                        rect
                    }
                }
            });
        }
        d.last = xy;
        d.guides = snap.guides;
        if !finish {
            return Change::Dragging;
        }
        let d = self.drag.take().unwrap();
        if d.kind == Kind::Draw {
            self.allow_detach = !d.anchored && !s.crop;
            let threshold = 5. * d.scale;
            let drawn = if s.crop {
                d.moved
            } else {
                matches!(preset, Preset::Exact(..))
                    || self
                        .rect
                        .is_some_and(|r| r.w as f32 > threshold || r.h as f32 > threshold)
            };
            if !drawn {
                self.snapped_window = self.hover_window.take();
                self.rect = Some(self.hover.unwrap_or(d.screen));
            }
            self.preset = if drawn && preset.ratio().is_some() {
                preset
            } else {
                Preset::Free
            };
        }
        self.hover = None;
        let minimum = if s.crop { 2 } else { 1 };
        self.rect = self.rect.filter(|r| r.w >= minimum && r.h >= minimum);
        if self.rect.is_none() && !s.crop {
            self.preset = self.options.initial();
        }
        Change::Committed
    }

    pub fn paint(&self, ui: &Ui, s: &Surface, dim: bool, accent: Color32, border: bool) {
        let p = ui.painter();
        if let Some(region) = self.rect {
            let rect = s.map(region);
            if dim {
                style::shadow_outside(p, s.bounds, rect, 115);
            }
            if border {
                p.rect_stroke(rect, 0, Stroke::new(2_f32, accent), StrokeKind::Middle);
            }
            if s.crop {
                for frac in [1. / 3., 2. / 3.] {
                    let x = rect.left() + frac * rect.width();
                    let y = rect.top() + frac * rect.height();
                    let line = Stroke::new(1_f32, Color32::from_white_alpha(140));
                    p.vline(x, rect.y_range(), line);
                    p.hline(rect.x_range(), y, line);
                }
            }
            if self.drag.is_none() || !s.crop && !self.drawing() {
                for pos in [
                    rect.left_top(),
                    rect.center_top(),
                    rect.right_top(),
                    rect.right_center(),
                    rect.right_bottom(),
                    rect.center_bottom(),
                    rect.left_bottom(),
                    rect.left_center(),
                ] {
                    p.circle_filled(pos, 5., accent);
                }
            }
            if self.drawing() || s.crop {
                style::size_label(p, rect, s.bounds, format!("{} × {}", region.w, region.h));
            }
            if let Some(drag) = self.drag {
                let pen = Stroke::new(1_f32, Color32::from_rgba_unmultiplied(10, 132, 255, 204));
                if let Some(x) = drag.guides[0] {
                    let x = s.map(Region::new(x as i32, 0, 0, 0)).left();
                    p.vline(x, s.bounds.y_range(), pen);
                }
                if let Some(y) = drag.guides[1] {
                    let y = s.map(Region::new(0, y as i32, 0, 0)).top();
                    p.hline(s.bounds.x_range(), y, pen);
                }
            }
        } else {
            if dim {
                p.rect_filled(s.bounds, 0, Color32::from_black_alpha(115));
            }
            if let Some(hover) = self.hover.map(|r| s.map(r)) {
                let blue = Color32::from_rgb(10, 132, 255);
                p.rect_filled(hover, 4, blue.gamma_multiply(0.08));
                p.rect_stroke(
                    hover.shrink(0.5),
                    4,
                    Stroke::new(2_f32, blue.gamma_multiply(0.85)),
                    StrokeKind::Middle,
                );
            }
        }
    }

    fn choose_preset(&mut self, preset: Preset, bounds: Region) {
        let Some(rect) = self.rect else {
            self.options.before = Some(preset);
            self.preset = preset;
            self.hover = None;
            return;
        };
        self.snapped_window = None;
        if let Preset::Exact(w, h) = preset {
            self.preset = Preset::Free;
            self.rect = Some(centered(bounds, rect.center(), w.into(), h.into()));
        } else {
            self.preset = preset;
            if self.options.keep && !self.is_crop {
                self.options.remembered = preset;
            }
            if let Preset::Ratio(..) = preset {
                let width = f64::from(rect.w);
                self.rect = Some(centered(
                    bounds,
                    rect.center(),
                    width,
                    width / preset.persisted_ratio(),
                ));
            }
        }
    }

    fn change_size(&mut self, bounds: Region, w: u32, h: u32, width_changed: bool) {
        let Some(rect) = self.rect else { return };
        let scale = if self.options.points {
            f64::from(self.scale())
        } else {
            1.
        };
        let (mut width, mut height) = (f64::from(w) * scale, f64::from(h) * scale);
        let ratio = self.preset.persisted_ratio();
        if ratio > 0. {
            if width_changed {
                height = width / ratio;
            } else {
                width = height * ratio;
            }
        } else if width_changed {
            height = rect.h.into();
        } else {
            width = rect.w.into();
        }
        self.rect = Some(centered(bounds, rect.center(), width, height));
        self.snapped_window = None;
    }

    pub fn preset_menu(&mut self, ui: &mut Ui, bounds: Region) {
        ui.set_width(284.);
        ui.spacing_mut().item_spacing.y = 2.;
        let mut selected = None;
        ui.columns(2, |columns| {
            let [left, right] = columns else { return };
            left.weak(tr("Aspect ratio"));
            let ratios = RATIOS.into_iter().map(|(w, h)| Preset::Ratio(w, h));
            for preset in std::iter::once(Preset::Free).chain(ratios) {
                if left
                    .selectable_label(self.preset == preset, preset.label())
                    .clicked()
                {
                    selected = Some(preset);
                }
            }
            right.weak(tr("Resolution"));
            for (w, h) in SIZES {
                let preset = Preset::Exact(w, h);
                let active = self
                    .rect
                    .map_or(self.preset == preset, |rect| (rect.w, rect.h) == (w, h));
                let button = right.selectable_label(active, preset.label());
                if button.clicked() {
                    selected = Some(preset);
                }
                if w > bounds.w || h > bounds.h {
                    let fitted = centered(bounds, bounds.center(), w.into(), h.into());
                    button.on_hover_text(format!("{} × {} px", fitted.w, fitted.h));
                }
            }
        });
        if let Some(preset) = selected {
            self.choose_preset(preset, bounds);
            ui.close();
        }
        if self.rect.is_some() && !self.is_crop {
            ui.separator();
            if ui
                .checkbox(&mut self.options.keep, tr("Keep ratio for next captures"))
                .changed()
                && self.options.keep
            {
                self.options.remembered = self.preset;
            }
            ui.horizontal(|ui| {
                ui.label(tr("Units"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.selectable_value(&mut self.options.points, true, "pt");
                    ui.selectable_value(&mut self.options.points, false, "px");
                });
            });
            ui.separator();
            let button = Button::new(tr("Auto-adjust selection")).shortcut_text(&self.adjust_key);
            if ui.add_sized([ui.available_width(), 28.], button).clicked() {
                self.adjust_requested = true;
                ui.close();
            }
        }
    }

    pub fn resolution(&mut self, ui: &mut Ui, bounds: Region) -> bool {
        let original = self.rect;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 30.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.;
                if self.options.points {
                    ui.spacing_mut().interact_size.x = 46.;
                }
                if let Some(rect) = original {
                    let scale = if self.options.points {
                        self.scale()
                    } else {
                        1.
                    };
                    let display = |n: u32| ((n as f32 / scale).round() as u32).max(1);
                    let (mut w, mut h) = (display(rect.w), display(rect.h));
                    let min = display(2);
                    let width = ui.add(
                        DragValue::new(&mut w)
                            .speed(1.)
                            .range(min..=display(bounds.w).max(min)),
                    );
                    ui.weak("×");
                    let height = ui.add(
                        DragValue::new(&mut h)
                            .speed(1.)
                            .range(min..=display(bounds.h).max(min)),
                    );
                    if self.options.points {
                        ui.weak("pt");
                    }
                    if width.changed() || height.changed() {
                        self.change_size(bounds, w, h, width.changed());
                    }
                }
                let button = icon_button(
                    ui,
                    "aspectratio",
                    "Aspect ratio & resolution presets",
                    self.preset != Preset::Free,
                );
                if original.is_none() && self.preset != Preset::Free {
                    ui.label(self.preset.label());
                }
                Popup::menu(&button)
                    .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ScrollArea::vertical()
                            .max_height((ui.ctx().content_rect().height() - 60.).max(100.))
                            .show(ui, |ui| self.preset_menu(ui, bounds));
                    });
            },
        );
        self.rect != original
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aspect_uses_the_fixed_corner_in_all_directions() {
        let b = Region::new(0, 0, 500, 400);
        for p in [(450, 350), (50, 350), (25, 25), (499, 0)] {
            let r = constrained((250, 200), p, b, Some(16. / 9.));
            assert!((r.w as f32 - 16. * r.h as f32 / 9.).abs() < 1.5);
            assert_eq!(Some(r), r.clip(b));
            assert!(r.x == 250 || r.right() == 250);
            assert!(r.y == 200 || r.bottom() == 200);
        }
    }
    #[test]
    fn resize_only_changes_grabbed_edge() {
        let b = Region::new(0, 0, 500, 500);
        let r = Region::new(100, 100, 50, 80);
        assert_eq!(
            resized(r, (-9, 20), (-1, 0), b, None, &mut EdgeSnap::new(None, 1.)),
            Region::new(91, 100, 59, 80)
        );
        assert_eq!(
            resized(r, (7, -8), (0, 1), b, None, &mut EdgeSnap::new(None, 1.)),
            Region::new(100, 100, 50, 72)
        );
    }
    #[test]
    fn scaled_edge_round_trip() {
        let mut s = Surface {
            bounds: Rect::from_min_size(pos2(50., 22.), vec2(2560., 1440.)),
            desktop: Region::new(-1280, -90, 3840, 2160),
            monitor: Region::new(-1280, -90, 3840, 2160),
            cursor: None,
            windows: &[],
            edges: None,
            crop: true,
        };
        let r = Region::new(199, 311, 701, 857);
        let area = s.map(r);
        assert_eq!(s.point(area.min), (r.x, r.y));
        assert_eq!(s.point(area.max), (r.right(), r.bottom()));
        s.cursor = Some((s.desktop.x + r.x, s.desktop.y + r.y));
        assert_eq!(s.pointer_pixel(area.max), (r.x, r.y));
    }

    const BOUNDS: Region = Region::new(0, 0, 320, 240);

    fn boundaries(f: impl Fn(u32, u32) -> bool) -> BoundarySnapIndex {
        let image = image::RgbaImage::from_fn(BOUNDS.w, BOUNDS.h, |x, y| {
            let c = if f(x, y) { 245 } else { 20 };
            image::Rgba([c, c, c, 255])
        });
        BoundarySnapIndex::new(std::sync::Arc::new(image)).unwrap()
    }

    #[test]
    fn auto_adjust_snaps_four_edges_and_clears_only_the_active_lock() {
        let index = boundaries(|x, y| (68..252).contains(&x) && (60..180).contains(&y));
        let mut s = Selection::new(2, false);
        s.rect = Some(Region::new(50, 44, 214, 150));
        s.options.before = Some(Preset::Ratio(4, 3));
        s.preset = Preset::Ratio(4, 3);
        s.adjust_requested = true;
        s.snapped_window = Some(window(BOUNDS));
        assert_eq!(s.auto_adjust(&index, BOUNDS), Some(Adjustment::Adjusted));
        assert_eq!(s.rect, Some(Region::new(68, 60, 184, 120)));
        assert!(!s.adjust_requested && s.snapped_window.is_none());
        assert_eq!(s.preset, Preset::Free);
        assert_eq!(s.options.initial(), Preset::Ratio(4, 3));
        assert_eq!(s.auto_adjust(&index, BOUNDS), Some(Adjustment::Aligned));
    }

    #[test]
    fn no_edges_crops_and_collapsed_axes_keep_their_bounds() {
        let mut s = Selection::new(2, false);
        let rect = Region::new(140, 60, 35, 100);
        s.rect = Some(rect);
        s.preset = Preset::Ratio(3, 4);
        assert_eq!(
            s.auto_adjust(&boundaries(|_, _| false), BOUNDS),
            Some(Adjustment::NoEdges)
        );
        let index = boundaries(|x, _| x >= 160);
        assert_eq!(s.auto_adjust(&index, BOUNDS), Some(Adjustment::Aligned));
        assert_eq!(s.rect, Some(rect));
        assert_eq!(s.preset, Preset::Ratio(3, 4));
        s.is_crop = true;
        s.rect = Some(Region::new(152, 80, 123, 80));
        assert_eq!(s.auto_adjust(&index, BOUNDS), None);
        s.is_crop = false;
        assert_eq!(s.auto_adjust(&index, BOUNDS), Some(Adjustment::Adjusted));
        assert_eq!(s.rect, Some(Region::new(160, 80, 115, 80)));
    }

    #[test]
    fn move_snap_uses_closest_side_without_resizing() {
        let edges = boundaries(|x, y| (68..252).contains(&x) && (60..180).contains(&y));
        let rect = Region::new(65, 64, 185, 115);
        let mut snap = EdgeSnap::new(Some(&edges), 1.);
        assert_eq!(
            move_snap(rect, BOUNDS, &mut snap),
            Region::new(67, 65, 185, 115)
        );
        assert_eq!(snap.guides, [Some(252), Some(180)]);
        assert_eq!(move_snap(rect, BOUNDS, &mut EdgeSnap::new(None, 1.)), rect);
    }

    #[test]
    fn corner_snap_uses_the_original_spans_and_a_four_point_radius() {
        let edges = boundaries(|x, y| {
            (x >= 180 && (50..=90).contains(&y)) || (y >= 180 && (80..=120).contains(&x))
        });
        let original = Region::new(80, 50, 40, 40);
        let mut high = EdgeSnap::new(Some(&edges), 2.);
        assert_eq!(
            resized(original, (53, 83), (1, 1), BOUNDS, None, &mut high),
            Region::new(80, 50, 100, 130)
        );
        assert_eq!(high.guides, [Some(180), Some(180)]);
        let mut low = EdgeSnap::new(Some(&edges), 1.);
        assert_eq!(
            resized(original, (55, 85), (1, 1), BOUNDS, None, &mut low),
            Region::new(80, 50, 95, 125)
        );
        assert_eq!(low.guides, [None, None]);
        let mut ratio = EdgeSnap::new(Some(&edges), 2.);
        let _ = resized(original, (53, 83), (1, 1), BOUNDS, Some(1.), &mut ratio);
        assert_eq!(ratio.guides, [None, None]);
        let mut plain = EdgeSnap::new(None, 1.5);
        assert_eq!(
            resized(original, (95, 105), (-1, -1), BOUNDS, None, &mut plain),
            Region::new(105, 75, 15, 15)
        );
    }

    #[test]
    fn preselection_settings_round_trip_and_override_remembered_ratio() {
        let mut prefs = Prefs::default();
        prefs.set("keepAspectRatio", true);
        prefs.set("keepAspectRatioValue", 16. / 9.);
        let mut s = Selection::new(2, false);
        s.load_presets(&prefs);
        assert_eq!(s.preset, Preset::Ratio(16, 9));
        let old = prefs.clone();
        s.save_presets(&mut prefs);
        assert_eq!(prefs, old);
        for (preset, kind) in [
            (Preset::Free, 1),
            (Preset::Ratio(3, 4), 2),
            (Preset::Exact(800, 600), 3),
        ] {
            s.choose_preset(preset, BOUNDS);
            assert_eq!(s.rect, None);
            s.save_presets(&mut prefs);
            assert_eq!(prefs.int("preSelectionResolutionPresetKind", 0), kind);
            let mut loaded = Selection::new(2, false);
            loaded.load_presets(&prefs);
            assert_eq!(loaded.preset, preset);
            assert_eq!(loaded.options.remembered, Preset::Ratio(16, 9));
        }
        assert_eq!(prefs.int("preSelectionResolutionPresetWidth", 0), 800);
        assert_eq!(prefs.int("preSelectionResolutionPresetHeight", 0), 600);
    }

    #[test]
    fn point_edits_keep_the_box_centered_and_exact_sizes_unlock_it() {
        let mut s = Selection::new(2, false);
        s.rect = Some(Region::new(40, 40, 240, 160));
        s.pixel_scale = 2.;
        s.options.points = true;
        s.options.keep = true;
        s.choose_preset(Preset::Ratio(16, 9), BOUNDS);
        assert_eq!(s.rect.unwrap().center(), BOUNDS.center());
        s.change_size(BOUNDS, 80, 68, true);
        assert_eq!(s.rect, Some(Region::new(80, 75, 160, 90)));
        s.change_size(BOUNDS, 80, 54, false);
        assert_eq!(s.rect, Some(Region::new(64, 66, 192, 108)));
        s.choose_preset(Preset::Exact(1920, 1080), BOUNDS);
        assert_eq!(s.rect, Some(Region::new(0, 30, 320, 180)));
        assert_eq!(s.preset, Preset::Free);
        let mut prefs = Prefs::default();
        s.save_presets(&mut prefs);
        assert!(prefs.flag("resolutionUnitIsPoints", false));
        assert_eq!(Presets::load(&prefs).initial(), Preset::Ratio(16, 9));
    }

    #[test]
    fn aspect_lock_centers_the_cross_axis_on_a_single_side_drag() {
        let original = Region::new(80, 80, 160, 80);
        let side = resized(
            original,
            (40, 12),
            (1, 0),
            BOUNDS,
            Some(2.),
            &mut EdgeSnap::new(None, 1.),
        );
        assert_eq!(side, Region::new(80, 70, 200, 100));
        let top = resized(
            original,
            (32, -10),
            (0, -1),
            BOUNDS,
            Some(2.),
            &mut EdgeSnap::new(None, 1.),
        );
        assert_eq!(top, Region::new(70, 70, 180, 90));
    }

    fn input(ctx: &Context, s: &mut Selection, crop: bool, events: Vec<Event>) -> Change {
        simulate(
            ctx,
            s,
            Surface {
                bounds: Rect::from_min_size(Pos2::ZERO, vec2(320., 240.)),
                desktop: BOUNDS,
                monitor: BOUNDS,
                cursor: None,
                windows: &[],
                edges: None,
                crop,
            },
            events,
        )
    }

    fn simulate(
        ctx: &Context,
        s: &mut Selection,
        surface: Surface<'_>,
        events: Vec<Event>,
    ) -> Change {
        let mut change = Change::Idle;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(surface.bounds),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    change = s.interact(ui, &surface, false, |_| false);
                });
            },
        );
        change
    }

    fn window(bounds: Region) -> SnapWindow {
        SnapWindow {
            bounds,
            id: 42,
            process_id: 21,
            allow_elements: false,
        }
    }
    fn mouse(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    fn right(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_quick_drag_starts_where_the_button_went_down() {
        let ctx = Context::default();
        let mut s = Selection::new(2, false);
        let (start, moved, end) = (pos2(18., 42.), pos2(90., 80.), pos2(160., 102.));
        // Windows' pointer is always at the newest position, as in a real capture.
        let mut frame = |cursor: Pos2, events| {
            let surface = Surface {
                bounds: Rect::from_min_size(Pos2::ZERO, vec2(320., 240.)),
                desktop: BOUNDS,
                monitor: BOUNDS,
                cursor: Some((cursor.x as i32, cursor.y as i32)),
                windows: &[],
                edges: None,
                crop: false,
            };
            simulate(&ctx, &mut s, surface, events);
        };
        frame(start, vec![Event::PointerMoved(start)]);
        frame(moved, vec![mouse(start, true), Event::PointerMoved(moved)]);
        frame(end, vec![Event::PointerMoved(end)]);
        frame(end, vec![mouse(end, false)]);
        assert_eq!(s.rect, Some(Region::new(18, 42, 142, 60)));
    }

    #[test]
    fn right_click_anchors_until_either_button_commits_or_escape_resets() {
        for finish in [mouse(pos2(191., 142.), true), right(pos2(191., 142.), true)] {
            let ctx = Context::default();
            let mut s = Selection::new(2, false);
            let a = pos2(18., 42.);
            input(&ctx, &mut s, false, vec![Event::PointerMoved(a)]);
            assert_eq!(
                input(&ctx, &mut s, false, vec![right(a, true)]),
                Change::Dragging
            );
            assert_eq!(
                input(&ctx, &mut s, false, vec![right(a, false)]),
                Change::Dragging
            );
            input(
                &ctx,
                &mut s,
                false,
                vec![Event::PointerMoved(pos2(160., 102.))],
            );
            assert_eq!(s.rect, Some(Region::new(18, 42, 142, 60)));
            assert_eq!(input(&ctx, &mut s, false, vec![finish]), Change::Committed);
            assert_eq!(s.rect, Some(Region::new(18, 42, 173, 100)));
            assert!(!s.allow_detach);
        }
        let ctx = Context::default();
        let mut s = Selection::new(2, false);
        let start = pos2(61., 112.);
        input(&ctx, &mut s, false, vec![Event::PointerMoved(start)]);
        input(&ctx, &mut s, false, vec![right(start, true)]);
        input(
            &ctx,
            &mut s,
            false,
            vec![right(start, false), Event::PointerMoved(pos2(120., 137.))],
        );
        input(
            &ctx,
            &mut s,
            false,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(s.rect.is_none() && !s.dragging());
    }

    #[test]
    fn clicking_the_dimmed_desktop_does_not_discard_an_annotated_selection() {
        let ctx = Context::default();
        let mut s = Selection::new(2, false);
        let before = Region::new(80, 70, 140, 120);
        s.rect = Some(before);
        let p = pos2(25., 26.);
        input(&ctx, &mut s, false, vec![Event::PointerMoved(p)]);
        input(&ctx, &mut s, false, vec![mouse(p, true)]);
        input(&ctx, &mut s, false, vec![mouse(p, false)]);
        assert_eq!(s.rect, Some(before));
        assert!(!s.dragging());
    }

    fn menu_frame(
        ctx: &Context,
        s: &mut Selection,
        events: Vec<Event>,
    ) -> (Pos2, Vec<(String, Pos2)>) {
        let mut button = Pos2::ZERO;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 640.))),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            let area = egui::Area::new(Id::new("resolution-menu-test"))
                .movable(false)
                .fixed_pos(pos2(200., 60.))
                .show(ctx, |ui| s.resolution(ui, BOUNDS));
            button = area.response.rect.right_center() - vec2(15., 0.);
        });
        let labels = output
            .shapes
            .into_iter()
            .filter_map(|shape| {
                let Shape::Text(text) = shape.shape else {
                    return None;
                };
                let center = text.pos + text.galley.size() * 0.5;
                shape
                    .clip_rect
                    .contains(center)
                    .then(|| (text.galley.text().to_owned(), center))
            })
            .collect();
        (button, labels)
    }

    #[test]
    fn resolution_popup_exposes_adjustment_only_for_an_active_capture() {
        for (selected, crop) in [(false, false), (true, false), (true, true)] {
            let ctx = Context::default();
            let mut s = Selection::new(2, false);
            s.rect = selected.then_some(Region::new(20, 20, 160, 90));
            s.is_crop = crop;
            menu_frame(&ctx, &mut s, vec![]);
            let (button, _) = menu_frame(&ctx, &mut s, vec![]);
            let click = |s: &mut Selection, at: Pos2| {
                menu_frame(&ctx, s, vec![Event::PointerMoved(at)]);
                menu_frame(&ctx, s, vec![mouse(at, true)]);
                menu_frame(&ctx, s, vec![mouse(at, false)]);
            };
            click(&mut s, button);
            menu_frame(&ctx, &mut s, vec![]);
            let (_, labels) = menu_frame(&ctx, &mut s, vec![]);
            let find = |key: &str| {
                labels
                    .iter()
                    .find(|(text, _)| *text == tr(key))
                    .map(|(_, p)| *p)
            };
            assert!(
                find("16 : 9").is_some(),
                "preset menu missing at {button:?}: {labels:?}"
            );
            let adjust = find("Auto-adjust selection");
            assert_eq!(adjust.is_some(), selected && !crop);
            if let Some(pos) = adjust {
                click(&mut s, pos);
                assert!(s.adjust_requested);
            } else {
                click(&mut s, find("4 : 3").unwrap());
                assert_eq!(s.preset, Preset::Ratio(4, 3));
                assert_eq!(s.rect.is_some(), selected);
            }
        }
    }

    #[test]
    fn a_fixed_preselection_centers_on_the_pointer_and_commits_on_click() {
        let ctx = Context::default();
        let mut s = Selection::new(0, false);
        s.choose_preset(Preset::Exact(120, 80), BOUNDS);
        let point = pos2(275., 100.);
        input(&ctx, &mut s, false, vec![Event::PointerMoved(point)]);
        assert_eq!(s.hover, Some(Region::new(200, 60, 120, 80)));
        input(&ctx, &mut s, false, vec![mouse(point, true)]);
        assert_eq!(
            input(&ctx, &mut s, false, vec![mouse(point, false)]),
            Change::Committed
        );
        assert_eq!(s.rect, Some(Region::new(200, 60, 120, 80)));
        assert!(s.snapped_window.is_none());
        assert_eq!(s.preset, Preset::Free);
    }

    #[test]
    fn snap_click_uses_the_press_monitor_and_five_logical_points() {
        let desktop = Region::new(-160, 0, 320, 240);
        let left = Region::new(-160, 0, 160, 240);
        let target = window(Region::new(-100, 30, 200, 130));
        for (scale, by, clicks) in [
            (1., 5, true),
            (1., 6, false),
            (2., 10, true),
            (2., 11, false),
        ] {
            let ctx = Context::default();
            let mut selection = Selection::new(0, false);
            selection.pixel_scale = scale;
            let bounds = Rect::from_min_size(Pos2::ZERO, vec2(320., 240.) / scale);
            let start = pos2(120., 90.) / scale;
            let end = start + vec2(by as f32 / scale, 0.);
            let mut frame = |events| {
                simulate(
                    &ctx,
                    &mut selection,
                    Surface {
                        bounds,
                        desktop,
                        monitor: left,
                        cursor: None,
                        windows: &[target],
                        edges: None,
                        crop: false,
                    },
                    events,
                )
            };
            frame(vec![Event::PointerMoved(start)]);
            frame(vec![mouse(start, true)]);
            frame(vec![Event::PointerMoved(end)]);
            assert_eq!(frame(vec![mouse(end, false)]), Change::Committed);
            if clicks {
                assert_eq!(selection.rect, Some(Region::new(60, 30, 100, 130)));
                assert_eq!(selection.snapped_window.unwrap().id, target.id);
            } else {
                assert_eq!(selection.rect, Some(Region::new(120, 90, by, scale as u32)));
                assert!(selection.snapped_window.is_none());
            }
        }
    }

    #[test]
    fn fixed_selection_fits_one_monitor_even_when_dragged_off_it() {
        let ctx = Context::default();
        let left = Region::new(0, 0, 160, 240);
        let right = Region::new(160, 0, 160, 240);
        let mut selection = Selection::new(0, false);
        selection.choose_preset(Preset::Exact(180, 90), left);
        let mut frame = |monitor, events| {
            simulate(
                &ctx,
                &mut selection,
                Surface {
                    bounds: Rect::from_min_size(Pos2::ZERO, vec2(320., 240.)),
                    desktop: BOUNDS,
                    monitor,
                    cursor: None,
                    windows: &[],
                    edges: None,
                    crop: false,
                },
                events,
            )
        };
        let start = pos2(152., 80.);
        let end = pos2(220., 150.);
        frame(left, vec![Event::PointerMoved(start)]);
        frame(left, vec![mouse(start, true)]);
        frame(right, vec![Event::PointerMoved(end)]);
        frame(right, vec![mouse(end, false)]);
        assert_eq!(selection.rect, Some(Region::new(0, 110, 160, 80)));

        selection.choose_preset(Preset::Exact(250, 200), left);
        assert!(
            selection
                .rect
                .is_some_and(|rect| rect.clip(left) == Some(rect))
        );
    }

    #[test]
    fn capture_grips_have_distinct_edge_and_corner_reach() {
        let rect = Rect::from_min_max(pos2(40., 50.), pos2(150., 170.));
        assert_eq!(handle(rect, pos2(90., 53.)), Some((0, -1)));
        assert_eq!(handle(rect, pos2(90., 54.)), None);
        assert_eq!(handle(rect, pos2(43., 43.)), Some((-1, -1)));
        assert_eq!(handle(rect, pos2(43., 42.)), None);
        assert_eq!(handle(rect, pos2(47., 57.)), Some((-1, -1)));
        assert_eq!(handle(rect, pos2(48., 57.)), None);
    }

    #[test]
    fn remapped_move_follows_the_pointer_until_key_up() {
        let ctx = Context::default();
        let mut prefs = Prefs::default();
        ToolAction::Move.set_key(&mut prefs, "j");
        let mut s = Selection::new(2, false);
        s.load_presets(&prefs);
        s.rect = Some(Region::new(80, 60, 140, 90));
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        input(
            &ctx,
            &mut s,
            false,
            vec![Event::PointerMoved(pos2(120., 100.))],
        );
        assert_eq!(
            input(&ctx, &mut s, false, vec![key(Key::Space, true)]),
            Change::Idle
        );
        assert_eq!(
            input(
                &ctx,
                &mut s,
                false,
                vec![key(Key::Space, false), key(Key::J, true)]
            ),
            Change::Dragging
        );
        input(
            &ctx,
            &mut s,
            false,
            vec![Event::PointerMoved(pos2(137., 123.))],
        );
        assert_eq!(
            input(&ctx, &mut s, false, vec![key(Key::J, false)]),
            Change::Committed
        );
        assert_eq!(s.rect, Some(Region::new(97, 83, 140, 90)));
        assert!(!s.dragging());
    }

    #[test]
    fn crops_still_move_and_resize_with_the_pointer() {
        let ctx = Context::default();
        let mut s = Selection::new(2, true);
        s.rect = Some(Region::new(32, 24, 160, 90));
        for (from, to) in [
            (pos2(80., 60.), pos2(100., 72.)),
            (pos2(212., 90.), pos2(230., 90.)),
        ] {
            input(&ctx, &mut s, true, vec![Event::PointerMoved(from)]);
            input(&ctx, &mut s, true, vec![mouse(from, true)]);
            input(&ctx, &mut s, true, vec![Event::PointerMoved(to)]);
            assert_eq!(
                input(&ctx, &mut s, true, vec![mouse(to, false)]),
                Change::Committed
            );
        }
        assert!(s.is_crop);
        assert_eq!(s.rect, Some(Region::new(52, 36, 178, 90)));
    }
}
