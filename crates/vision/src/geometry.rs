use std::ops::Range;

/// Half-open rectangle in physical image pixels, origin at the top left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    /// Rectangle in the pixel format used by the canvas annotation tools.
    pub fn xywh(self) -> [f32; 4] {
        [self.x, self.y, self.width, self.height].map(|v| v as f32)
    }

    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn edges(left: u32, top: u32, right: u32, bottom: u32) -> Self {
        Self::new(
            left,
            top,
            right.saturating_sub(left),
            bottom.saturating_sub(top),
        )
    }

    pub(crate) fn enclosing(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        if ![left, top, right, bottom].into_iter().all(f32::is_finite) {
            return Self::default();
        }
        Self::edges(
            left.floor() as u32,
            top.floor() as u32,
            right.ceil() as u32,
            bottom.ceil() as u32,
        )
    }

    pub(crate) fn valid(self) -> bool {
        self.width > 0 && self.height > 0
    }
    pub(crate) fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }
    pub(crate) fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }
    pub(crate) fn mid_x(self) -> u32 {
        self.x.saturating_add(self.width / 2)
    }
    pub(crate) fn mid_y(self) -> u32 {
        self.y.saturating_add(self.height / 2)
    }
    pub(crate) fn area(self) -> u64 {
        self.width as u64 * self.height as u64
    }

    pub(crate) fn contains_center(self, r: Self) -> bool {
        (self.x..self.right()).contains(&r.mid_x()) && (self.y..self.bottom()).contains(&r.mid_y())
    }

    pub(crate) fn union(self, r: Self) -> Self {
        if !self.valid() {
            return r;
        }
        if !r.valid() {
            return self;
        }
        Self::edges(
            self.x.min(r.x),
            self.y.min(r.y),
            self.right().max(r.right()),
            self.bottom().max(r.bottom()),
        )
    }

    pub(crate) fn intersect(self, r: Self) -> Self {
        Self::edges(
            self.x.max(r.x),
            self.y.max(r.y),
            self.right().min(r.right()),
            self.bottom().min(r.bottom()),
        )
    }

    pub(crate) fn pad(self, n: u32, (width, height): (u32, u32)) -> Self {
        if !self.valid() {
            return Self::default();
        }
        Self::edges(
            self.x.saturating_sub(n),
            self.y.saturating_sub(n),
            self.right().saturating_add(n).min(width),
            self.bottom().saturating_add(n).min(height),
        )
    }
}

/// Evenly spaced tiles keep overlap at least `overlap` pixels without a tiny
/// last tile. Use 64-bit math for very tall stitched captures.
pub(crate) fn tiles(
    width: u32,
    height: u32,
    size: u32,
    overlap: u32,
) -> impl Iterator<Item = Rect> {
    rectangular_tiles(width, height, (size, size), overlap)
}

pub(crate) fn rectangular_tiles(
    width: u32,
    height: u32,
    size: (u32, u32),
    overlap: u32,
) -> impl Iterator<Item = Rect> {
    let spans = move |length: u32, size: u32| {
        let count = length
            .saturating_sub(overlap)
            .div_ceil(size - overlap)
            .max(1) as u64;
        let span = (length as u64 + (count - 1) * overlap as u64).div_ceil(count) as u32;
        (0..count).map(move |i| {
            let offset = i * (length - span) as u64 / (count - 1).max(1);
            (offset as u32, span)
        })
    };
    spans(height, size.1)
        .flat_map(move |(y, h)| spans(width, size.0).map(move |(x, w)| Rect::new(x, y, w, h)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// UTF-8 byte offset in the containing line or scan.
    pub start: usize,
    pub bounds: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub words: Vec<Word>,
    pub bounds: Rect,
}

impl Line {
    /// Cover whole words intersecting a byte range. If a non-space character
    /// has no OCR bounds, callers should redact the entire line.
    pub fn bounds_for(&self, range: Range<usize>) -> Option<Rect> {
        if range.is_empty() || self.text.get(range.clone()).is_none() {
            return None;
        }
        let mut covered = range.start;
        let mut bounds = Rect::default();
        for word in &self.words {
            if word.start >= range.end {
                break;
            }
            let end = word.start.checked_add(word.text.len())?;
            if end <= covered || !word.bounds.valid() {
                continue;
            }
            if self.text.get(word.start..end)? != word.text
                || (word.start > covered && !self.text.get(covered..word.start)?.trim().is_empty())
            {
                return None;
            }
            bounds = bounds.union(word.bounds);
            covered = end.min(range.end);
        }
        (bounds.valid() && self.text.get(covered..range.end)?.trim().is_empty()).then_some(bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_word_or_invalid_range_is_not_a_partial_redaction() {
        let text = "🧾 left user@example.com done";
        let left = Rect::new(10, 4, 12, 6);
        let email = Rect::new(24, 4, 90, 6);
        let line = Line {
            text: text.into(),
            bounds: Rect::new(1, 4, 140, 6),
            words: vec![
                Word {
                    text: "left".into(),
                    start: 5,
                    bounds: left,
                },
                Word {
                    text: "user@example.com".into(),
                    start: 10,
                    bounds: email,
                },
            ],
        };
        assert_eq!(line.bounds_for(12..24), Some(email));
        assert_eq!(line.bounds_for(5..26), Some(left.union(email)));
        assert_eq!(line.bounds_for(9..10), None);
        assert_eq!(line.bounds_for(0..26), None);
        assert_eq!(line.bounds_for(1..10), None);
        assert_eq!(line.bounds_for(10..text.len()), None);
        assert_eq!(line.bounds_for(4..usize::MAX), None);
    }

    #[test]
    fn cover_fractional_border_pixels_and_clip_to_capture() {
        assert_eq!(
            Rect::enclosing(-0.5, 1.9, 6.2, 9.01).pad(2, (8, 15)),
            Rect::new(0, 0, 8, 12)
        );
        assert!(!Rect::enclosing(f32::NAN, 0., 10., 15.).valid());
        assert!(!Rect::default().pad(20, (40, 40)).valid());
        assert!(!Rect::new(u32::MAX, 0, 20, 25).pad(4, (300, 300)).valid());
    }

    #[test]
    fn tiling_overlaps_and_covers_each_border() {
        for width in [1, 500, 1920, 1921, 4000, 38_999, 812_331] {
            let areas: Vec<_> = tiles(width, 630, 1920, 400).collect();
            assert_eq!(areas.first().unwrap().x, 0);
            assert_eq!(areas.last().unwrap().right(), width);
            assert!(areas.iter().all(|r| r.width <= 1920 && r.height == 630));
            assert!(areas.windows(2).all(|r| r[0].right() >= r[1].x + 400));
        }
    }
}
