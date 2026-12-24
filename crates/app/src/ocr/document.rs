//! OCR offsets are UTF-8 bytes. egui selections are character indices.
use egui::{
    text::{CCursor, CCursorRange},
    util::undoer::Undoer,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, PartialEq, Default)]
struct Revision {
    text: String,
    translated: bool,
}

#[derive(Default)]
pub(super) struct Document {
    current: Revision,
    history: Undoer<Revision>,
    pub selection: Range<usize>,
    pub focus: bool,
    pub fonts_dirty: bool,
    pub counts: [usize; 2],
    pub find: Find,
}

impl Document {
    pub fn new(text: &str) -> Self {
        let mut doc = Self::default();
        doc.current.text = text.to_owned();
        doc.history.add_undo(&doc.current);
        doc.changed();
        doc.select(0..text.chars().count());
        doc
    }

    pub fn text(&self) -> &str {
        &self.current.text
    }

    pub fn buffer(&mut self) -> &mut String {
        &mut self.current.text
    }

    pub fn translated(&self) -> bool {
        self.current.translated
    }

    pub fn copy_value(&self, codes: &[String]) -> String {
        if self.text().trim().is_empty() {
            codes.join("\n")
        } else {
            self.text().to_owned()
        }
    }

    pub fn changed(&mut self) {
        self.fonts_dirty = true;
        self.counts = [
            self.text().graphemes(true).count(),
            self.text().split_whitespace().count(),
        ];
        self.find.update(&self.current.text);
    }

    pub fn checkpoint(&mut self, time: f64) {
        self.history.feed_state(time, &self.current);
    }

    pub fn replace(&mut self, text: String, translated: bool) {
        self.history.add_undo(&self.current);
        self.current = Revision { text, translated };
        // A translation is one atomic edit. Feed it before checkpointing so
        // the undoer also forgets the redo branch from an earlier language.
        self.history.feed_state(0., &self.current);
        self.history.add_undo(&self.current);
        self.changed();
        // Only a newly opened result starts with all text selected. Typing
        // after Translate or Show Original must not replace the entire result.
        self.select(0..0);
    }

    pub fn undo(&mut self, redo: bool) -> bool {
        let next = if redo {
            self.history.redo(&self.current)
        } else {
            self.history.undo(&self.current)
        };
        let Some(next) = next else { return false };
        self.current = next.clone();
        self.changed();
        let pos = self.selection.end.min(self.text().chars().count());
        self.select(pos..pos);
        true
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.selection = range;
        self.focus = true;
    }

    pub fn cursor(&self) -> CCursorRange {
        // Put the caret at the start so select-all opens on the first line.
        CCursorRange::two(
            CCursor::new(self.selection.end),
            CCursor::new(self.selection.start),
        )
    }

    pub fn find(&mut self, previous: bool) {
        let ranges = &self.find.ranges;
        let found = if previous {
            ranges
                .iter()
                .rev()
                .find(|r| r.end <= self.selection.start)
                .or_else(|| ranges.last())
        } else {
            ranges
                .iter()
                .find(|r| r.start >= self.selection.end)
                .or_else(|| ranges.first())
        };
        if let Some(range) = found {
            self.select(range.clone());
        }
    }
}

#[derive(Default)]
pub(super) struct Find {
    pub visible: bool,
    pub focus: bool,
    pub query: String,
    pub ranges: Vec<Range<usize>>,
}

impl Find {
    pub fn update(&mut self, source: &str) {
        self.ranges.clear();
        if self.query.is_empty() || source.is_empty() {
            return;
        }
        // Lowercasing can expand a character. A byte offset in the folded
        // string does not necessarily exist in the original (for example İ).
        let query = self.query.to_lowercase();
        let mut text = String::with_capacity(source.len());
        let mut offsets = vec![0];
        for c in source.chars() {
            text.extend(c.to_lowercase());
            offsets.push(text.len());
        }
        for (start, _) in text.match_indices(&query) {
            if let (Ok(a), Ok(b)) = (
                offsets.binary_search(&start),
                offsets.binary_search(&(start + query.len())),
            ) {
                self.ranges.push(a..b);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphemes_and_selection_use_their_own_units() {
        let doc = Document::new("e\u{301} 👋🏽\r\ncat");
        assert_eq!(doc.counts, [7, 3]);
        assert_eq!(doc.cursor().slice_str(doc.text()), doc.text());
        assert_eq!(doc.selection, 0..10);
    }

    #[test]
    fn search_wraps_in_both_directions_and_selects_original_unicode() {
        let mut doc = Document::new("İ École ‧ école");
        doc.find.query = "ÉCOLE".into();
        doc.changed();
        doc.find(false);
        assert_eq!(doc.cursor().slice_str(doc.text()), "École");
        doc.find(true);
        assert_eq!(doc.cursor().slice_str(doc.text()), "école");
        doc.find(false);
        assert_eq!(doc.selection, 2..7);
        doc.find.query = "absent".into();
        doc.changed();
        doc.find(false);
        assert_eq!(doc.selection, 2..7);
    }

    #[test]
    fn translation_and_manual_edits_undo_together() {
        let mut doc = Document::new("one");
        assert!(!doc.undo(false));
        doc.buffer().push('!');
        doc.replace("un !".into(), true);
        assert!(doc.translated());
        assert!(doc.undo(false));
        assert_eq!(doc.text(), "one!");
        assert!(!doc.translated());
        assert!(doc.undo(true));
        assert_eq!(doc.text(), "un !");
        assert!(doc.translated());
        doc.replace("one".into(), false);
        assert!(doc.undo(false));
        assert!(doc.translated());
        doc.replace("uno".into(), true);
        assert!(!doc.undo(true));
    }

    #[test]
    fn no_placeholder_text_ever_reaches_the_clipboard() {
        let codes = ["qr-one".into(), "qr-two".into()];
        assert_eq!(Document::new("").copy_value(&codes), "qr-one\nqr-two");
        assert_eq!(Document::new("  ").copy_value(&[]), "");
        assert_eq!(Document::new("word").copy_value(&codes), "word");
    }
}
