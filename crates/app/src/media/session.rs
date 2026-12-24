//! Durable private takes use the same folder and manifest as the Windows app.
//! A copy, conversion or clipboard failure never consumes the captured MP4.
use super::{Config, Recorder, Region};
use crate::preferences::write_json;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};
use winshot_recording::{Interrupted, StartCancellation, WebcamPreview, video_info};

pub(super) struct Active {
    pub recorder: Recorder,
    session: Session,
    dual_audio: bool,
    pub reported: usize,
}

pub(super) struct Take {
    pub path: PathBuf,
    pub warnings: Vec<String>,
    pub review_audio: bool,
}

impl Active {
    pub fn start(
        root: &Path,
        relative: &Path,
        config: Config,
        r: Region,
        cancel: StartCancellation,
        preview: Option<WebcamPreview>,
    ) -> Result<Self> {
        cancel.check()?;
        let session = Session::create(root, relative)?;
        let dual_audio = config.microphone && config.system_audio;
        let region = winshot_recording::Region {
            x: r.x,
            y: r.y,
            width: r.w,
            height: r.h,
        };
        let recorder = Recorder::start_cancellable(
            config,
            session.path.clone(),
            region,
            cancel.clone(),
            preview,
        )
        .inspect_err(|error| {
            if !cancel.is_cancelled() {
                crate::diagnostics::error("Recording could not start", error);
                let _ = session.update(Some(&format!("{error:#}")));
            }
            session.remove_if_empty();
        })?;
        Ok(Self {
            recorder,
            session,
            dual_audio,
            reported: 0,
        })
    }

    pub fn cancel_start(self) {
        self.recorder.cancel();
        self.session.remove_if_empty();
    }

    pub fn finish(self) -> Result<Take> {
        let (result, mut warnings) = self.recorder.stop_with_warnings();
        warnings.drain(..self.reported.min(warnings.len()));
        self.session.finish(result, warnings, self.dual_audio)
    }
}

struct Session {
    path: PathBuf,
    manifest: PathBuf,
    created: String,
}

impl Session {
    fn create(root: &Path, relative: &Path) -> Result<Self> {
        let stem = relative
            .file_name()
            .context("Empty recording name")?
            .to_string_lossy();
        ensure!(
            relative
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_))),
            "Invalid recording name"
        );
        fs::create_dir_all(root)?;
        let folder = root.join(format!("{:?}", windows::core::GUID::new()?).to_ascii_lowercase());
        fs::create_dir(&folder)?;
        let session = Self {
            path: folder.join(format!("{stem}.mp4")),
            manifest: folder.join("session.json"),
            created: winshot_storage::NameContext::default()
                .date
                .to_utc()
                .to_rfc3339(),
        };
        session
            .write("recording", None)
            .inspect_err(|_| session.remove_if_empty())?;
        Ok(session)
    }

    fn write(&self, status: &str, error: Option<&str>) -> Result<()> {
        write_json(
            &self.manifest,
            &serde_json::json!({
                "version":1,
                "createdAt":self.created,
                "filename":self.path.file_name().unwrap_or_default().to_string_lossy(),
                "status":status,
                "error":error,
            }),
        )
    }

    fn update(&self, error: Option<&str>) -> Result<()> {
        self.write(
            if error.is_some() {
                "interrupted"
            } else {
                "complete"
            },
            error,
        )
    }

    fn remove_if_empty(&self) {
        let Some(folder) = self.manifest.parent() else {
            return;
        };
        if fs::read_dir(folder).is_ok_and(|mut entries| {
            entries.all(|entry| entry.is_ok_and(|item| item.path() == self.manifest))
        }) {
            let _ = fs::remove_file(&self.manifest);
            let _ = fs::remove_dir(folder);
        }
    }

    fn finish(
        self,
        result: Result<PathBuf>,
        mut warnings: Vec<String>,
        dual_audio: bool,
    ) -> Result<Take> {
        let error = result.as_ref().err().map(|error| format!("{error:#}"));
        if let Err(e) = self.update(error.as_deref()) {
            warnings.push(format!("Could not update the recording session: {e:#}"));
        }
        let path = match result {
            Ok(path) => path,
            Err(error) => match error.downcast_ref::<Interrupted>() {
                Some(partial) if partial.path.is_file() => {
                    warnings.push(format!("{error:#}"));
                    partial.path.clone()
                }
                _ => {
                    self.remove_if_empty();
                    return Err(error);
                }
            },
        };
        let review_audio = dual_audio
            && match video_info(&path) {
                Ok(info) => info.audio_tracks >= 2,
                Err(e) => {
                    warnings.push(format!("Could not read audio tracks: {e:#}"));
                    false
                }
            };
        Ok(Take {
            path,
            warnings,
            review_audio,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    fn read(manifest: &Path) -> Value {
        serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap()
    }
    #[test]
    fn takes_stay_in_unique_private_sessions_and_keep_the_original_filename() {
        let root = tempfile::tempdir().unwrap();
        let path = Path::new("project/12.34 - demo");
        assert!(Session::create(root.path(), Path::new("../other")).is_err());
        let session = Session::create(root.path(), path).unwrap();
        let another = Session::create(root.path(), path).unwrap();
        assert_ne!(session.path, another.path);
        let manifest = session.manifest.clone();
        assert_eq!(manifest.parent().unwrap().parent(), Some(root.path()));
        assert_eq!(manifest.parent().unwrap().file_name().unwrap().len(), 36);
        let before = read(&manifest);
        assert_eq!(before["version"], 1);
        assert_eq!(before["filename"], "12.34 - demo.mp4");
        assert_eq!(before["status"], "recording");
        assert!(before["error"].is_null());
        let file = session.path.clone();
        fs::write(&file, b"synthetic").unwrap();
        let take = session.finish(Ok(file.clone()), Vec::new(), false).unwrap();
        assert_eq!(take.path, file);
        assert_eq!(read(&manifest)["status"], "complete");
        assert_eq!(read(&manifest)["createdAt"], before["createdAt"]);
        assert!(!take.review_audio && take.warnings.is_empty());
        let empty = another.manifest.parent().unwrap().to_path_buf();
        assert!(
            another
                .finish(Err(anyhow::anyhow!("no frames")), Vec::new(), false)
                .is_err()
        );
        assert!(!empty.exists());
        assert!(file.is_file());
    }
    #[test]
    fn interrupted_sessions_retain_usable_media_and_report_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let session = Session::create(root.path(), Path::new("Recording")).unwrap();
        let manifest = session.manifest.clone();
        let path = session.path.clone();
        fs::write(&path, b"synthetic").unwrap();
        let err = Interrupted {
            path: path.clone(),
            reason: "display lost".into(),
        };
        let take = session.finish(Err(err.into()), Vec::new(), false).unwrap();
        assert_eq!(take.path, path);
        assert_eq!(read(&manifest)["status"], "interrupted");
        assert!(take.warnings[0].contains("display lost"));
        assert!(
            read(&manifest)["error"]
                .as_str()
                .unwrap()
                .contains("display lost")
        );
        assert!(path.is_file());

        let damaged = Session::create(root.path(), Path::new("Recording")).unwrap();
        let repairable = damaged.path.clone();
        fs::write(&repairable, b"unfinished").unwrap();
        assert!(
            damaged
                .finish(Err(anyhow::anyhow!("truncated")), Vec::new(), false)
                .is_err()
        );
        assert!(repairable.is_file());
    }
}
