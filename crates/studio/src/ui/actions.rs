use super::*;

/// Requested by a Studio control. The application owns clipboard, upload and
/// Explorer integration and consumes each action once, on its window thread.
pub enum StudioAction {
    Copy(StudioFile),
    RequestUpload,
    Upload(StudioFile),
    Reveal(PathBuf),
    Share(PathBuf),
}

/// An existing saved file or a temporary render. Keep the latter alive until
/// an asynchronous upload finishes. Clipboard files outlive the editor and
/// are reaped by the normal Studio scratch cleanup.
pub struct StudioFile {
    path: PathBuf,
    temporary: bool,
    _hold: Option<std::fs::File>,
}

impl StudioFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn keep_for_clipboard(mut self) {
        self.temporary = false;
    }

    fn temporary(name: &str) -> std::io::Result<Self> {
        let directory = std::env::temp_dir()
            .join("Winshot")
            .join(format!("studio-export-{}", Id::new_v4()));
        std::fs::create_dir_all(&directory)?;
        Ok(Self {
            path: directory.join(name),
            temporary: true,
            _hold: None,
        })
    }
}

impl Drop for StudioFile {
    fn drop(&mut self) {
        if self.temporary {
            let _ = std::fs::remove_file(&self.path);
            if let Some(parent) = self.path.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

impl Studio {
    pub fn take_action(&mut self) -> Option<StudioAction> {
        self.action.take()
    }

    /// Save the editable project before closing. A caller can keep the editor
    /// open if this fails, rather than silently discarding work.
    pub fn save_project(&mut self) -> std::io::Result<()> {
        self.stage.commit_edit(&mut self.doc);
        self.doc.save()
    }

    pub fn needs_save(&self) -> bool {
        self.doc.needs_save() || self.stage.editing().is_some()
    }

    pub fn copied(&mut self) {
        self.say(tr("Copied to clipboard!"));
    }

    pub(super) fn request_upload(&mut self) {
        if !self.is_busy() && self.action.is_none() {
            self.export_panel = false;
            self.action = Some(StudioAction::RequestUpload);
        }
    }

    /// The host checks the selected upload provider before Studio renders a file.
    pub fn prepare_upload(&mut self, ctx: &egui::Context, ready: Result<(), String>) {
        match ready {
            Ok(()) => self.deliver(ctx, StudioAction::Upload),
            Err(message) => self.complain(message),
        }
    }

    pub(super) fn current_export(&self) -> Option<PathBuf> {
        self.last_export
            .as_ref()
            .filter(|(path, stamp, project, settings)| {
                *project == self.doc.project
                    && *settings == self.settings
                    && FileStamp::read(path).ok().flatten() == Some(*stamp)
            })
            .map(|(path, ..)| path.clone())
    }

    pub(super) fn deliver(&mut self, ctx: &egui::Context, action: fn(StudioFile) -> StudioAction) {
        if self.export.is_some() || self.dialog.is_some() || self.action.is_some() {
            return;
        }
        self.export_panel = false;
        if let Some(path) = self.current_export()
            && let Some((_, stamp, ..)) = self.last_export.as_ref()
            && let Ok(handle) = stamp.hold(&path)
        {
            self.action = Some(action(StudioFile {
                path,
                temporary: false,
                _hold: Some(handle),
            }));
            return;
        }
        let name = format!("{}.{}", self.title, self.settings.format.extension());
        match StudioFile::temporary(&name) {
            Ok(file) => {
                self.start_export(ctx, file.path.clone(), Some(action(file)), Publication::New)
            }
            Err(error) => self.complain(format!("{} · {error}", tr("Export failed"))),
        }
    }
}
