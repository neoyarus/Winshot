use crate::{
    action::{self, Action, Request},
    capture::Goal,
    host::{Host, Role},
    output::IMAGE_EXTENSIONS,
    platform::{self, clipboard},
};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use winshot_resources::tr;
use winshot_storage::{Project, load_image_with_scale};

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "m4v", "mkv", "avi", "wmv", "webm", "mpeg", "mpg", "gif",
];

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
            Request::CopyHistory(id) => self.copy_history_entry(id),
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
                    let mut extensions = vec!["winshot"];
                    extensions.extend_from_slice(IMAGE_EXTENSIONS);
                    let files = rfd::FileDialog::new()
                        .set_title(tr(
                            "Choose an image or macshot project to open in the editor",
                        ))
                        .add_filter(tr("Open Image..."), &extensions)
                        .pick_files();
                    for p in files.unwrap_or_default() {
                        self.post(Request::Open(p));
                    }
                }
                OpenVideo => {
                    let files = rfd::FileDialog::new()
                        .set_title(tr("Choose a video to open in macshot editor"))
                        .add_filter(tr("Open Video..."), VIDEO_EXTENSIONS)
                        .pick_files();
                    for p in files.unwrap_or_default() {
                        self.open_file(p, true)?;
                    }
                }
                Recordings => {
                    let dir = self.paths.data.join("Recordings");
                    std::fs::create_dir_all(&dir)?;
                    platform::reveal(&dir)?;
                }
                Clipboard | Pin => {
                    if self.isolated {
                        bail!("Clipboard access is disabled during a self-test");
                    }
                    self.job(
                        move || Ok(clipboard::image_with_scale(action == Pin)),
                        move |host, result| {
                            let (pixels, scale) = match result {
                                Ok(image) => image,
                                Err(error) => {
                                    eprintln!("Reading clipboard content failed: {error:#}");
                                    platform::clipboard_help(action == Pin);
                                    return Ok(());
                                }
                            };
                            if action == Pin {
                                host.pin_scaled(pixels, scale, None);
                                Ok(())
                            } else {
                                let mut project = Project::new(pixels);
                                project.scale = scale;
                                host.edit_import(project)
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
        if video && ext == "gif" {
            crate::gallery::open_gif(self, path);
            return Ok(());
        }
        if video || (ext != "gif" && VIDEO_EXTENSIONS.contains(&ext.as_str())) {
            return self.studio(path);
        }
        if ext != "winshot" && !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            return Ok(());
        }
        let path = std::path::absolute(path)?;
        if self.focus_editor(Some(&path), None) {
            return Ok(());
        }
        self.job(
            move || {
                let project = ext == "winshot";
                let result = if project {
                    Project::open_with_recovery(&path)
                } else {
                    load_image_with_scale(&path).map(|(image, scale)| {
                        let mut project = Project::new(image);
                        project.scale = scale;
                        (project, false)
                    })
                };
                let (image, recovered) = result
                    .with_context(|| format!("{} “{}”", tr("Could not open"), path.display()))?;
                Ok((image, (project && !recovered).then_some(path), recovered))
            },
            |app, (image, path, recovered)| {
                if path.is_none() && !recovered {
                    return app.edit_import(image);
                }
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
