//! What is being edited, and its undo history.
//!
//! Ordinary snapshots share images and annotations. Opening a file only needs
//! a record of each layer appended, without a fresh pointer list for every prefix.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::geom::Pt;
use crate::measure::MeasureCalibration;
use crate::model::{Annotation, Picture};

#[derive(Clone)]
pub(crate) struct Document {
    pub base: Picture,
    /// Original pixels while Invert Colors is active, shared with the
    /// corresponding undo snapshot and any other edits on the same image.
    pub before_invert: Option<Picture>,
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
    RemoveLast(u64, usize),
    Append(u64, Vec<Arc<Annotation>>),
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
            Self::RemoveLast(revision, count) => {
                let layers = doc.annotations.split_off(doc.annotations.len().checked_sub(count)?);
                let changed = layers.iter().any(|layer| layer.is_image_layer);
                (Self::Append(replace(&mut doc.revision, revision), layers), changed)
            }
            Self::Append(revision, layers) => {
                let changed = layers.iter().any(|layer| layer.is_image_layer);
                let count = layers.len();
                doc.annotations.extend(layers);
                (Self::RemoveLast(replace(&mut doc.revision, revision), count), changed)
            }
        };
        Some((inverse, if changed_image { Restore::ImageLayerChanged } else { Restore::Normal }))
    }

    fn references(&self) -> usize {
        match self {
            Self::Snapshot(doc) => doc.annotations.capacity(),
            Self::RemoveLast(..) => 0,
            Self::Append(_, layers) => layers.capacity(),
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

    /// Contiguous layers with one groupID are one WPF action, such as
    /// auto-redaction, translation or a multi-layer paste.
    pub fn loaded(&mut self, doc: &mut Document) {
        self.undo.clear();
        self.redo.clear();
        self.merge = None;
        doc.revision = self.next_revision();
        let batches = doc.annotations.chunk_by(|a, b| a.group.is_some() && a.group == b.group);
        for batch in batches {
            if self.undo.len() == MAX_STEPS {
                self.undo.pop_front();
            }
            self.undo.push_back(Step::RemoveLast(doc.revision, batch.len()));
            doc.revision = self.next_revision();
        }
    }

    /// A changed capture area is a new view of the frozen desktop. Undo must
    /// still edit the annotations on that view, never restore an old crop.
    pub fn reselect(&mut self, doc: &mut Document, base: Picture, delta: Pt) {
        self.stop_merging();
        // A stroke may occur in hundreds of snapshots. Translate each distinct
        // version once and preserve its sharing across undo and redo.
        let mut shifted = HashMap::new();
        let mut shift = |layers: &mut [Arc<Annotation>]| {
            for layer in layers {
                let next = shifted.entry(Arc::as_ptr(layer)).or_insert_with(|| {
                    let mut next = (**layer).clone();
                    next.map_points(|point| point + delta);
                    if next.tool.is_censor() {
                        next.baked = None;
                    }
                    Arc::new(next)
                });
                *layer = next.clone();
            }
        };
        let mut inverted = None;
        let mut rebase = |state: &mut Document| {
            state.base = if state.before_invert.is_some() {
                state.before_invert = Some(base.clone());
                inverted.get_or_insert_with(|| base.inverted()).clone()
            } else {
                base.clone()
            };
        };
        rebase(doc);
        shift(&mut doc.annotations);
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            match step {
                Step::Snapshot(previous) => {
                    rebase(previous);
                    shift(&mut previous.annotations);
                }
                Step::Append(_, layers) => shift(layers),
                Step::RemoveLast(..) => {}
            }
        }
        doc.revision = self.next_revision();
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
            before_invert: None,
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
