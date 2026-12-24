//! The history panel, the floating thumbnails after a capture and images pinned
//! above other windows.
//!
//! Only rendered pixels leave these views. A project's raw image, from before
//! any redaction, goes nowhere but the editor.
mod history;
pub(crate) use history::time_ago;
mod lightbox;
pub(crate) use lightbox::open_gif;
mod motion;
mod native;
pub(crate) use native::Owner;
pub(crate) use native::drag_file;
mod picture;
mod pin;
pub(crate) use pin::PinSource;
#[cfg(test)]
mod testing;
mod thumbnail;
pub(crate) use thumbnail::refresh_thumbnail;
pub(crate) use thumbnail::show_pending_thumbnail;

use crate::{host::Host, preferences::Prefs, style};
use anyhow::{Context, Result, ensure};
use egui::{Align2, Color32, FontId, Painter, Rect, Sense, TextureHandle, Ui, text::LayoutJob};
use image::{RgbaImage, imageops};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime},
};
use winshot_storage::{Export, Format, History, NameContext, Project};

impl Host {
    /// Toggles the history panel, as its shortcut does.
    pub fn show_history(&mut self) {
        history::toggle(self);
    }

    /// Keeps an image above other windows. `origin` is where it was captured.
    pub fn pin_scaled(&mut self, image: RgbaImage, scale: f32, origin: Option<PinSource>) {
        pin::open(self, Arc::new(image), Some(scale), origin);
    }

    /// Recent Captures in the tray copies and previews the existing capture.
    /// Preserve its editable layers for Open in Editor, but copy only the composite.
    pub fn copy_history_entry(&mut self, id: String) {
        let history = self.history.clone();
        let generation = self.history_queue.generation;
        self.job(
            move || {
                let (project, recovered) = history.load_with_recovery(&id)?;
                Ok((project, (!recovered).then_some(id)))
            },
            move |host, (project, id)| {
                if host.history_queue.generation == generation && !host.is_quitting() {
                    host.copy_image(rendered(&project)?, project.scale)?;
                    host.thumbnail(Arc::new(project), id);
                }
                Ok(())
            },
        );
    }

    /// Shows a finished capture in the corner of the screen, or updates the
    /// thumbnail that already shows this history entry.
    pub fn thumbnail(&mut self, project: Arc<Project>, id: Option<String>) {
        if let Err(error) = thumbnail::open(self, project, id) {
            self.show_error(error);
        }
    }
}

/// Rendered pixels and their display scale.
struct Flat {
    image: RgbaImage,
    scale: f32,
}

/// The pixels that may be shown, copied, saved or shared.
fn rendered(project: &Project) -> Result<&RgbaImage> {
    ensure!(
        project.flattened.is_some() || !project.has_edits(),
        "This capture has edits that were not rendered."
    );
    Ok(project.composite())
}

