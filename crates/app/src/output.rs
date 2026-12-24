//! A project can contain uncensored source pixels. Image-only actions are
//! routed through composite() so only the rendered result goes to other apps.
use crate::{
    host::Host,
    platform::{clipboard, desktop::Region},
    preferences::Prefs,
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use winshot_resources::tr;
use winshot_storage::{self as storage, Export, Format, NameContext, Project};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Copy,
    Save,
    SaveAs,
    Confirm,
    Pin,
    Upload,
}

#[derive(Clone, Debug, Default)]
pub struct Source {
    pub title: String,
    pub app: String,
}
impl Source {
    pub fn foreground() -> Self {
        let (title, app) = crate::platform::desktop::foreground_info();
        Self { title, app }
    }
    pub fn names<'a>(&'a self, prefs: &'a Prefs, video: bool) -> NameContext<'a> {
        NameContext {
            app: &self.app,
            window: &self.title,
            fallback: if video {
                storage::DEFAULT_RECORDING_TEMPLATE
            } else {
                storage::DEFAULT_TEMPLATE
            },
            no_app_template: prefs.text(
                if video {
                    "recordingFilenameTemplateNoApp"
                } else {
                    "filenameTemplateNoApp"
                },
                "",
            ),
            ..Default::default()
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Destination {
    save: bool,
    copy: bool,
    path: bool,
}
fn destination(output: Output, quick: i32, copy_path: bool) -> Destination {
    match output {
        Output::Copy => Destination {
            copy: true,
            ..Default::default()
        },
        Output::Save | Output::SaveAs => Destination {
            save: true,
            path: copy_path,
            copy: false,
        },
        Output::Confirm => match quick {
            0 => Destination {
                save: true,
                path: copy_path,
                copy: false,
            },
            2 => Destination {
                save: true,
                copy: true,
                path: false,
            },
            3 => Destination::default(),
            4 => Destination {
                save: true,
                copy: false,
                path: true,
            },
            _ => Destination {
                copy: true,
                ..Default::default()
            },
        },
        _ => Destination::default(),
    }
}

impl Prefs {
    pub fn export_options(&self, scale: f32) -> Export {
        Export {
            format: self.get("imageFormat").unwrap_or_default(),
            quality: (self.num("imageQuality", 0.85) * 100.)
                .round()
                .clamp(10., 100.) as u8,
            scale: if self.flag("downscaleRetina", false) {
                scale.max(1.)
            } else {
                1.
            },
            embed_srgb: self.flag("embedSRGBProfile", true),
        }
    }
}
pub fn image_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title(tr("Open Image..."))
        .add_filter(
            tr("Image"),
            &[
                "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "ico", "heic", "heif",
                "avif", "jxr", "wdp",
            ],
        )
}

pub fn unique_path(directory: &Path, relative: &Path, ext: &str) -> Result<PathBuf> {
    ensure!(
        relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_))),
        "Invalid recording name"
    );
    let file = relative
        .file_name()
        .context("Empty recording name")?
        .to_string_lossy();
    let parent = directory.join(relative.parent().unwrap_or(Path::new("")));
    std::fs::create_dir_all(&parent)?;
    for index in 0..10_000 {
        let stem = if index == 0 {
            file.to_string()
        } else {
            format!("{file} ({index})")
        };
        let path = parent.join(format!("{stem}.{ext}"));
        if !path.try_exists()?
            && !path.with_extension("winshot.json").try_exists()?
            && !path.with_extension("camera.mp4").try_exists()?
        {
            return Ok(path);
        }
    }
    anyhow::bail!("Could not find an unused filename")
}

