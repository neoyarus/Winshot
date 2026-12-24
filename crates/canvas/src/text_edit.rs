//! Editing styled text in place: characters with a style each, a caret, a selection and an undo history of its own.

use std::ops::Range;
use std::sync::Arc;

use crate::color::Color;
use crate::geom::{Pt, Rect, pt};
use crate::model::{Annotation, RichText, TextAlign, TextRun, TextStyle};
use crate::text::Layout;

#[derive(Clone, PartialEq)]
struct Content {
    chars: Vec<(char, TextStyle)>,
    align: TextAlign,
    caret: usize,
    anchor: usize,
}

/// Edits of the same kind in a row undo together.
#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Typing,
    Deleting,
    Other,
}

pub(crate) struct TextEdit {
    content: Content,
    /// The style of the next typed letter.
    pub typing: TextStyle,
    /// The box in canvas units. Its height follows the text.
    pub frame: Rect,
    /// The annotation being changed, or `None` for new text.
    pub original: Option<Arc<Annotation>>,
    undo: Vec<Content>,
    redo: Vec<Content>,
    last: Option<Edit>,
    /// Where Up and Down aim, so they pass through short lines without drifting.
    goal_x: Option<f64>,
    /// Text the input method is still composing.
    preedit: Range<usize>,
    /// What a double or triple click selected, which dragging extends.
    click_range: Range<usize>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    LineStart,
    LineEnd,
    Start,
    End,
}

pub(crate) const INSET: f64 = crate::draw::TEXT_INSET;
pub(crate) const DEFAULT_WIDTH: f64 = 200.0;

pub(crate) fn min_height(font_size: f64) -> f64 {
    (font_size + 12.0).max(28.0)
}

