use crate::preview::thumbnail;
use image::{RgbaImage, imageops};
use std::sync::Arc;

use super::{
    Axis, Rect,
    assembly::Assembly,
    features::Samples,
    matcher::{Registration, register},
};

/// A single viewport update. Only [Outcome::Appended] requires refreshing the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Appended,
    NoMovement,
    /// Small motion is accumulated. Revisiting existing rows also yields Pending.
    Pending,
    NoMatch,
    /// The last complete result remains available via [ScrollStitcher::finish].
    LimitReached,
}

const REANCHOR_AFTER_FAILURES: usize = 8;
const MAX_PIXELS: usize = 100_000_000;
const MAX_VIEWPORT: u32 = 16_384;

struct Frame {
    image: Arc<RgbaImage>,
    samples: Samples,
    pointer: Option<Rect>,
}

struct Session {
    assembly: Assembly,
    reference: Frame,
    tail: Option<(Frame, Registration)>,
    last_shift: i32,
    frames_since_reference: usize,
    failures: usize,
}

impl Session {
    fn update(&mut self, current: Frame, forward: bool, initial: Option<Registration>) -> Outcome {
        self.frames_since_reference = self.frames_since_reference.saturating_add(1);
        let hint = if self.last_shift > 0 {
            self.last_shift * self.frames_since_reference.min(REANCHOR_AFTER_FAILURES) as i32
        } else {
            self.last_shift
        };
        let reg = initial.or_else(|| {
            // A short move at the very end of a repeating list can also look
            // like one more entire row. Preserve the first measurement.
            if let Some((last, matched)) = &self.tail
                && register(
                    &last.samples,
                    &current.samples,
                    0,
                    self.assembly.bottom,
                    false,
                )
                .is_some_and(|m| m.shift == 0)
            {
                return Some(matched.clone());
            }
            register(
                &self.reference.samples,
                &current.samples,
                hint,
                self.assembly.bottom,
                forward,
            )
        });
        let Some(reg) = reg else {
            self.failures += 1;
            if self.failures >= REANCHOR_AFTER_FAILURES {
                self.failures = 0;
                self.reference = current;
                self.frames_since_reference = 0;
                self.tail = None;
            }
            return Outcome::NoMatch;
        };
        self.failures = 0;
        if reg.shift == 0 {
            self.tail = None;
            return Outcome::NoMovement;
        }
        let min_step = 6
            .max(current.samples.height / 24)
            .min((current.samples.height / 8).max(1));
        if (reg.shift.unsigned_abs() as usize) < min_step {
            self.tail = Some((current, reg));
            return Outcome::Pending;
        }
        self.tail = None;
        self.commit(current, &reg)
    }

    fn commit(&mut self, frame: Frame, reg: &Registration) -> Outcome {
        let Some(grew) = self
            .assembly
            .add(&frame.image, &self.reference.image, reg, frame.pointer)
        else {
            return Outcome::LimitReached;
        };
        self.last_shift =
            reg.shift / (self.frames_since_reference.clamp(1, i32::MAX as usize) as i32);
        if reg.shift > 0 {
            self.last_shift = self.last_shift.max(1);
        }
        self.frames_since_reference = 0;
        self.reference = frame;
        if grew {
            Outcome::Appended
        } else {
            Outcome::Pending
        }
    }
    fn finish(mut self) -> RgbaImage {
        if let Some((last, reg)) = self.tail.take()
            && reg.shift > 0
            && (reg.shift >= 6 || reg.residual == 0.0)
        {
            self.commit(last, &reg);
        }
        self.assembly.finish(&self.reference.image)
    }
}

/// A sequence of overlapping RGBA screenshots of the same region. The first
/// successful match locks the axis and direction. A reverse scroll then
/// revisits existing pixels without adding duplicate rows.
///
/// Keep the stitcher on the capture worker and hand the UI a small [Self::preview].
/// The default budget is 100 megapixels (400 MB of completed RGBA pixels).
pub struct ScrollStitcher {
    seed: RgbaImage,
    size: (u32, u32),
    session: Option<Session>,
    axis: Option<Axis>,
    reverse: bool,
    pinned: bool,
    max_pixels: usize,
    limited: bool,
}

impl ScrollStitcher {
    pub fn new(first: RgbaImage) -> Self {
        Self {
            size: first.dimensions(),
            seed: first,
            session: None,
            axis: None,
            reverse: false,
            pinned: true,
            max_pixels: MAX_PIXELS,
            limited: false,
        }
    }

