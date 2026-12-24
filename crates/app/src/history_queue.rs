//! History mutations and editor saves share one bounded FIFO. Single-entry
//! deletes wait for earlier work without pumping UI events.

use crate::host::{Host, Role};
use anyhow::{Result, bail};
use crossbeam_channel::{Sender, bounded};
use serde_json::Value;
use std::sync::{Arc, Weak};
use winshot_storage::Project;

const MAX_SAVES: usize = 32;
const MAX_BYTES: usize = 512 * 1024 * 1024;
type Work = Box<dyn FnOnce() + Send>;

pub(crate) struct HistoryQueue {
    tx: Sender<Work>,
    /// The completion owns each reservation until the UI receives or drops it.
    /// This counts large previews waiting in the host's inbox as well.
    pending: Vec<Weak<usize>>,
    pub(crate) generation: u64,
}

impl Default for HistoryQueue {
    fn default() -> Self {
        let (tx, rx) = bounded::<Work>(MAX_SAVES);
        std::thread::spawn(move || {
            for run in rx {
                run();
            }
        });
        Self {
            tx,
            pending: Vec::new(),
            generation: 0,
        }
    }
}

impl HistoryQueue {
    pub(crate) fn has_pending_saves(&self) -> bool {
        self.pending.iter().any(|slot| slot.strong_count() != 0)
    }

    pub(crate) fn submit(&self, run: impl FnOnce() + Send + 'static) {
        if let Err(disconnected) = self.tx.send(Box::new(run)) {
            // All jobs must report completion to let the host shut down.
            (disconnected.0)();
        }
    }

    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<Arc<usize>> {
        let mut used = 0usize;
        self.pending.retain(|slot| {
            if let Some(bytes) = slot.upgrade() {
                used = used.saturating_add(*bytes);
                true
            } else {
                false
            }
        });
        // As in Winshot, allow a single oversize capture if the queue is empty.
        if self.pending.len() >= MAX_SAVES
            || (!self.pending.is_empty() && used.saturating_add(bytes) > MAX_BYTES)
        {
            bail!("Screenshot history is busy. Please try again when earlier saves finish.");
        }
        let slot = Arc::new(bytes);
        self.pending.push(Arc::downgrade(&slot));
        Ok(slot)
    }
}

/// Count both pixel buffers and editable data, including embedded PNGs.
pub(crate) fn project_bytes(project: &Project) -> usize {
    fn size(value: &Value) -> usize {
        size_of::<Value>()
            + match value {
                Value::String(s) => s.capacity(),
                Value::Array(items) => items.iter().map(size).sum(),
                Value::Object(fields) => fields.iter().map(|(k, v)| k.capacity() + size(v)).sum(),
                _ => 0,
            }
    }
    project.image.as_raw().capacity()
        + project
            .flattened
            .as_ref()
            .map_or(0, |img| img.as_raw().capacity())
        + size(&project.annotations)
        + size(&project.edit)
}