impl TextEdit {
    pub fn new(frame: Rect, rich: Option<&RichText>, typing: TextStyle, align: TextAlign) -> TextEdit {
        let chars: Vec<_> = rich
            .into_iter()
            .flat_map(|r| &r.runs)
            .flat_map(|run| run.text.replace("\r\n", "\n").chars().map(|c| (c, run.style.clone())).collect::<Vec<_>>())
            .collect();
        let end = chars.len();
        let typing = chars.last().map_or(typing, |(_, s)| s.clone());
        TextEdit {
            content: Content { chars, align, caret: end, anchor: end },
            typing,
            frame,
            original: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            goal_x: None,
            preedit: 0..0,
            click_range: end..end,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.content.chars.is_empty()
    }

    pub fn rich(&self) -> RichText {
        let mut runs: Vec<TextRun> = Vec::new();
        for (c, style) in &self.content.chars {
            match runs.last_mut() {
                Some(last) if last.style == *style => last.text.push(*c),
                _ => runs.push(TextRun { text: c.to_string(), style: style.clone() }),
            }
        }
        RichText { runs, align: self.content.align }
    }

    pub fn layout(&self, font_size: f64, color: Color) -> Layout {
        // An empty layout still has a caret, as tall as the letters to come.
        Layout::new(&self.rich(), self.frame.w - 2.0 * INSET, self.typing.font_size.unwrap_or(font_size), color)
    }

    /// Fits the box height to the text.
    pub fn fit(&mut self, layout: &Layout, font_size: f64) {
        self.frame.h = (layout.size().1.ceil() + 2.0 * INSET).max(min_height(font_size));
    }

    fn units(&self, chars: usize) -> usize {
        self.content.chars[..chars].iter().map(|(c, _)| c.len_utf16()).sum()
    }

    fn chars(&self, units: usize) -> usize {
        let mut passed = 0;
        self.content
            .chars
            .iter()
            .take_while(|(c, _)| {
                passed += c.len_utf16();
                passed <= units
            })
            .count()
    }

    pub fn selection(&self) -> Range<usize> {
        self.content.caret.min(self.content.anchor)..self.content.caret.max(self.content.anchor)
    }

    /// The selection in UTF-16 units.
    pub fn selection_units(&self) -> Range<usize> {
        let r = self.selection();
        self.units(r.start)..self.units(r.end)
    }

    pub fn preedit_units(&self) -> Range<usize> {
        self.units(self.preedit.start)..self.units(self.preedit.end)
    }

    pub fn selected_text(&self) -> String {
        self.content.chars[self.selection()].iter().map(|(c, _)| c).collect()
    }

    /// The caret's top in the box, and its height.
    pub fn caret(&self, layout: &Layout) -> (Pt, f64) {
        let (p, h) = layout.caret(self.units(self.content.caret));
        (p, h.max(1.0))
    }

    fn remember(&mut self, edit: Edit) {
        if self.last != Some(edit) || edit == Edit::Other {
            self.undo.push(self.content.clone());
        }
        self.redo.clear();
        self.last = Some(edit);
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.content, previous));
            self.after_history();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.content, next));
            self.after_history();
        }
    }

    fn after_history(&mut self) {
        self.last = None;
        self.preedit = 0..0;
        self.adopt_style();
    }

    /// Typing continues in the style of the letter before the caret.
    fn adopt_style(&mut self) {
        let at = self.selection().start;
        let near = if self.selection().is_empty() { at.saturating_sub(1) } else { at };
        if let Some((_, style)) = self.content.chars.get(near) {
            self.typing = style.clone();
        }
        self.goal_x = None;
    }

    fn replace(&mut self, range: Range<usize>, text: &str) -> usize {
        let new: Vec<_> = text.chars().filter(|c| *c != '\r' && (*c >= ' ' || matches!(c, '\n' | '\t'))).collect();
        let end = range.start + new.len();
        let style = self.typing.clone();
        self.content.chars.splice(range, new.into_iter().map(|c| (c, style.clone())));
        (self.content.caret, self.content.anchor) = (end, end);
        self.goal_x = None;
        end
    }

    pub fn insert(&mut self, text: &str) {
        let range = if self.preedit.is_empty() { self.selection() } else { self.preedit.clone() };
        // A pasted block, a new line or a replaced selection is a step of its own.
        let typing = range.is_empty() && text.chars().count() == 1 && !text.contains(['\n', ' ']);
        if self.preedit.is_empty() {
            self.remember(if typing { Edit::Typing } else { Edit::Other });
            self.last = Some(Edit::Typing);
        }
        self.preedit = 0..0;
        self.replace(range, text);
    }

    /// Shows what the input method has composed so far.
    pub fn compose(&mut self, text: &str) {
        let range = if self.preedit.is_empty() {
            self.remember(Edit::Other);
            self.selection()
        } else {
            self.preedit.clone()
        };
        let start = range.start;
        let end = self.replace(range, text);
        self.preedit = start..end;
        if text.is_empty() {
            self.undo.pop();
        }
    }

    pub fn delete(&mut self, motion: Motion, layout: &Layout) {
        if self.selection().is_empty() {
            let caret = self.content.caret;
            self.content.anchor = self.target(motion, layout);
            if self.content.anchor == caret {
                return;
            }
            let (from, to) = (self.content.anchor, caret);
            self.content.anchor = caret;
            self.remember(Edit::Deleting);
            self.content.anchor = from;
            self.content.caret = to;
        } else {
            self.remember(Edit::Other);
        }
        self.replace(self.selection(), "");
    }

    pub fn move_caret(&mut self, motion: Motion, select: bool, layout: &Layout) {
        let range = self.selection();
        let goal = self.goal_x;
        let to = match motion {
            // Without Shift, a selection collapses to the side the arrow points to.
            Motion::Left if !select && !range.is_empty() => range.start,
            Motion::Right if !select && !range.is_empty() => range.end,
            _ => self.target(motion, layout),
        };
        let vertical = matches!(motion, Motion::Up | Motion::Down);
        let x = goal.unwrap_or_else(|| self.caret(layout).0.x);
        self.place(to, select);
        self.goal_x = vertical.then_some(x);
    }

    fn place(&mut self, to: usize, select: bool) {
        self.content.caret = to;
        if !select {
            self.content.anchor = to;
        }
        self.last = None;
        self.adopt_style();
    }

    fn target(&self, motion: Motion, layout: &Layout) -> usize {
        let caret = self.content.caret;
        let end = self.content.chars.len();
        let units = self.units(caret);
        let class = |i: usize| char_class(self.content.chars[i].0);
        match motion {
            Motion::Start => 0,
            Motion::End => end,
            Motion::Left | Motion::Right => {
                let mut at = 0;
                for length in layout.clusters() {
                    if motion == Motion::Left && at + length >= units {
                        return self.chars(at);
                    }
                    at += length;
                    if motion == Motion::Right && at > units {
                        return self.chars(at);
                    }
                }
                if motion == Motion::Left { caret.saturating_sub(1) } else { end }
            }
            Motion::WordLeft => {
                let mut i = caret;
                while i > 0 && class(i - 1) == 0 {
                    i -= 1;
                }
                if i > 0 {
                    let kind = class(i - 1);
                    while i > 0 && class(i - 1) == kind {
                        i -= 1;
                    }
                }
                i
            }
            Motion::WordRight => {
                let mut i = caret;
                if i < end {
                    let kind = class(i);
                    while i < end && class(i) == kind {
                        i += 1;
                    }
                }
                while i < end && class(i) == 0 {
                    i += 1;
                }
                i
            }
            Motion::LineStart | Motion::LineEnd => {
                let lines = layout.lines();
                let line = lines.iter().rev().find(|l| l.start <= units).or(lines.first());
                let Some(line) = line else { return caret };
                if motion == Motion::LineStart {
                    return self.chars(line.start);
                }
                // The end of a wrapped line is also the start of the next one, so stop before its last space.
                let wrapped = line.text == line.total && line.start + line.total < self.units(end);
                self.chars(line.start + line.text - usize::from(wrapped && line.text > 0))
            }
            Motion::Up | Motion::Down => {
                let (p, h) = self.caret(layout);
                let y = if motion == Motion::Up { p.y - h * 0.5 } else { p.y + h * 1.5 };
                if y < 0.0 {
                    return 0;
                }
                if y > layout.size().1 {
                    return end;
                }
                self.chars(layout.position_at(pt(self.goal_x.unwrap_or(p.x), y)))
            }
        }
    }

    pub fn select_all(&mut self) {
        self.content.anchor = 0;
        self.place(self.content.chars.len(), true);
    }

    /// Puts the caret under the pointer. A second click selects the word, a third one the line.
    pub fn click(&mut self, p: Pt, clicks: u32, extend: bool, layout: &Layout) {
        let at = self.chars(layout.position_at(p));
        if clicks < 2 {
            self.place(at, extend);
            self.click_range = self.content.anchor..self.content.anchor;
            return;
        }
        let same: &dyn Fn(char, char) -> bool =
            if clicks == 2 { &|a, b| char_class(a) == char_class(b) } else { &|_, b| b != '\n' };
        let chars = &self.content.chars;
        // The nearest gap may be behind the letter that was clicked.
        let blank = |i: usize| chars.get(i).is_none_or(|(c, _)| c.is_whitespace());
        let at = if at > 0 && blank(at) && !blank(at - 1) { at - 1 } else { at };
        let Some(&(under, _)) = chars.get(at.min(chars.len().saturating_sub(1))) else { return };
        let mut range = at..at;
        while range.start > 0 && same(under, chars[range.start - 1].0) {
            range.start -= 1;
        }
        while range.end < chars.len() && same(under, chars[range.end].0) {
            range.end += 1;
        }
        self.click_range = range.clone();
        self.content.anchor = range.start;
        self.place(range.end, true);
    }

    pub fn drag(&mut self, p: Pt, layout: &Layout) {
        let at = self.chars(layout.position_at(p));
        let origin = self.click_range.clone();
        self.content.anchor = if at < origin.start { origin.end } else { origin.start };
        self.place(if at < origin.start { at } else { at.max(origin.end) }, true);
    }

    /// Changes the style of the selection, or of all text when nothing is selected, and of what is typed next.
    pub fn restyle(&mut self, change: impl Fn(&mut TextStyle)) {
        let range = if self.selection().is_empty() { 0..self.content.chars.len() } else { self.selection() };
        if !range.is_empty() {
            self.remember(Edit::Other);
        }
        for (_, style) in &mut self.content.chars[range] {
            change(style);
        }
        change(&mut self.typing);
    }

    pub fn set_align(&mut self, align: TextAlign) {
        if align != self.content.align {
            self.remember(Edit::Other);
            self.content.align = align;
        }
    }
}