    /// Set when a wheel event already specifies the scrolling direction.
    pub fn with_axis(mut self, axis: Axis) -> Self {
        if self.session.is_none() {
            self.axis = Some(axis);
        }
        self
    }

    pub fn with_pinned_content(mut self, enabled: bool) -> Self {
        if self.session.is_none() {
            self.pinned = enabled;
        }
        self
    }

    /// Lower the default memory budget. The seed frame is always kept.
    pub fn with_pixel_limit(mut self, pixels: usize) -> Self {
        if self.session.is_none() {
            self.max_pixels = pixels.clamp(
                self.seed.as_raw().len() / 4,
                MAX_PIXELS.max(self.seed.as_raw().len() / 4),
            );
        }
        self
    }

    pub fn axis(&self) -> Option<Axis> {
        self.axis
    }
    pub fn appended_strips(&self) -> usize {
        self.session.as_ref().map_or(0, |s| s.assembly.strips)
    }

    /// The growing canvas dimensions, excluding the bottom banner held for finish.
    pub fn dimensions(&self) -> (u32, u32) {
        if let Some(s) = &self.session {
            let size = (s.assembly.width as u32, s.assembly.height as u32);
            if self.axis == Some(Axis::Horizontal) {
                (size.1, size.0)
            } else {
                size
            }
        } else {
            self.size
        }
    }

    pub fn push(&mut self, frame: RgbaImage) -> Outcome {
        self.push_with(frame, None, false)
    }

    /// Pointer bounds are `[x,y,width,height]` in the viewport. For a hovered
    /// Windows list item pass its full row bounds. Set forward only for
    /// application-driven wheel steps in the positive direction.
    pub fn push_with(
        &mut self,
        frame: RgbaImage,
        pointer: Option<[i32; 4]>,
        forward: bool,
    ) -> Outcome {
        if self.limited {
            return Outcome::LimitReached;
        }
        if frame.dimensions() != self.size || frame.is_empty() {
            return Outcome::NoMatch;
        }
        if self.size.0.max(self.size.1) > MAX_VIEWPORT || frame.as_raw().len() / 4 > MAX_PIXELS {
            return Outcome::LimitReached;
        }
        let outcome = if let Some(session) = &mut self.session {
            let axis = self.axis.expect("axis locked when sampling starts");
            let pointer = pointer_in(pointer, self.size, axis, self.reverse);
            let image = Arc::new(orient(frame, axis, self.reverse));
            let ignored = if axis == Axis::Vertical {
                pointer
            } else {
                None
            };
            let samples = Samples::new(&image, Axis::Vertical, ignored);
            session.update(
                Frame {
                    image,
                    samples,
                    pointer,
                },
                forward,
                None,
            )
        } else {
            self.begin(frame, pointer, forward)
        };
        if outcome == Outcome::LimitReached {
            self.limited = true;
        }
        outcome
    }

    fn begin(&mut self, frame: RgbaImage, pointer: Option<[i32; 4]>, forward: bool) -> Outcome {
        if self.seed == frame {
            return Outcome::NoMovement;
        }
        let mut valid = None;
        let mut still = false;
        let mut best = f32::INFINITY;
        for axis in [Axis::Vertical, Axis::Horizontal] {
            if self.axis.is_some_and(|chosen| chosen != axis) {
                continue;
            }
            let local = pointer_in(pointer, self.size, axis, false);
            let prev = Samples::new(&self.seed, axis, local);
            let cur = Samples::new(&frame, axis, local);
            let Some(reg) = register(&prev, &cur, 0, 0, forward) else {
                continue;
            };
            if reg.shift == 0 {
                still = true;
                continue;
            }
            if reg.residual < best {
                best = reg.residual;
                valid = Some((axis, reg, prev, cur));
                if best == 0.0 {
                    break;
                }
            }
        }
        let Some((axis, mut reg, mut prev, mut cur)) = valid else {
            return if still {
                Outcome::NoMovement
            } else {
                Outcome::NoMatch
            };
        };
        self.axis = Some(axis);
        self.reverse = reg.shift < 0;
        let first = Arc::new(orient(std::mem::take(&mut self.seed), axis, self.reverse));
        let image = Arc::new(orient(frame, axis, self.reverse));
        let pointer = pointer_in(pointer, self.size, axis, self.reverse);
        if self.reverse {
            let ignored = if axis == Axis::Vertical {
                pointer
            } else {
                None
            };
            prev = Samples::new(&first, Axis::Vertical, ignored);
            cur = Samples::new(&image, Axis::Vertical, ignored);
            let step = -reg.shift;
            reg = register(&prev, &cur, step, 0, true)
                .filter(|m| m.shift == step)
                .unwrap_or_else(|| Registration {
                    shift: step,
                    following: 0..cur.height - step as usize,
                    band: 0..cur.width,
                    ..Default::default()
                });
        }
        let mut state = Session {
            assembly: Assembly::new(Arc::clone(&first), self.pinned, self.max_pixels),
            reference: Frame {
                image: first,
                samples: prev,
                pointer,
            },
            tail: None,
            last_shift: 0,
            frames_since_reference: 0,
            failures: 0,
        };
        let outcome = state.update(
            Frame {
                image,
                samples: cur,
                pointer,
            },
            forward,
            Some(reg),
        );
        self.session = Some(state);
        outcome
    }

