//! PP-OCRv5 proposes text regions. Windows OCR confirms which regions are
//! text and which are icons. Fitting each word to the surrounding ink is
//! important for redaction because Windows often drops leading letters.
mod regions;
#[cfg(test)]
mod tests;
use crate::{Line, Rect, Word, on_white};
use image::RgbaImage;
pub(crate) use regions::detect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Margin {
    Wide,
    Tight,
    NoLeft,
    NoRight,
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

fn is_text(text: &str) -> bool {
    letters(text) >= 2 || text.chars().any(char::is_numeric)
}

fn read_text(text: &str) -> bool {
    is_text(text)
        && text
            .chars()
            .any(|c| c.is_alphanumeric() && !"0oOQD".contains(c))
}

pub(crate) fn reading_order(mut lines: Vec<Line>) -> Vec<Line> {
    lines.sort_by_key(|line| line.bounds.y);
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        if let Some(row) = rows
            .iter_mut()
            .rev()
            .find(|row| row[0].bounds.bottom() >= line.bounds.mid_y())
        {
            row.push(line);
        } else {
            rows.push(vec![line]);
        }
    }
    rows.into_iter()
        .flat_map(|mut row| {
            row.sort_by_key(|line| line.bounds.x);
            row
        })
        .collect()
}

fn join(lines: Vec<Line>, bounds: Rect) -> Line {
    let mut joined = Line {
        text: String::new(),
        words: Vec::new(),
        bounds,
    };
    for part in lines {
        if !joined.text.is_empty() {
            joined.text.push(' ');
        }
        let offset = joined.text.len();
        joined.text.push_str(&part.text);
        joined.words.extend(part.words.into_iter().map(|mut w| {
            w.start += offset;
            w
        }));
    }
    joined
}

/// Preserve the original separators, including punctuation and the absence
/// of spaces in scripts such as Chinese.
fn subset(line: &Line, words: Vec<&Word>) -> Option<Line> {
    let start = words.first()?.start;
    let last = words.last()?;
    let end = last.start.checked_add(last.text.len())?;
    let text = line.text.get(start..end)?.to_owned();
    let bounds = words.iter().map(|w| w.bounds).reduce(Rect::union)?;
    let words = words
        .into_iter()
        .cloned()
        .map(|mut w| {
            w.start -= start;
            w
        })
        .collect();
    Some(Line {
        text,
        words,
        bounds,
    })
}

fn fit_words(line: &mut Line) {
    let area = line.bounds;
    let mut index: Vec<_> = (0..line.words.len()).collect();
    index.sort_by_key(|&i| line.words[i].bounds.x);
    let mut previous = area.x;
    for (order, &i) in index.iter().enumerate() {
        let b = line.words[i].bounds;
        let next = index
            .get(order + 1)
            .map_or(area.right(), |&j| line.words[j].bounds.x);
        let (top, bottom) = if area.height <= b.height.saturating_mul(2) {
            (area.y.min(b.y), area.bottom().max(b.bottom()))
        } else {
            (b.y, b.bottom())
        };
        line.words[i].bounds = Rect::edges(
            previous.max(area.x).min(b.x),
            top,
            next.min(area.right()).max(b.right()),
            bottom,
        );
        previous = b.right();
    }
}

/// Return the last joined ink and any ink beyond the first gap.
fn walk(ink: &[bool], start: usize, step: isize, gap: usize) -> (usize, Option<usize>) {
    let mut index = start;
    let mut reached = start;
    let mut blank = 0;
    let mut beyond = None;
    while let Some(i) = index.checked_add_signed(step).filter(|&i| i < ink.len()) {
        index = i;
        if !ink[i] {
            blank += 1;
            continue;
        }
        if blank >= gap || beyond.is_some() {
            beyond = Some(i);
        } else {
            reached = i;
        }
        blank = 0;
    }
    (reached, beyond)
}

struct Ink {
    area: Rect,
    mask: Vec<bool>,
}

impl Ink {
    fn new(image: &RgbaImage, area: Rect) -> Self {
        // Approximate the background by the mode of 12-bit RGB samples,
        // without making assumptions about dark mode or colored labels.
        let mut histogram = [0u32; 4096];
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let [r, g, b] = on_white(image[(x, y)].0).map(|v| (v >> 4) as usize);
                histogram[(r << 8) | (g << 4) | b] += 1;
            }
        }
        let mode = histogram
            .iter()
            .enumerate()
            .max_by_key(|&(_, count)| count)
            .unwrap()
            .0;
        let base = [8, 4, 0].map(|shift| (((mode >> shift) & 15) * 16 + 8) as u8);
        let mut mask = Vec::with_capacity(area.area() as usize);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let rgb = on_white(image[(x, y)].0);
                let distance: u16 = (0..3).map(|i| rgb[i].abs_diff(base[i]) as u16).sum();
                mask.push(distance > 72);
            }
        }
        Self { area, mask }
    }

    fn columns(&self, words: Rect) -> Vec<bool> {
        let stride = self.area.width as usize;
        let mut columns = vec![false; stride];
        for y in words.y..words.bottom() {
            let offset = (y - self.area.y) as usize * stride;
            for (x, column) in columns.iter_mut().enumerate() {
                *column |= self.mask[offset + x];
            }
        }
        columns
    }

    fn vertical(&self, left: u32, right: u32, words: Rect, gap: usize) -> (u32, u32) {
        let x0 = (left - self.area.x) as usize;
        let x1 = (right - self.area.x) as usize;
        let rows: Vec<_> = self
            .mask
            .chunks_exact(self.area.width as usize)
            .map(|row| row[x0..x1].contains(&true))
            .collect();
        let mut span = (words.y - self.area.y) as usize..(words.bottom() - self.area.y) as usize;
        let Some(first) = span.find(|&row| rows[row]) else {
            return (words.y, words.bottom());
        };
        let last = span.rfind(|&row| rows[row]).unwrap_or(first);
        let top = walk(&rows, first, -1, gap + 1).0 as u32 + self.area.y;
        let bottom = walk(&rows, last, 1, gap + 1).0 as u32 + self.area.y + 1;
        (top.min(words.y), bottom.max(words.bottom()))
    }
}