/// Spaces, letters and everything else: a word ends where the class changes.
fn char_class(c: char) -> u8 {
    if c.is_whitespace() { 0 } else { 1 + u8::from(!c.is_alphanumeric() && c != '_') }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> TextEdit {
        let rich = RichText::plain(text, TextStyle::default(), TextAlign::Left);
        TextEdit::new(Rect::new(0.0, 0.0, 200.0, 40.0), Some(&rich), TextStyle::default(), TextAlign::Left)
    }

    fn step(e: &mut TextEdit, motion: Motion, select: bool) {
        let layout = e.layout(20.0, Color::BLACK);
        e.move_caret(motion, select, &layout);
    }

    #[test]
    fn typing_selecting_and_undoing() {
        let mut e = editor("");
        for c in ["H", "i", "\n", "🎯", "x"] {
            e.insert(c);
        }
        assert_eq!(e.rich().text(), "Hi\n🎯x");
        step(&mut e, Motion::Left, false);
        step(&mut e, Motion::Left, true);
        assert_eq!(e.selected_text(), "🎯");
        assert_eq!(e.selection_units(), 3..5);
        e.insert("ok");
        assert_eq!(e.rich().text(), "Hi\nokx");
        e.undo();
        assert_eq!(e.rich().text(), "Hi\n🎯x");
        e.undo();
        assert_eq!(e.rich().text(), "Hi");
        e.undo();
        assert!(e.is_empty());
        for _ in 0..4 {
            e.redo();
        }
        assert_eq!(e.rich().text(), "Hi\nokx");
    }

    #[test]
    fn the_caret_moves_by_letters_words_and_lines() {
        let mut e = editor("one two\nthree");
        step(&mut e, Motion::WordLeft, false);
        assert_eq!(e.content.caret, 8);
        step(&mut e, Motion::Up, false);
        assert_eq!(e.content.caret, 0);
        step(&mut e, Motion::WordRight, false);
        assert_eq!(e.content.caret, 4);
        step(&mut e, Motion::LineEnd, true);
        assert_eq!(e.selected_text(), "two");
        step(&mut e, Motion::Down, false);
        step(&mut e, Motion::LineStart, false);
        assert_eq!(e.content.caret, 8);
        let layout = e.layout(20.0, Color::BLACK);
        e.delete(Motion::WordRight, &layout);
        assert_eq!(e.rich().text(), "one two\n");
        let (last, first) = (e.caret(&e.layout(20.0, Color::BLACK)), layout.caret(0));
        assert!(last.0.y > first.0.y + 10.0, "the caret is on the empty last line");
        e.click(pt(3.0, 5.0), 2, false, &e.layout(20.0, Color::BLACK));
        assert_eq!(e.selected_text(), "one");
        e.drag(pt(500.0, 5.0), &e.layout(20.0, Color::BLACK));
        assert_eq!(e.selected_text(), "one two");
    }

    #[test]
    fn styles_apply_to_the_selection_and_compositions_are_replaced() {
        let mut e = editor("ab");
        step(&mut e, Motion::Left, true);
        e.restyle(|s| s.bold = true);
        let bold: Vec<_> = e.rich().runs.iter().map(|r| (r.text.clone(), r.style.bold)).collect();
        assert_eq!(bold, [("a".to_owned(), false), ("b".to_owned(), true)]);
        step(&mut e, Motion::End, false);
        e.compose("k");
        e.compose("か");
        assert_eq!(e.preedit_units(), 2..3);
        e.insert("か");
        assert_eq!(e.rich().text(), "abか");
        assert!(e.rich().runs[1].style.bold);
        e.undo();
        assert_eq!(e.rich().text(), "ab");
    }
}