    /// Bounded-cost live preview. The scrolling canvas is sampled directly
    /// without flattening, cloning or transposing the full image on each step.
    pub fn preview(&self, max_dimension: u32) -> RgbaImage {
        if self.size.0 == 0 || self.size.1 == 0 {
            return self.seed.clone();
        }
        let (w, h) = self.dimensions();
        let scale = (max_dimension.max(1) as f64 / w.max(h) as f64).min(1.0);
        let pw = ((w as f64 * scale).round() as u32).max(1);
        let ph = ((h as f64 * scale).round() as u32).max(1);
        let Some(session) = &self.session else {
            return thumbnail(self.seed.as_raw(), self.size, (pw, ph));
        };
        let a = &session.assembly;
        let horizontal = self.axis == Some(Axis::Horizontal);
        let target = if horizontal { (ph, pw) } else { (pw, ph) };
        let mut small = thumbnail(&a.bytes, (a.width as u32, a.height as u32), target);
        if self.reverse {
            imageops::flip_vertical_in_place(&mut small);
        }
        if horizontal { transpose(&small) } else { small }
    }

    /// Merge the latest short step and held footer once, restoring the
    /// original orientation of horizontal and backward captures.
    pub fn finish(self) -> RgbaImage {
        let Some(state) = self.session else {
            return self.seed;
        };
        let mut result = state.finish();
        if self.reverse {
            imageops::flip_vertical_in_place(&mut result);
        }
        if self.axis == Some(Axis::Horizontal) {
            transpose(&result)
        } else {
            result
        }
    }
}

fn pointer_in(
    bounds: Option<[i32; 4]>,
    (w, h): (u32, u32),
    axis: Axis,
    reverse: bool,
) -> Option<Rect> {
    let [x, y, width, height] = bounds?;
    if width <= 0 || height <= 0 {
        return None;
    }
    let xs = x.max(0) as usize..(x.saturating_add(width).max(0) as usize).min(w as usize);
    let ys = y.max(0) as usize..(y.saturating_add(height).max(0) as usize).min(h as usize);
    if xs.is_empty() || ys.is_empty() {
        return None;
    }
    let (cols, rows, full) = if axis == Axis::Horizontal {
        (ys, xs, w as usize)
    } else {
        (xs, ys, h as usize)
    };
    Some(Rect::new(
        cols,
        if reverse {
            full - rows.end..full - rows.start
        } else {
            rows
        },
    ))
}

fn orient(image: RgbaImage, axis: Axis, reverse: bool) -> RgbaImage {
    let mut image = if axis == Axis::Horizontal {
        transpose(&image)
    } else {
        image
    };
    if reverse {
        imageops::flip_vertical_in_place(&mut image);
    }
    image
}

// Small tiles let both source and destination remain cache-friendly.
fn transpose(source: &RgbaImage) -> RgbaImage {
    let (w, h) = (source.width() as usize, source.height() as usize);
    let mut output = RgbaImage::new(h as u32, w as u32);
    let (src, _) = source.as_raw().as_chunks::<4>();
    let (dst, _) = output.as_mut().as_chunks_mut::<4>();
    for top in (0..h).step_by(32) {
        for left in (0..w).step_by(32) {
            for y in top..h.min(top + 32) {
                for x in left..w.min(left + 32) {
                    dst[x * h + y] = src[y * w + x];
                }
            }
        }
    }
    output
}
