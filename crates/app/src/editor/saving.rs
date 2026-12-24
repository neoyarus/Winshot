#[cfg(test)]
mod tests;

// A save holds an immutable edit snapshot. Allow the user to keep drawing
// during compression and acknowledge only the revision that reached disk.
use super::*;
use crate::{document::SavedState, history_queue::project_bytes};
use anyhow::{Context, ensure};
use crossbeam_channel::bounded;
use std::collections::VecDeque;
use winshot_storage::History;

#[derive(Clone, Copy, Default)]
pub(super) struct After {
    pub preview: bool,
    pub close: bool,
}

struct Write {
    project: Arc<Project>,
    state: SavedState,
    path: Option<PathBuf>,
    after: After,
    generation: u64,
    _reservation: Arc<usize>,
}

type Written = Result<Result<Option<String>>>;

#[derive(Default)]
pub(super) struct Saves {
    queue: VecDeque<Write>,
    active: Option<Receiver<Written>>,
    pub close_requested: bool,
}

fn same_path(left: &Path, right: &Path) -> bool {
    fn normalize(path: &Path) -> String {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_owned())
            .to_string_lossy()
            .to_lowercase()
    }
    left == right || normalize(left) == normalize(right)
}

fn save_history(
    history: &History,
    project: &Project,
    id: Option<&str>,
    limit: usize,
    by_edit: bool,
) -> Result<Option<String>> {
    if limit == 0 {
        return Ok(None);
    }
    let result = history.save(project, id, limit, by_edit);
    let id = match result {
        Err(_)
            if id.is_some()
                && !history
                    .list(false)?
                    .iter()
                    .any(|row| Some(row.id.as_str()) == id) =>
        {
            history.save(project, None, limit, by_edit)?
        }
        other => other?,
    };
    Ok(Some(id))
}

impl Saves {
    fn paths(&self) -> impl DoubleEndedIterator<Item = &Path> {
        self.queue.iter().filter_map(|write| write.path.as_deref())
    }
    pub fn busy(&self) -> bool {
        !self.queue.is_empty()
    }

    fn begin(&mut self, host: &mut Host, id: Option<String>) {
        if self.active.is_some() {
            return;
        }
        let Some(write) = self.queue.front() else {
            return;
        };
        let path = write.path.clone();
        let history = host.history.clone();
        let project = write.project.clone();
        let limit = if write.generation == host.history_queue.generation {
            host.prefs.limit()
        } else {
            0
        };
        let by_edit = host.prefs.by_edit();
        let (tx, rx) = bounded(1);
        let task = host.prepare_job(
            move || {
                let result: Written = (|| {
                    if let Some(path) = path {
                        project
                            .save(&path)
                            .with_context(|| format!("Could not save {}", path.display()))?;
                    }
                    // Report an optional history failure separately from the
                    // successful project write so the editor keeps its filename.
                    Ok(save_history(
                        &history,
                        &project,
                        id.as_deref(),
                        limit,
                        by_edit,
                    ))
                })();
                Ok(result)
            },
            move |_, result| {
                let _ = tx.send(result);
                Ok(())
            },
        );
        self.active = Some(rx);
        host.history_queue.submit(task);
    }
}

impl Editor {
    pub(super) fn owns_project(&self, file: &Path) -> bool {
        self.saves
            .paths()
            .chain(self.path.as_deref())
            .any(|p| same_path(p, file))
    }

    pub(super) fn requested_path(&self) -> Option<&Path> {
        self.saves.paths().next_back().or(self.path.as_deref())
    }

    pub(super) fn queue_write(
        &mut self,
        host: &mut Host,
        project: Project,
        state: SavedState,
        path: Option<PathBuf>,
        after: After,
    ) -> Result<Flow> {
        let project = Arc::new(project);
        if path.is_none() && host.prefs.limit() == 0 && !self.saves.busy() {
            self.new_capture = false;
            if self.path.is_none() {
                self.doc.mark_saved(state);
            }
            if after.preview && host.prefs.flag("showFloatingThumbnail", true) {
                host.thumbnail(project, None);
            }
            return Ok(if after.close { Flow::Close } else { Flow::Keep });
        }
        let slot = host.history_queue.reserve(project_bytes(&project))?;
        let mut write = Write {
            project,
            state,
            path,
            after,
            generation: host.history_queue.generation,
            _reservation: slot,
        };
        let q = &mut self.saves.queue;
        // Coalesce only a waiting write to the same target. Never replace the
        // active snapshot, or skip a different Save As destination.
        if q.len() > 1
            && let Some(last) = q.back()
            && write.path == last.path
            && last.generation == write.generation
        {
            write.after.close |= last.after.close;
            write.after.preview |= last.after.preview;
            q.pop_back();
        }
        q.push_back(write);
        self.saves.begin(host, self.id.clone());
        Ok(Flow::Keep)
    }

    pub(super) fn acknowledge_write(&mut self, host: &mut Host) -> Result<Flow> {
        let Some(rx) = &self.saves.active else {
            return Ok(Flow::Keep);
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return Ok(Flow::Keep),
            Err(TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("The save worker stopped unexpectedly."))
            }
        };
        self.saves.active = None;
        let write = self
            .saves
            .queue
            .pop_front()
            .context("Missing pending project save")?;
        let finish = self.saved_write(host, write, result);
        self.saves.begin(host, self.id.clone());
        if finish.is_err() {
            self.saves.close_requested = false;
        }
        if self.saves.busy() {
            return finish.map(|_| Flow::Keep);
        }
        if std::mem::take(&mut self.saves.close_requested) {
            return Ok(if self.close(host) {
                Flow::Close
            } else {
                Flow::Keep
            });
        }
        finish
    }

    fn saved_write(&mut self, host: &mut Host, write: Write, result: Written) -> Result<Flow> {
        let history = result?;
        let to_file = write.path.is_some();
        if let Some(path) = write.path {
            if !host.isolated {
                platform::recent_document(&path);
                host.capture_sound();
            }
            self.path = Some(path);
            self.new_capture = false;
            self.doc.mark_saved(write.state.clone());
        }
        if write.generation == host.history_queue.generation {
            match history {
                Ok(Some(id)) => {
                    self.id = Some(id.clone());
                    host.history_changed();
                    crate::gallery::refresh_thumbnail(&id, write.project.clone());
                }
                Ok(None) => self.id = None,
                Err(err) if to_file => {
                    host.show_error(err.context("Unable to update screenshot history"))
                }
                Err(err) => return Err(err),
            }
        } else {
            self.id = None;
            ensure!(
                to_file,
                "History was cleared during the save. The editor is still open."
            );
        }
        self.new_capture = false;
        let current = write.state == self.doc.save_state() && !self.doc.canvas.is_editing_text();
        if self.path.is_none() {
            self.doc.mark_saved(write.state);
        }
        if write.after.preview
            && host.prefs.flag("showFloatingThumbnail", true)
            && (!write.after.close || current)
        {
            host.thumbnail(write.project, self.id.clone());
        }
        Ok(if write.after.close && current {
            Flow::Close
        } else {
            Flow::Keep
        })
    }
}
