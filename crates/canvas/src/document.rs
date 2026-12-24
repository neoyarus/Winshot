//! What is being edited, and its undo history.
//!
//! Ordinary snapshots share images and annotations. Opening a file only needs
//! a record of each layer appended, without a fresh pointer list for every prefix.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::measure::MeasureCalibration;
use crate::model::{Annotation, Picture};

#[derive(Clone)]
pub(crate) struct Document {
    pub base: Picture,
    pub annotations: Vec<Arc<Annotation>>,
    pub calibration: Option<MeasureCalibration>,
    /// Identifies this state. Undoing back to it brings the number back.
    pub revision: u64,
}

impl Document {
    pub fn index(&self, id: u64) -> Option<usize> {
        self.annotations.iter().position(|a| a.id == id)
    }
    pub fn get(&self, id: u64) -> Option<&Arc<Annotation>> {
        self.annotations.iter().find(|a| a.id == id)
    }
    pub fn get_mut(&mut self, id: u64) -> Option<&mut Annotation> {
        self.annotations.iter_mut().find(|a| a.id == id).map(Arc::make_mut)
    }

    /// Resolve a selection in the caller's order. Avoid scanning the entire
    /// document once per ID when copying or undoing a large paste.
    pub fn by_ids<'a>(&'a self, ids: &'a [u64]) -> impl Iterator<Item = &'a Annotation> {
        let index =
            (ids.len() > 4).then(|| self.annotations.iter().map(|a| (a.id, a.as_ref())).collect::<HashMap<_, _>>());
        ids.iter().filter_map(move |id| match &index {
            Some(index) => index.get(id).copied(),
            None => self.get(*id).map(Arc::as_ref),
        })
    }
}

const MAX_STEPS: usize = 500;
const MAX_REFERENCES: usize = 64 * 1024 * 1024 / size_of::<Arc<Annotation>>();
const MERGE_WINDOW: Duration = Duration::from_millis(400);

enum Step {
    Snapshot(Document),
    RemoveLast(u64),
    Append(u64, Arc<Annotation>),
}

#[derive(PartialEq)]
pub(crate) enum Restore {
    Normal,
    ImageLayerChanged,
}

impl Step {
    fn apply(self, doc: &mut Document) -> Option<(Self, Restore)> {
        use std::mem::replace;
        let (inverse, changed_image) = match self {
            Self::Snapshot(previous) => (Self::Snapshot(replace(doc, previous)), false),
            Self::RemoveLast(revision) => {
                let layer = doc.annotations.pop()?;
                let changed = layer.is_image_layer;
                (Self::Append(replace(&mut doc.revision, revision), layer), changed)
            }
            Self::Append(revision, layer) => {
                let changed = layer.is_image_layer;
                doc.annotations.push(layer);
                (Self::RemoveLast(replace(&mut doc.revision, revision)), changed)
            }
        };
        Some((inverse, if changed_image { Restore::ImageLayerChanged } else { Restore::Normal }))
    }

    fn references(&self) -> usize {
        match self {
            Self::Snapshot(doc) => doc.annotations.capacity(),
            Self::RemoveLast(_) => 0,
            Self::Append(..) => 1,
        }
    }
}

#[derive(Default)]
pub(crate) struct History {
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    merge: Option<Merge>,
    last_revision: u64,
    /// When the mouse button now held was pressed: one drag of a slider is one step.
    pub press: Option<f64>,
}

struct Merge {
    key: &'static str,
    press: Option<f64>,
    at: Instant,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn next_revision(&mut self) -> u64 {
        self.last_revision += 1;
        self.last_revision
    }

    /// The restored document is already complete. Undo its last layers one
    /// at a time, and let later user edits retain their ordinary snapshots.
    pub fn loaded(&mut self, doc: &mut Document) {
        self.undo.clear();
        self.redo.clear();
        self.merge = None;
        doc.revision = self.next_revision();
        for _ in 0..doc.annotations.len().min(MAX_STEPS) {
            self.undo.push_back(Step::RemoveLast(doc.revision));
            doc.revision = self.next_revision();
        }
    }

    /// Call before a change, so it can be undone.
    pub fn checkpoint(&mut self, doc: &mut Document) {
        let before = doc.clone();
        self.push(before, doc);
    }

    /// Records `before` as the state to go back to, for changes that were made while dragging.
    pub fn push(&mut self, before: Document, doc: &mut Document) {
        self.undo.push_back(Step::Snapshot(before));
        // Keep at least the most recent change even for a giant document.
        let mut refs: usize = self.undo.iter().map(Step::references).sum();
        while self.undo.len() > 1 && (self.undo.len() > MAX_STEPS || refs > MAX_REFERENCES) {
            refs -= self.undo.pop_front().unwrap().references();
        }
        self.redo.clear();
        self.merge = None;
        doc.revision = self.next_revision();
    }

    /// Like `checkpoint`, but changes with the same key in one drag or in quick succession are one step.
    pub fn checkpoint_merged(&mut self, doc: &mut Document, key: &'static str) {
        let merges = self.merge.as_ref().is_some_and(|m| {
            m.key == key && (m.at.elapsed() < MERGE_WINDOW || self.press.is_some() && m.press == self.press)
        });
        if merges {
            doc.revision = self.next_revision();
        } else {
            self.checkpoint(doc);
        }
        self.merge = Some(Merge { key, press: self.press, at: Instant::now() });
    }

    pub fn stop_merging(&mut self) {
        self.merge = None;
    }

    pub fn undo(&mut self, doc: &mut Document) -> Option<Restore> {
        self.merge = None;
        let (inverse, effect) = self.undo.pop_back()?.apply(doc)?;
        self.redo.push(inverse);
        Some(effect)
    }

    pub fn redo(&mut self, doc: &mut Document) -> Option<Restore> {
        self.merge = None;
        let (inverse, effect) = self.redo.pop()?.apply(doc)?;
        self.undo.push_back(inverse);
        Some(effect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, Tool, pt};

    #[test]
    fn imported_undo_steps_never_copy_the_layer_list() {
        let mut doc = Document {
            base: image::RgbaImage::new(1, 1).into(),
            annotations: (0..2000)
                .map(|_| Arc::new(Annotation::new(Tool::Line, pt(0., 0.), pt(1., 1.), Color::RED, 1.)))
                .collect(),
            calibration: None,
            revision: 0,
        };
        let mut history = History::default();
        history.loaded(&mut doc);
        assert_eq!(history.undo.len(), MAX_STEPS);
        assert_eq!(history.undo.iter().map(Step::references).sum::<usize>(), 0);
        for _ in 0..MAX_STEPS {
            assert!(history.undo(&mut doc).is_some());
        }
        assert_eq!(history.redo.iter().map(Step::references).sum::<usize>(), MAX_STEPS);
    }
}