pub(crate) fn combine(
    image: &RgbaImage,
    original: &[Line],
    regions: &[Rect],
    complete: bool,
    mut read: impl FnMut(Rect, Margin) -> Vec<Line>,
) -> Vec<Line> {
    let mut read_crop = |rect: Rect, side: Margin| {
        let mut lines: Vec<_> = read(rect, side)
            .into_iter()
            .filter(|line| read_text(&line.text) && rect.contains_center(line.bounds))
            .collect();
        lines.sort_by_key(|line| line.bounds.x);
        lines
    };
    let mut output = Vec::new();
    let mut assigned: Vec<Vec<bool>> = original
        .iter()
        .map(|line| vec![false; line.words.len()])
        .collect();

    for &region in regions {
        let mut evidence = Vec::new();
        for (i, line) in original.iter().enumerate() {
            if !line.bounds.intersect(region).valid() {
                continue;
            }
            for (j, word) in line.words.iter().enumerate() {
                if region.contains_center(word.bounds) && is_text(&word.text) {
                    assigned[i][j] = true;
                    evidence.push(word.bounds);
                }
            }
        }
        let unseen = evidence.is_empty();
        let mut parts = if unseen {
            let found = read_crop(region, Margin::Wide);
            evidence.extend(found.iter().map(|line| line.bounds));
            found
        } else {
            Vec::new()
        };
        let Some(words) = evidence.iter().copied().reduce(Rect::union) else {
            continue;
        };
        evidence.sort_by_key(|b| b.height);
        let letter = evidence[evidence.len() / 2].height;
        let gap = ((letter as f32 * 0.42).round() as usize).max(2);
        let band = region.union(words);
        let ink = Ink::new(image, band);
        let columns = ink.columns(words);
        let (first, before) = walk(&columns, (words.x - band.x) as usize, -1, gap);
        let (last, after) = walk(&columns, (words.right() - band.x - 1) as usize, 1, gap);
        let mut left = band.x + first as u32;
        let mut right = band.x + last as u32 + 1;
        let mut read_bounds = words;
        if !unseen {
            let top = region.y.max(words.y.saturating_sub(letter));
            let bottom = region.bottom().min(words.bottom().saturating_add(letter));
            let mut prefix = Vec::new();
            let mut suffix = Vec::new();
            if let Some(x) = before {
                let start = band.x + x as u32;
                prefix = read_crop(Rect::edges(start, top, left, bottom), Margin::NoRight);
                if !prefix.is_empty() {
                    left = start;
                }
            }
            if let Some(x) = after {
                let end = band.x + x as u32 + 1;
                suffix = read_crop(Rect::edges(right, top, end, bottom), Margin::NoLeft);
                if !suffix.is_empty() {
                    right = end;
                }
            }
            for line in prefix.iter().chain(&suffix) {
                read_bounds = read_bounds.union(line.bounds);
            }
            let from = prefix
                .iter()
                .map(|line| line.bounds.right())
                .max()
                .unwrap_or(left);
            let to = suffix
                .iter()
                .map(|line| line.bounds.x)
                .min()
                .unwrap_or(right);
            let area = Rect::edges(from, words.y, to, words.bottom());
            // Include symbols among the recognized words, even though they
            // cannot establish that a toolbar icon is text by themselves.
            let mut middle: Vec<_> = original
                .iter()
                .filter_map(|line| {
                    subset(
                        line,
                        line.words
                            .iter()
                            .filter(|w| area.contains_center(w.bounds))
                            .collect(),
                    )
                })
                .collect();
            middle.sort_by_key(|line| line.bounds.x);
            parts.extend(prefix);
            parts.extend(middle);
            parts.extend(suffix);
        }
        let (top, bottom) = ink.vertical(
            left,
            right,
            words,
            ((letter as f32 * 0.15).round() as usize).max(1),
        );
        let bounds = Rect::edges(left, top, right, bottom);
        let mut line = join(parts, bounds);
        let missed = read_bounds
            .x
            .saturating_sub(left)
            .max(right.saturating_sub(read_bounds.right()));
        if complete && missed as f32 > letter as f32 * 0.4 {
            let retry = join(read_crop(bounds, Margin::Tight), bounds);
            if letters(&retry.text) > letters(&line.text) {
                line = retry;
            }
        }
        fit_words(&mut line);
        if !line.text.trim().is_empty() {
            output.push(line);
        }
    }

    for (line, flags) in original.iter().zip(assigned) {
        if line.words.is_empty() {
            if is_text(&line.text) {
                output.push(line.clone());
            }
            continue;
        }
        let outside: Vec<_> = line
            .words
            .iter()
            .zip(flags)
            .filter_map(|(word, placed)| (!placed && is_text(&word.text)).then_some(word))
            .collect();
        if let Some(rest) = subset(line, outside) {
            output.push(rest);
        }
    }
    reading_order(output)
}