impl Host {
    /// Deliver both I/O and admission failures through the normal completion.
    /// A failed save can still leave a usable thumbnail or editor.
    pub(crate) fn queue_history_save<T: Send + 'static>(
        &mut self,
        bytes: usize,
        task: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Host, Result<T>) -> Result<()> + Send + 'static,
    ) {
        let slot = match self.history_queue.reserve(bytes) {
            Ok(slot) => slot,
            Err(error) => {
                if let Err(e) = done(self, Err(error)) {
                    self.show_error(e);
                }
                return;
            }
        };
        let generation = self.history_queue.generation;
        let run = self.prepare_job(
            move || Ok(task()),
            move |host, result| {
                drop(slot);
                if generation != host.history_queue.generation {
                    return Ok(());
                }
                done(host, result)
            },
        );
        self.history_queue.submit(run);
    }

    pub(crate) fn wait_for_history(&self) -> Result<()> {
        let (tx, rx) = bounded(1);
        self.history_queue.submit(move || {
            let _ = tx.send(());
        });
        rx.recv()?;
        Ok(())
    }

    pub(crate) fn remove_history_entry(&mut self, id: &str) -> Result<()> {
        self.wait_for_history()?;
        self.history.remove(id)?;
        self.history_changed();
        Ok(())
    }

    pub(crate) fn clear_history(&mut self) {
        self.prune_history(0, false);
    }

    pub(crate) fn prune_history(&mut self, limit: usize, by_edit: bool) {
        if limit == 0 {
            // Invalidate callbacks immediately, including completed saves whose
            // thumbnails have yet to be presented on the UI thread.
            self.history_queue.generation += 1;
            self.dismiss(Role::Preview);
        }
        let history = self.history.clone();
        let run = self.prepare_job(
            move || Ok(history.prune(limit, by_edit)),
            |host, result| {
                // A failed clear may leave entries whose earlier callbacks
                // were invalidated. Refresh from the committed index either way.
                host.history_changed();
                result
            },
        );
        self.history_queue.submit(run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        action::{Action, Request},
        output::Output,
        preferences::{Paths, Prefs},
    };
    use image::{Rgba, RgbaImage};

    fn host() -> Result<(tempfile::TempDir, Host)> {
        let dir = tempfile::tempdir()?;
        let host = Host::create(Paths::isolated(dir.path()), Prefs::default(), true)?;
        Ok((dir, host))
    }

    fn shot(width: u32) -> Project {
        Project::new(RgbaImage::from_pixel(width, 8, Rgba([33, 66, 99, 255])))
    }

    fn pause_worker(host: &Host) -> Sender<()> {
        let (tx, rx) = bounded(1);
        host.history_queue.submit(move || {
            let _ = rx.recv();
        });
        tx
    }

    #[test]
    fn startup_applies_configured_retention_before_later_captures() -> Result<()> {
        let (dir, first) = host()?;
        for n in 1..=3 {
            first.history.save(&shot(n), None, 10, true)?;
        }
        drop(first);
        let mut prefs = Prefs::default();
        prefs.set("historySize", 2);
        let host = Host::create(Paths::isolated(dir.path()), prefs, true)?;
        host.wait_for_history()?;
        let rows = host.history.list(true)?;
        assert_eq!(rows.iter().map(|row| row.width).collect::<Vec<_>>(), [3, 2]);
        Ok(())
    }

    #[test]
    fn guard_is_held_until_the_last_history_write_completes() -> Result<()> {
        let (_dir, mut app) = host()?;
        let resume = pause_worker(&app);
        assert!(!app.history_queue.has_pending_saves());
        app.remember(shot(42), Output::Copy);
        assert!(app.history_queue.has_pending_saves());
        resume.send(())?;
        app.wait_for_history()?;
        app.tick();
        assert!(!app.history_queue.has_pending_saves());
        Ok(())
    }

    #[test]
    fn capture_thumbnail_opens_while_history_is_still_queued() -> Result<()> {
        let (_dir, mut host) = host()?;
        host.prefs.set("showFloatingThumbnail", true);
        let resume = pause_worker(&host);
        host.remember(shot(42), Output::Copy);
        assert!(host.has(Role::Preview));
        assert!(host.history.list(false)?.is_empty());
        resume.send(())?;
        host.wait_for_history()?;
        host.tick();
        assert!(host.has(Role::Preview));
        assert_eq!(host.history.list(false)?[0].width, 42);
        Ok(())
    }

    #[test]
    fn explicit_overlay_copy_respects_the_editor_and_thumbnail_preferences() -> Result<()> {
        let (_dir, mut host) = host()?;
        host.prefs.set("quickCaptureOpenEditor", true);
        host.prefs.set("showFloatingThumbnail", false);
        host.remember(shot(31), Output::Copy);
        host.wait_for_history()?;
        host.tick();
        assert!(host.has(Role::Editor));
        assert!(!host.has(Role::Preview));
        Ok(())
    }

    #[test]
    fn clear_waits_for_the_old_capture_and_preserves_the_next() -> Result<()> {
        let (_dir, mut host) = host()?;
        let resume = pause_worker(&host);
        let history = host.history.clone();
        let (posted, previews) = bounded(1);
        host.queue_history_save(
            project_bytes(&shot(11)),
            move || history.save(&shot(11), None, 10, true),
            move |_, result| {
                posted.send(result?)?;
                Ok(())
            },
        );
        host.request(Request::Action(Action::ClearHistory))?;
        // Pin has no floating thumbnail, so this uses no native UI.
        host.remember(shot(22), Output::Pin);
        resume.send(())?;
        host.wait_for_history()?;
        host.tick();
        assert!(previews.is_empty());
        let entries = host.history.list(true)?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].width, 22);
        Ok(())
    }

    #[test]
    fn clear_invalidates_a_completed_save_waiting_in_the_ui_inbox() -> Result<()> {
        let (_dir, mut host) = host()?;
        host.prefs.set("quickCaptureOpenEditor", true);
        host.prefs.set("showFloatingThumbnail", false);
        host.remember(shot(15), Output::Confirm);
        host.wait_for_history()?;
        assert_eq!(host.history.list(true)?.len(), 1);
        host.clear_history();
        host.wait_for_history()?;
        host.tick();
        assert!(!host.has(Role::Editor));
        assert!(host.history.list(true)?.is_empty());
        Ok(())
    }

    #[test]
    fn retention_and_single_deletes_follow_prior_writes() -> Result<()> {
        let (_dir, mut host) = host()?;
        let resume = pause_worker(&host);
        for width in 10..14 {
            host.remember(shot(width), Output::Pin);
        }
        host.prune_history(1, false);
        resume.send(())?;
        host.wait_for_history()?;
        let entries = host.history.list(false)?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].width, 13);
        let id = entries[0].id.clone();
        let history = host.history.clone();
        let entry = id.clone();
        let (tx, rx) = bounded(1);
        host.queue_history_save(
            0,
            move || history.save(&shot(14), Some(&entry), 10, false),
            move |_, result| {
                tx.send(result?)?;
                Ok(())
            },
        );
        host.remove_history_entry(&id)?;
        host.tick();
        assert_eq!(rx.try_recv()?, id);
        assert!(host.history.list(false)?.is_empty());
        Ok(())
    }

    #[test]
    fn budget_counts_images_and_layers_and_releases_reservations() -> Result<()> {
        let mut project = shot(11);
        let original = project_bytes(&project);
        project.flattened = Some(shot(10).image);
        project.annotations = serde_json::json!([{"stampImagePNG": "a".repeat(1_024)}]);
        assert!(project_bytes(&project) >= original + 10 * 8 * 4 + 1_024);
        let mut queue = HistoryQueue::default();
        let large = queue.reserve(MAX_BYTES + 1)?;
        assert!(queue.reserve(1).is_err());
        drop(large);
        let mut small = (0..MAX_SAVES)
            .map(|_| queue.reserve(1))
            .collect::<Result<Vec<_>>>()?;
        assert!(queue.reserve(1).is_err());
        small.pop();
        assert!(queue.reserve(1).is_ok());
        Ok(())
    }

    #[test]
    fn rejected_and_failed_saves_report_errors_and_do_not_stall_future_writes() -> Result<()> {
        let (_dir, mut host) = host()?;
        let resume = pause_worker(&host);
        let (tx, results) = bounded(2);
        let first = tx.clone();
        host.queue_history_save(
            MAX_BYTES,
            || -> Result<()> { bail!("Synthetic write failure") },
            move |_, result| {
                first.send(result)?;
                Ok(())
            },
        );
        host.queue_history_save(
            1,
            || Ok(()),
            move |_, result| {
                tx.send(result)?;
                Ok(())
            },
        );
        // The over-budget request is refused while the worker is still paused.
        assert!(results.try_recv()?.is_err());
        resume.send(())?;
        host.wait_for_history()?;
        host.tick();
        assert_eq!(
            results.try_recv()?.unwrap_err().to_string(),
            "Synthetic write failure"
        );
        host.remember(shot(31), Output::Pin);
        host.wait_for_history()?;
        host.tick();
        assert_eq!(host.history.list(true)?[0].width, 31);
        Ok(())
    }
}