impl Flat {
    #[cfg(test)]
    fn new(project: Project) -> Result<Self> {
        rendered(&project)?;
        Ok(Self {
            scale: project.scale,
            image: project.flattened.unwrap_or(project.image),
        })
    }
    fn load(history: &History, id: &str) -> Result<Self> {
        let (image, scale) = history.image_with_scale(id)?;
        Ok(Self { image, scale })
    }
    fn into_project(self) -> Project {
        Project {
            scale: self.scale,
            ..Project::new(self.image)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Left,
    Right,
    Horizontal,
    Vertical,
}

impl Turn {
    fn apply(self, image: &RgbaImage) -> RgbaImage {
        match self {
            Self::Left => imageops::rotate270(image),
            Self::Right => imageops::rotate90(image),
            Self::Horizontal => imageops::flip_horizontal(image),
            Self::Vertical => imageops::flip_vertical(image),
        }
    }

    fn items<T>(make: impl Fn(Self) -> T) -> [native::Item<T>; 4] {
        [
            ("Rotate Left", "rotate.left", Self::Left),
            ("Rotate Right", "rotate.right", Self::Right),
            ("Flip Horizontal", "flip.horizontal", Self::Horizontal),
            ("Flip Vertical", "flip.vertical", Self::Vertical),
        ]
        .map(|(title, symbol, turn)| native::Item::new(title, symbol, make(turn)))
    }
}

/// Rotates or flips an entry. As in macshot, this renders its annotations.
/// Repeated turns run one after another, each on the result of the last.
fn turn_entry(host: &mut Host, id: String, turn: Turn) {
    let (history, limit, by_edit) = store(host);
    host.queue_history_save(
        0, // The queued operation holds only an ID, loading pixels on the worker.
        move || {
            let flat = Flat::load(&history, &id)?;
            let project = Flat {
                image: turn.apply(&flat.image),
                scale: flat.scale,
            }
            .into_project();
            history.save(&project, Some(&id), limit, by_edit)
        },
        |host, result| {
            result?;
            host.history_changed();
            Ok(())
        },
    );
}

/// What a save of an existing entry needs. Turning history off keeps the
/// entries that are already there, and a limit of zero would delete them.
fn store(host: &Host) -> (History, usize, bool) {
    let limit = match host.prefs.limit() {
        0 => usize::MAX,
        limit => limit,
    };
    (host.history.clone(), limit, host.prefs.by_edit())
}

/// Keeps a capture that is pinned or uploaded but not in the history yet.
fn add_to_history(host: &mut Host, project: &Arc<Project>, id: Option<&str>) {
    let (limit, by_edit) = (host.prefs.limit(), host.prefs.by_edit());
    if id.is_some() || limit == 0 {
        return;
    }
    let (history, project) = (host.history.clone(), project.clone());
    host.queue_history_save(
        crate::history_queue::project_bytes(&project),
        move || history.save(&project, None, limit, by_edit),
        |host, result| {
            result?;
            host.history_changed();
            Ok(())
        },
    );
}

fn template(prefs: &Prefs) -> String {
    prefs.string("filenameTemplate", winshot_storage::DEFAULT_TEMPLATE)
}

/// A new folder for a file that another program will read. It may do so long
/// after a drag, so files stay for a day and go when the next one is made.
fn scratch() -> Result<PathBuf> {
    let root = std::env::temp_dir().join("Winshot").join("winshot-gallery");
    std::fs::create_dir_all(&root)?;
    sweep(&root, Duration::from_secs(24 * 60 * 60));
    Ok(tempfile::Builder::new()
        .prefix("file-")
        .tempdir_in(root)?
        .keep())
}

fn sweep(root: &std::path::Path, age: Duration) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        // A planted link is not a directory here, so it is never followed.
        let old = entry.file_name().to_string_lossy().starts_with("file-")
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && entry
                .metadata()
                .and_then(|data| data.modified())
                .is_ok_and(|time| {
                    SystemTime::now()
                        .duration_since(time)
                        .is_ok_and(|elapsed| elapsed >= age)
                });
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Writes rendered pixels in the user's format for another program.
pub(crate) fn scratch_image(
    image: &RgbaImage,
    options: &Export,
    template: &str,
) -> Result<PathBuf> {
    let name = NameContext::default().filename(template);
    let format = if options.format.available() {
        options.format
    } else {
        Format::Png
    };
    let path = scratch()?.join(format!("{name}.{}", format.extension()));
    winshot_storage::save_image(&path, image, &Export { format, ..*options })?;
    Ok(path)
}

/// Copies an entry's rendered file under a readable name. Another program must
/// not get the stored file, as it could write to it.
fn scratch_entry(
    history: &History,
    entry: &winshot_storage::Entry,
    template: &str,
) -> Result<PathBuf> {
    let source = history.path(&entry.id)?;
    let name = NameContext {
        date: entry.timestamp.into(),
        ..Default::default()
    }
    .filename(template);
    let path = scratch()?.join(format!("{name}.{}", entry.file_extension));
    std::fs::copy(source, &path).context("Could not prepare the image file")?;
    Ok(path)
}

/// White or black at a fraction, as macshot specifies its overlay colors.
fn white(alpha: f32) -> Color32 {
    Color32::from_white_alpha((alpha * 255.).round() as u8)
}
fn black(alpha: f32) -> Color32 {
    Color32::from_black_alpha((alpha * 255.).round() as u8)
}

/// Clicks and drags without keyboard focus. These windows give the keys their
/// own meaning, and a focused widget would take Space and Enter.
fn pointer() -> Sense {
    Sense::CLICK | Sense::DRAG
}

/// One centered line, shortened to fit.
fn centered(painter: &Painter, text: &str, bounds: Rect, size: f32, color: Color32) {
    let mut job = LayoutJob::simple_singleline(text.into(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(bounds.width());
    let galley = painter.layout_job(job);
    let at = Align2::CENTER_CENTER.align_size_within_rect(galley.size(), bounds);
    painter.galley(at.min, galley, color);
}

/// Draws a white symbol, rasterized once per size.
pub(crate) fn symbol(ui: &Ui, name: &'static str, rect: Rect, tint: Color32) {
    let ppp = ui.ctx().pixels_per_point();
    let size = (rect.width() * ppp).round().max(1.) as u32;
    let key = egui::Id::new(("gallery symbol", name, size));
    let cached = ui.data(|data| data.get_temp::<TextureHandle>(key));
    let texture = cached.or_else(|| {
        let image = winshot_resources::icon(name, size, [255; 4])?;
        let texture = style::texture(ui.ctx(), name, &image);
        ui.data_mut(|data| data.insert_temp(key, texture.clone()));
        Some(texture)
    });
    if let Some(texture) = texture {
        let side = size as f32 / ppp;
        let min = rect.center() - egui::Vec2::splat(side / 2.);
        let snapped = ((min.to_vec2() * ppp).round() / ppp).to_pos2();
        let rect = Rect::from_min_size(snapped, egui::Vec2::splat(side));
        ui.painter().image(texture.id(), rect, style::UV, tint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use serde_json::json;

    fn secret() -> Project {
        let mut project = Project::new(RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 255])));
        project.annotations = json!([
            {"tool": 9, "startX": 0., "startY": 0., "endX": 1., "endY": 1.}
        ]);
        project.scale = 2.;
        project
    }

    #[test]
    fn unrendered_edits_never_leave() {
        let mut project = secret();
        assert!(rendered(&project).is_err());
        assert!(Flat::new(project.clone()).is_err());
        project.flattened = Some(RgbaImage::from_pixel(2, 1, Rgba([0, 0, 0, 255])));
        let flat = Flat::new(project).unwrap();
        assert_eq!((flat.image[(0, 0)], flat.scale), (Rgba([0, 0, 0, 255]), 2.));
        let copy = flat.into_project();
        assert!(!copy.has_edits() && copy.flattened.is_none() && copy.scale == 2.);
    }

    #[test]
    fn history_files_contain_rendered_pixels() {
        let folder = tempfile::tempdir().unwrap();
        let history = History::open(folder.path()).unwrap();
        let mut project = secret();
        project.flattened = Some(RgbaImage::from_pixel(2, 1, Rgba([0, 0, 9, 255])));
        let id = history.save(&project, None, 10, true).unwrap();
        let flat = Flat::load(&history, &id).unwrap();
        assert_eq!(flat.image[(1, 0)], Rgba([0, 0, 9, 255]));

        let entry = history.list(true).unwrap().remove(0);
        let path = scratch_entry(&history, &entry, "Shot {yyyy}").unwrap();
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("Shot 2")
        );
        assert_ne!(path, history.path(&id).unwrap());
        assert_eq!(winshot_storage::load_image(&path).unwrap(), flat.image);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn turns_match_their_names() {
        // One row: red, then blue.
        let (red, blue) = (Rgba([255, 0, 0, 255]), Rgba([0, 0, 255, 255]));
        let row = RgbaImage::from_fn(2, 1, |x, _| if x == 0 { red } else { blue });
        let right = Turn::Right.apply(&row);
        assert_eq!((right.dimensions(), right[(0, 0)]), ((1, 2), red));
        assert_eq!(Turn::Left.apply(&row)[(0, 0)], blue);
        assert_eq!(Turn::Horizontal.apply(&row)[(0, 0)], blue);
        assert_eq!(Turn::Vertical.apply(&row), row);
        assert_eq!(Turn::Left.apply(&right), row);
    }

    #[test]
    fn sweeping_spares_recent_folders_and_files() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("file-1");
        std::fs::create_dir(&folder).unwrap();
        let unrelated = root.path().join("other");
        std::fs::create_dir(&unrelated).unwrap();
        std::fs::write(root.path().join("note.txt"), "x").unwrap();
        sweep(root.path(), Duration::from_secs(60));
        assert!(folder.exists());
        sweep(root.path(), Duration::ZERO);
        assert!(!folder.exists() && root.path().join("note.txt").exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn menu_symbols_exist() {
        for item in Turn::items(|turn| turn) {
            assert!(winshot_resources::has_icon(item.symbol));
        }
    }
}