impl Host {
    pub fn capture_sound(&self) {
        if !self.isolated && self.prefs.flag("playCopySound", true) {
            crate::platform::notify_capture();
        }
    }
    pub fn copy_image(&self, pixels: &RgbaImage, scale: f32) -> Result<()> {
        ensure!(
            !self.isolated,
            "The clipboard is unavailable in isolated mode"
        );
        clipboard::copy_image(
            pixels,
            &self.prefs.export_options(scale),
            self.prefs.flag("clipboardIncludesImageFormat", false),
        )?;
        self.capture_sound();
        Ok(())
    }
    pub fn save_image(&mut self, image: &RgbaImage, scale: f32, ask: bool) -> Result<bool> {
        let copy_path = self.prefs.flag("copyPathAfterSave", false);
        let saved = self.write_image(
            image,
            scale,
            ask || self.prefs.int("saveAction", 0) == 1,
            copy_path,
            &Source::default(),
        )?;
        if saved {
            self.capture_sound();
        }
        Ok(saved)
    }
    fn write_image(
        &mut self,
        img: &RgbaImage,
        scale: f32,
        ask: bool,
        copy_path: bool,
        source: &Source,
    ) -> Result<bool> {
        let mut export = self.prefs.export_options(scale);
        let dir = self.paths.save_dir(&self.prefs);
        let template = self
            .prefs
            .text("filenameTemplate", storage::DEFAULT_TEMPLATE);
        let context = source.names(&self.prefs, false);
        let path = if ask {
            if !export.format.available() {
                export.format = Format::Png;
            }
            let name = format!(
                "{}.{}",
                context.filename(template),
                export.format.extension()
            );
            let mut dialog = rfd::FileDialog::new()
                .set_title(tr("Save"))
                .set_directory(&dir)
                .set_file_name(name)
                .add_filter(export.format.display_name(), &[export.format.extension()]);
            for fmt in Format::ALL {
                if fmt != export.format {
                    dialog = dialog.add_filter(fmt.display_name(), &[fmt.extension()]);
                }
            }
            let Some(mut path) = dialog.save_file() else {
                return Ok(false);
            };
            if path.extension().is_none() {
                path.add_extension(export.format.extension());
            }
            export.format = Format::from_path(&path).context("Choose a supported image format")?;
            storage::save_image_with_fallback(&path, img, &export)?
        } else {
            std::fs::create_dir_all(&dir)?;
            storage::save_unique_with(&dir, template, &context, img, &export)?
        };
        if copy_path && !self.isolated {
            clipboard::copy_text(&path.to_string_lossy())?;
        }
        if Format::from_path(&path) != Some(export.format) {
            self.notice(
                format!("{} · {}", tr("Saved as PNG"), path.display()),
                false,
            );
        }
        Ok(true)
    }
    /// Return false on a cancelled dialog. In particular do not destroy the
    /// editable selection or write it to history when a save was cancelled.
    pub fn output(
        &mut self,
        project: &Project,
        source: &Source,
        action: Output,
        position: Option<Region>,
    ) -> Result<bool> {
        let d = destination(
            action,
            self.prefs.int("quickCaptureMode", 1),
            self.prefs.flag("copyPathAfterSave", false),
        );
        let pixels = project.composite();
        ensure!(
            !project.has_edits() || project.flattened.is_some(),
            "This document has no rendered preview"
        );
        let ask = action == Output::SaveAs
            || action == Output::Save && self.prefs.int("saveAction", 0) == 1;
        if d.save && !self.write_image(pixels, project.scale, ask, d.path, source)? {
            return Ok(false);
        }
        if d.copy {
            self.copy_image(pixels, project.scale)?;
        }
        if action == Output::Pin {
            self.pin(pixels.clone(), position);
        }
        if action == Output::Upload && !self.try_upload_image(pixels)? {
            return Ok(false);
        }
        if !d.copy {
            self.capture_sound();
        }
        Ok(true)
    }
    pub fn remember(&mut self, project: Project, action: Output, origin: Option<Region>) {
        let show_preview = self.prefs.flag("showFloatingThumbnail", true)
            && !matches!(action, Output::Pin | Output::Upload);
        let edit = action == Output::Confirm && self.prefs.flag("quickCaptureOpenEditor", false);
        let limit = self.prefs.limit();
        let by_edit = self.prefs.by_edit();
        let history = self.history.clone();
        let project = Arc::new(project);
        let copy = project.clone();
        self.queue_history_save(
            crate::history_queue::project_bytes(&project),
            move || {
                if limit == 0 {
                    Ok(None)
                } else {
                    history.save(&copy, None, limit, by_edit).map(Some)
                }
            },
            move |host, result| {
                let id = match result {
                    Ok(id) => id,
                    Err(error) => {
                        host.show_error(error.context("Unable to update screenshot history"));
                        None
                    }
                };
                if id.is_some() {
                    host.history_changed();
                }
                if !host.is_quitting() {
                    if show_preview {
                        host.thumbnail(project.clone(), id.clone(), origin);
                    }
                    if edit {
                        host.edit_project(Arc::unwrap_or_clone(project), id, None)?;
                    }
                }
                Ok(())
            },
        );
    }
    pub fn save_project(&self, project: &Project, path: Option<&Path>) -> Result<Option<PathBuf>> {
        let path = if let Some(path) = path {
            path.to_owned()
        } else {
            let name = storage::format_filename(
                self.prefs
                    .text("filenameTemplate", storage::DEFAULT_TEMPLATE),
            );
            let Some(mut path) = rfd::FileDialog::new()
                .set_title(tr("Save Project..."))
                .set_directory(self.paths.save_dir(&self.prefs))
                .set_file_name(format!("{name}.winshot"))
                .add_filter("Winshot", &["winshot"])
                .save_file()
            else {
                return Ok(None);
            };
            if path.extension().is_none() {
                path.add_extension("winshot");
            }
            ensure!(
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("winshot")),
                "Save editable projects with the .winshot extension"
            );
            path
        };
        ensure!(
            !self.focus_editor(Some(&path), None),
            "This project is already open in another editor."
        );
        project.save(&path)?;
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_outputs_follow_original_modes() {
        assert_eq!(
            destination(Output::Confirm, 1, true),
            Destination {
                copy: true,
                ..Default::default()
            }
        );
        assert_eq!(
            destination(Output::Confirm, 2, true),
            Destination {
                save: true,
                copy: true,
                path: false
            }
        );
        assert_eq!(
            destination(Output::Confirm, 3, false),
            Destination::default()
        );
        assert_eq!(
            destination(Output::Confirm, 4, false),
            Destination {
                save: true,
                path: true,
                copy: false
            }
        );
        assert_eq!(
            destination(Output::Confirm, -2, false),
            destination(Output::Copy, 0, false)
        );
    }
    #[test]
    fn recording_files_never_overwrite_a_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("clip.winshot.json"), "keep").unwrap();
        assert_eq!(
            unique_path(d, Path::new("clip"), "mp4").unwrap(),
            d.join("clip (1).mp4")
        );
        assert!(unique_path(d, Path::new("../bad"), "mp4").is_err());
    }
    #[test]
    fn export_preferences_do_not_affect_original_dpi() {
        let mut p = Prefs::default();
        p.set("imageQuality", 0.94);
        p.set("imageFormat", "webp");
        assert_eq!(
            p.export_options(1.5),
            Export {
                quality: 94,
                format: Format::Webp,
                ..Default::default()
            }
        );
        p.set("downscaleRetina", true);
        assert_eq!(p.export_options(1.5).scale, 1.5);
    }
}
