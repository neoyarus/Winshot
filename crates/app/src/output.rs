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
    SaveToFolder,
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
    pub fn foreground(hwnd: windows_sys::Win32::Foundation::HWND) -> Self {
        let (title, app) = crate::platform::desktop::foreground_info(hwnd);
        Self { title, app }
    }
    pub fn for_selection(
        &self,
        area: Region,
        screen: Region,
        scale: f32,
        snapped_app: Option<String>,
    ) -> Self {
        let app = if let Some(app) = snapped_app.filter(|s| !s.trim().is_empty()) {
            app_name(&app).to_owned()
        } else if screen.w.saturating_sub(area.w) as f32 <= scale
            && screen.h.saturating_sub(area.h) as f32 <= scale
        {
            // A full display has no single owning app. Use the NoApp template.
            String::new()
        } else {
            self.app.clone()
        };
        Self {
            title: self.title.clone(),
            app,
        }
    }
    pub fn names<'a>(&'a self, prefs: &'a Prefs, video: bool) -> NameContext<'a> {
        NameContext {
            app: app_name(&self.app),
            window: if video { "" } else { &self.title },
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

fn app_name(name: &str) -> &str {
    let name = name.trim();
    if name.eq_ignore_ascii_case(winshot_resources::APP_NAME) {
        ""
    } else {
        name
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
        Output::Save | Output::SaveAs | Output::SaveToFolder => Destination {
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

fn scroll_destination(quick: i32, copy_path: bool, copy_requested: bool) -> Destination {
    let mut output = destination(Output::Confirm, quick, copy_path);
    if copy_requested {
        output.copy = true;
        output.path = false;
    }
    output
}

/// The dialog already has a destination folder. Show only the leaf of the
/// configured relative name, including the no-app template where appropriate.
fn suggested_stem(context: &NameContext<'_>, template: &str) -> String {
    context
        .relative_path(template)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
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
            source_scale: scale,
            embed_srgb: self.flag("embedSRGBProfile", true),
        }
    }
}
pub(crate) const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "ico", "icns", "heic", "heif",
    "avif", "jxr", "wdp",
];

pub fn image_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title(tr("Open Image..."))
        .add_filter(tr("Image"), IMAGE_EXTENSIONS)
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
    let subdirs = relative.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(directory)?;
    storage::create_subdirs(directory, subdirs)?;
    let parent = directory.join(subdirs);
    for index in 1..=10_000 {
        let stem = if index == 1 {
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
        self.copy_image_silently(pixels, scale)?;
        self.capture_sound();
        Ok(())
    }
    pub(crate) fn copy_image_silently(&self, pixels: &RgbaImage, scale: f32) -> Result<()> {
        ensure!(
            !self.isolated,
            "The clipboard is unavailable in isolated mode"
        );
        clipboard::copy_image(
            pixels,
            &self.prefs.export_options(scale),
            self.prefs.flag("clipboardIncludesImageFormat", false),
        )
    }
    pub fn save_image(&mut self, image: &RgbaImage, scale: f32, ask: bool) -> Result<bool> {
        self.save_image_named(image, scale, ask, None)
    }
    pub(crate) fn save_image_named(
        &mut self,
        image: &RgbaImage,
        scale: f32,
        ask: bool,
        stem: Option<&str>,
    ) -> Result<bool> {
        let copy_path = self.prefs.flag("copyPathAfterSave", false);
        let saved = self.write_image(
            image,
            scale,
            ask || self.prefs.int("saveAction", 0) == 1,
            copy_path,
            &Source::default(),
            stem,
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
        stem: Option<&str>,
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
            let stem = stem
                .map(str::to_owned)
                .unwrap_or_else(|| suggested_stem(&context, template));
            let name = format!("{stem}.{}", export.format.extension());
            let mut dialog = rfd::FileDialog::new()
                .set_title(tr("Save"))
                .set_directory(&dir)
                .set_file_name(name)
                .add_filter(export.format.display_name(), &[export.format.extension()]);
            for fmt in Format::ALL {
                if fmt != export.format && fmt.available() {
                    dialog = dialog.add_filter(fmt.display_name(), &[fmt.extension()]);
                }
            }
            if !self.current_hwnd.is_null() {
                dialog = dialog.set_parent(&crate::gallery::Owner(self.current_hwnd));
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
            let selected = if self.isolated {
                std::fs::create_dir_all(&dir)?;
                None
            } else if self.prefs.path("saveDirectory").is_none() || !dir.is_dir() {
                let mut dialog = rfd::FileDialog::new()
                    .set_title(tr("Choose a folder"))
                    .set_directory(&dir);
                if !self.current_hwnd.is_null() {
                    dialog = dialog.set_parent(&crate::gallery::Owner(self.current_hwnd));
                }
                let Some(chosen) = dialog.pick_folder() else {
                    return Ok(false);
                };
                Some(chosen)
            } else {
                None
            };
            let saved = storage::save_unique_with(
                selected.as_ref().unwrap_or(&dir),
                template,
                &context,
                img,
                &export,
            )?;
            if let Some(dir) = selected {
                self.prefs.set("saveDirectory", dir);
                self.preferences_changed();
            }
            saved
        };
        if copy_path
            && !self.isolated
            && let Err(err) = clipboard::copy_text(&path.to_string_lossy())
        {
            // The file is already committed. Preserve the successful action and
            // history entry, even if a clipboard manager holds the clipboard.
            self.show_error(err.context(format!(
                "Saved {} but could not copy its path",
                path.display()
            )));
        }
        if Format::from_path(&path) != Some(export.format) {
            self.notice(
                format!("{} · {}", tr("Saved as PNG"), path.display()),
                false,
            );
        }
        Ok(true)
    }
    pub(crate) fn asks_for_path(&self, action: Output) -> bool {
        action == Output::SaveAs || action == Output::Save && self.prefs.int("saveAction", 0) == 1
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
        let ask = self.asks_for_path(action);
        // In Save + Copy, complete both independent actions. If one fails, a
        // successful sibling still deserves its history entry and preview.
        let mut copied = false;
        if d.copy {
            match self.copy_image(pixels, project.scale) {
                Ok(()) => copied = true,
                Err(err) if d.save => self.show_error(err),
                Err(err) => return Err(err),
            }
        }
        if d.save {
            match self.write_image(pixels, project.scale, ask, d.path, source, None) {
                Ok(false) if !copied || position.is_some() => return Ok(false),
                Err(err) if copied && position.is_none() => self.show_error(err),
                Err(err) => return Err(err),
                _ => {}
            }
        }
        if action == Output::Pin {
            let source = position.map(|area| crate::gallery::PinSource::capture(area, project));
            self.pin_scaled(pixels.clone(), project.scale, source);
        }
        if action == Output::Upload && !self.try_upload_image(pixels, true)? {
            return Ok(false);
        }
        if !copied {
            self.capture_sound();
        }
        Ok(true)
    }
    /// A finished scrolling capture follows quick-capture settings, except
    /// Ctrl+C always keeps the image (never a path) on the clipboard.
    pub(crate) fn deliver_scroll(&mut self, project: Project, copy_requested: bool) -> Result<()> {
        ensure!(
            !project.has_edits() || project.flattened.is_some(),
            "This document has no rendered preview"
        );
        let d = scroll_destination(
            self.prefs.int("quickCaptureMode", 1),
            self.prefs.flag("copyPathAfterSave", false),
            copy_requested,
        );
        let image = project.composite();
        if d.copy
            && let Err(err) = self.copy_image(image, project.scale)
        {
            self.show_error(err);
        }
        if d.save
            && let Err(err) = self.write_image(
                image,
                project.scale,
                false,
                d.path,
                &Source::default(),
                None,
            )
        {
            self.show_error(err);
        }
        if !d.copy {
            self.capture_sound();
        }
        // Scrolling is complete and its selection is gone. Keep a recoverable
        // result even if the user cancelled Save or the clipboard was busy.
        self.remember(project, Output::Confirm);
        Ok(())
    }
    pub fn remember(&mut self, project: Project, action: Output) {
        let show_preview = self.prefs.flag("showFloatingThumbnail", true)
            && !matches!(action, Output::Pin | Output::Upload);
        let edit = !matches!(action, Output::Pin | Output::Upload)
            && self.prefs.flag("quickCaptureOpenEditor", false);
        let limit = self.prefs.limit();
        let by_edit = self.prefs.by_edit();
        let history = self.history.clone();
        let project = Arc::new(project);
        let copy = project.clone();
        let (id_sender, id_receiver) = crossbeam_channel::bounded(1);
        if show_preview
            && !self.is_quitting()
            && let Err(error) =
                crate::gallery::show_pending_thumbnail(self, project.clone(), id_receiver)
        {
            self.show_error(error);
        }
        self.queue_history_save(
            crate::history_queue::project_bytes(&project),
            move || {
                let saved = if limit == 0 {
                    Ok(None)
                } else {
                    history.save(&copy, None, limit, by_edit).map(Some)
                };
                let _ = id_sender.send(saved.as_ref().ok().cloned().flatten());
                saved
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
                if edit && !host.is_quitting() {
                    host.edit_project(Arc::unwrap_or_clone(project), id, None)?;
                }
                Ok(())
            },
        );
    }
    pub(crate) fn project_destination(
        &self,
        current: Option<&Path>,
        choose: bool,
    ) -> Result<Option<PathBuf>> {
        let path = if let Some(path) = current.filter(|_| !choose) {
            path.to_owned()
        } else {
            ensure!(!self.isolated, "File dialogs are disabled in isolated mode");
            let name = current
                .and_then(Path::file_name)
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    let name = storage::format_filename(
                        self.prefs
                            .text("filenameTemplate", storage::DEFAULT_TEMPLATE),
                    );
                    format!("{name}.winshot")
                });
            let folder = current
                .and_then(Path::parent)
                .map(Path::to_owned)
                .unwrap_or_else(|| self.paths.save_dir(&self.prefs));
            let mut dialog = rfd::FileDialog::new()
                .set_title(tr("Save Project..."))
                .set_directory(folder)
                .set_file_name(name)
                .add_filter("Winshot", &["winshot"]);
            if !self.current_hwnd.is_null() {
                dialog = dialog.set_parent(&crate::gallery::Owner(self.current_hwnd));
            }
            let Some(mut path) = dialog.save_file() else {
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
        Ok(Some(path))
    }
    pub fn save_project(&self, project: &Project, path: Option<&Path>) -> Result<Option<PathBuf>> {
        let Some(path) = self.project_destination(path, false)? else {
            return Ok(None);
        };
        project.save(&path)?;
        if !self.isolated {
            crate::platform::recent_document(&path);
            self.capture_sound();
        }
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filename_context_uses_the_snap_owner_or_no_app_on_a_full_screen() {
        let source = Source {
            app: "Editor".into(),
            title: "Document".into(),
        };
        let screen = Region::new(-3840, 0, 3840, 2160);
        let full = Region::new(-3839, 0, 3838, 2160);
        assert_eq!(source.for_selection(full, screen, 2., None).app, "");
        assert_eq!(source.for_selection(full, screen, 1.5, None).app, "Editor");
        assert_eq!(
            source
                .for_selection(full, screen, 2., Some(String::new()))
                .app,
            ""
        );
        let snap = source.for_selection(full, screen, 2., Some("Paint".into()));
        assert_eq!(snap.app, "Paint");
        assert_eq!(snap.title, "Document");
        let own_window = source.for_selection(full, screen, 2., Some(" WINSHOT ".into()));
        assert_eq!(own_window.app, "");
    }
    #[test]
    fn save_as_follows_the_default_save_action_but_never_changes_quick_output() {
        let folder = tempfile::tempdir().unwrap();
        let mut host = Host::create(
            crate::preferences::Paths::isolated(folder.path()),
            Prefs::default(),
            true,
        )
        .unwrap();
        for ask in [false, true] {
            host.prefs.set("saveAction", i32::from(ask));
            assert_eq!(host.asks_for_path(Output::Save), ask);
            assert!(host.asks_for_path(Output::SaveAs));
            assert!(!host.asks_for_path(Output::SaveToFolder));
            assert!(!host.asks_for_path(Output::Confirm));
        }
    }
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
            d.join("clip (2).mp4")
        );
        std::fs::write(d.join("clip (2).camera.mp4"), "keep").unwrap();
        assert_eq!(
            unique_path(d, Path::new("clip"), "mp4").unwrap(),
            d.join("clip (3).mp4")
        );
        std::fs::write(d.join("existing.gif"), "keep").unwrap();
        assert_eq!(
            unique_path(d, Path::new("existing"), "gif").unwrap(),
            d.join("existing (2).gif")
        );
        assert!(unique_path(d, Path::new("../bad"), "mp4").is_err());
    }
    #[test]
    fn output_names_fall_back_per_media_type_and_keep_subfolders_out_of_the_dialog() {
        let mut prefs = Prefs::default();
        prefs.set("recordingFilenameTemplateNoApp", "video/clip");
        prefs.set("filenameTemplateNoApp", "shots/image");
        let source = Source::default();
        let recording = source.names(&prefs, true);
        assert_eq!(
            recording.relative_path("{app}/test"),
            Path::new("video/clip")
        );
        assert_eq!(suggested_stem(&recording, "{app}/test"), "clip");
        assert_eq!(
            suggested_stem(&source.names(&prefs, false), "{app}/test"),
            "image"
        );
    }
    #[test]
    fn scrolling_ctrl_c_overrides_copy_and_path_without_changing_save() {
        for quick in 0..=4 {
            assert_eq!(
                scroll_destination(quick, true, false),
                destination(Output::Confirm, quick, true)
            );
            assert_eq!(
                scroll_destination(quick, true, true),
                Destination {
                    save: matches!(quick, 0 | 2 | 4),
                    copy: true,
                    path: false
                }
            );
        }
    }
    #[test]
    fn a_failed_clipboard_action_does_not_cancel_the_requested_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let paths = crate::preferences::Paths::isolated(dir.path());
        let mut prefs = Prefs::default();
        prefs.set("quickCaptureMode", 2);
        prefs.set("filenameTemplate", "sample");
        let mut host = Host::create(paths, prefs, true)?;
        let image = RgbaImage::from_pixel(24, 16, image::Rgba([55, 104, 24, 255]));
        let project = Project::new(image);
        assert!(host.output(&project, &Source::default(), Output::Confirm, None)?);
        assert_eq!(
            storage::load_image(host.paths.pictures.join("sample.png"))?,
            project.image
        );
        Ok(())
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
                source_scale: 1.5,
                ..Default::default()
            }
        );
        p.set("downscaleRetina", true);
        assert_eq!(p.export_options(1.5).scale, 1.5);
    }
}
