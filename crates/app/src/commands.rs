use crate::{
    action::{self, Action, Request},
    capture::Goal,
    host::{Host, Role},
    output::image_dialog,
    platform::{self, clipboard},
};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use winshot_resources::tr;
use winshot_storage::{Project, load_image};

impl Host {
    pub fn request(&mut self, request: Request) -> Result<()> {
        use Action::*;
        if self.is_quitting() {
            return Ok(());
        }
        match request {
            Request::Args(list) => {
                for raw in list {
                    if let Some(cmd) =
                        action::argument(&raw, self.prefs.flag("urlSchemeEnabled", true))
                    {
                        self.post(cmd);
                    }
                }
            }
            Request::Open(path) => self.open_file(path, false)?,
            Request::Reopen => {
                self.prefs.set("hideMenuBarIcon", false);
                self.show_settings();
            }
            Request::Translate(lang) => {
                let lang = if lang.is_empty() {
                    self.prefs.string("translateTargetLang", "en")
                } else {
                    lang
                };
                self.capture(Goal::Translate(lang))?;
            }
            Request::Edit(id) => {
                let history = self.history.clone();
                self.job(
                    move || {
                        history
                            .load_with_recovery(&id)
                            .map(|(project, recovered)| (project, id, recovered))
                    },
                    |app, (p, id, recovered)| {
                        app.edit_project(p, (!recovered).then_some(id), None)?;
                        if recovered {
                            app.recovery_notice();
                        }
                        Ok(())
                    },
                );
            }
            Request::Delay(delay) => {
                self.prefs.set("captureDelaySeconds", delay);
                self.refresh();
            }
            Request::Action(action) => match action {
                Quit => self.quit(),
                Stop => {
                    if self.has(Role::Recording) {
                        self.stop_requested = true;
                    }
                }
                a if a.is_record() && self.has(Role::Recording) => self.stop_requested = true,
                Area | Screen | Last | Ocr | Scroll | Quick | Record | RecordScreen | Gif => {
                    self.capture(Goal::Capture(action))?
                }
                History => self.show_history(),
                Settings => self.show_settings(),
                Update => self.check_updates(true),
                ClearHistory => self.clear_history(),
                OpenImage => {
                    let files = image_dialog()
                        .add_filter("Winshot", &["winshot"])
                        .pick_files();
                    for p in files.unwrap_or_default() {
                        self.post(Request::Open(p));
                    }
                }
                OpenVideo => {
                    let files = rfd::FileDialog::new()
                        .set_title(tr("Open Video..."))
                        .add_filter(
                            tr("Video"),
                            &[
                                "mp4", "mov", "m4v", "mkv", "avi", "wmv", "webm", "mpeg", "mpg",
                                "gif",
                            ],
                        )
                        .pick_files();
                    for p in files.unwrap_or_default() {
                        self.open_file(p, true)?;
                    }
                }
                Recordings => {
                    let dir = self.paths.recordings(&self.prefs);
                    std::fs::create_dir_all(&dir)?;
                    platform::reveal(&dir)?;
                }
                Clipboard | Pin => {
                    if self.isolated {
                        bail!("Clipboard access is disabled during a self-test");
                    }
                    self.job(
                        move || clipboard::image(action == Pin),
                        move |host, pixels| {
                            if action == Pin {
                                host.pin(pixels, None);
                                Ok(())
                            } else {
                                host.edit_project(Project::new(pixels), None, None)
                            }
                        },
                    );
                }
            },
        }
        Ok(())
    }
    pub fn open_file(&mut self, path: PathBuf, video: bool) -> Result<()> {
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if video
            || matches!(
                ext.as_str(),
                "mp4" | "mov" | "m4v" | "mkv" | "avi" | "wmv" | "webm" | "mpeg" | "mpg"
            )
        {
            return self.studio(path);
        }
        if self.focus_editor(Some(&path), None) {
            return Ok(());
        }
        self.job(
            move || {
                let project = ext == "winshot";
                let result = if project {
                    Project::open_with_recovery(&path)
                } else {
                    load_image(&path).map(|image| (Project::new(image), false))
                };
                let (image, recovered) = result
                    .with_context(|| format!("{} “{}”", tr("Could not open"), path.display()))?;
                Ok((image, (project && !recovered).then_some(path), recovered))
            },
            |app, (image, path, recovered)| {
                app.edit_project(image, None, path)?;
                if recovered {
                    app.recovery_notice();
                }
                Ok(())
            },
        );
        Ok(())
    }
}
