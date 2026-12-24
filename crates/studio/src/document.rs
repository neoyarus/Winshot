//! The project being edited: undo, selection, saving, and the edits the UI offers.

use crate::model::*;
use crate::scene::auto_zooms;
use crate::source::Source;
use crate::telemetry::{CursorTrack, Telemetry, read_bounded, session_directory, valid_file_name};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Zoom(Id),
    Censor(Id),
    Text(Id),
    Cut(Id),
    Speed(Id),
    Freeze(Id),
    Caption(Id),
}

pub struct Document {
    pub source: Arc<Source>,
    /// Edited freely by the UI. `settle` turns the changes of a finished gesture into one undo step.
    pub project: Project,
    pub selection: Option<Selection>,
    committed: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// The state that counts as unchanged: as opened, or as last exported.
    clean: Project,
    saved: Option<Project>,
    file: PathBuf,
    pub recording: bool,
    opened_project: bool,
    pub title_style: Option<Text>,
}

const NO_ROOM: &str = "Not enough room here";

/// Where the C# Studio kept its projects too, so they carry over.
fn project_directory(root: &Path, video: &Path) -> PathBuf {
    let full = std::path::absolute(video).unwrap_or_else(|_| video.into());
    let digest = Sha256::digest(full.to_string_lossy().to_uppercase().as_bytes());
    root.join(
        digest[..12]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
}

pub fn projects_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Winshot").join("VideoProjects")
}

fn initial_look(telemetry: &Telemetry, recording: bool) -> Look {
    let mut look = Look::default();
    if recording {
        // A new recording starts framed. Other videos open as they are.
        look.frame.enabled = true;
        look.frame.background.gradient_id = "mesh-0".into();
    }
    if let Some(clip) = &telemetry.camera {
        look.camera.follows_recording = clip.placement.is_some();
        if clip.rounded {
            look.camera.shape = CameraShape::RoundedSquare;
        }
        if let Some(frame) = clip.frame {
            let third = |v: f64| ((v * 3.0) as usize).min(2);
            let (x, y) = (
                third(frame.x + frame.w / 2.0),
                third(frame.y + frame.h / 2.0),
            );
            look.camera.position = Position::ALL[y * 3 + x];
        }
    }
    look
}

/// WPF kept a recording's project beside its MP4. The first Rust builds used
/// the path-based project directory for every movie. Prefer an existing Rust
/// edit, then import a matching session as a read-only source. Keep all new
/// writes private, including when the user moved a session to removable media.
fn session_project(video: &Path, directory: &Path, duration: f64) -> Option<Project> {
    let file = video.with_extension("project.json");
    let bytes = read_bounded(&file, 64 * 1024 * 1024)?;
    let mut project = Project::decode(&bytes)?;
    if (project.source_duration - duration).abs() >= 0.05 {
        return None;
    }
    // A sidecar from another machine may only select assets in that session.
    // Replacement camera paths were introduced after WPF and are local only.
    project.camera_path = None;
    project.camera_offset = 0.;
    let background = &mut project.look.frame.background;
    match (&background.kind, &background.image_name) {
        (BackgroundKind::Image, Some(name))
            if valid_file_name(name)
                && std::fs::symlink_metadata(directory.join(name)).is_ok_and(|m| m.is_file()) => {}
        (BackgroundKind::Wallpaper, Some(name))
            if std::env::var_os("WINDIR").is_some_and(|windows| {
                let root = Path::new(&windows).join("Web").join("Wallpaper");
                Path::new(name).starts_with(&root)
                    && std::fs::canonicalize(name).is_ok_and(|path| {
                        std::fs::canonicalize(root).is_ok_and(|root| path.starts_with(root))
                    })
            }) => {}
        _ => background.image_name = None,
    }
    Some(project)
}

/// The camera bubble's size relative to the shorter side of the video.
fn camera_size(source: &Source) -> Option<f64> {
    let frame = source.telemetry.camera.as_ref()?.frame?;
    let (w, h) = source.media.size();
    Some((frame.h * h / w.min(h)).clamp(0.08, 0.6))
}

impl Document {
    pub fn open(video: &Path, media: crate::media::Media, root: &Path) -> Self {
        let telemetry = Telemetry::load(video, media.width, media.height);
        let directory = project_directory(root, video);
        let name = video.file_stem().unwrap_or_default().to_string_lossy();
        let file = directory.join(format!("{name}.project.json"));
        let session = session_directory(video);
        // Both recorders use the v1 session folder. Only WPF stores an
        // unmirrored camera.mp4. Rust's named camera is already mirrored.
        let legacy = session.is_some()
            && telemetry.camera.as_ref().is_some_and(|clip| {
                clip.path
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("camera.mp4"))
            });
        let recording = session.is_some()
            || telemetry.has_pointer()
            || telemetry.camera.is_some()
            || Telemetry::path(video).is_file();
        let source = Arc::new(Source {
            media,
            telemetry,
            directory,
        });
        let duration = source.media.duration;
        let saved = read_bounded(&file, 64 * 1024 * 1024).and_then(|bytes| {
            let mut project = Project::decode(&bytes);
            if let Some(saved) = &mut project {
                // The first Rust projects store the physical flip applied to
                // the file. Preferences and the checkbox describe the result.
                saved.look.camera.mirror ^= source.telemetry.camera_mirror_baked(saved);
            } else {
                // Kept for a rescue by hand rather than overwritten by the next save.
                let _ = std::fs::copy(&file, file.with_extension("damaged"));
            }
            project
        });
        let saved = saved
            .filter(|p| (p.source_duration - duration).abs() < 0.05)
            .or_else(|| session.and_then(|dir| session_project(video, dir, duration)));
        let opened_project = saved.is_some();
        let project = match saved {
            // A different length means another video took over the name.
            Some(mut project) => {
                project.source_duration = duration;
                project.sanitize();
                project
            }
            None => {
                let mut look = initial_look(&source.telemetry, recording);
                if !legacy {
                    look.camera.size = camera_size(&source).unwrap_or(look.camera.size);
                }
                Project::new(duration, look)
            }
        };
        Self {
            source,
            selection: None,
            committed: project.clone(),
            clean: project.clone(),
            saved: Some(project.clone()),
            project,
            undo: vec![],
            redo: vec![],
            file,
            recording,
            opened_project,
            title_style: None,
        }
    }

    /// Only freshly made recordings inherit a remembered appearance. Existing
    /// projects and ordinary movies keep their own look.
    pub fn apply_recording_look(&mut self, mut look: Look) {
        if !self.recording || self.opened_project {
            return;
        }
        look.camera.follows_recording = self.project.look.camera.follows_recording;
        self.project.look = look;
        self.project.sanitize();
        self.committed = self.project.clone();
        self.clean = self.project.clone();
        self.saved = Some(self.project.clone());
    }

    pub fn duration(&self) -> f64 {
        self.project.source_duration
    }

    /// True once the project differs from what was opened or last exported.
    pub fn is_dirty(&self) -> bool {
        self.project != self.clean
    }

    pub fn mark_clean(&mut self, exported: &Project) {
        self.clean = exported.clone();
    }

    /// Makes everything changed since the last call one undo step. Call it when no gesture is
    /// in progress. Returns whether anything changed.
    pub fn settle(&mut self) -> bool {
        if self.project == self.committed {
            return false;
        }
        let previous = std::mem::replace(&mut self.committed, self.project.clone());
        self.undo.push(previous);
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.drop_stale_selection();
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.project != self.committed
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty() && self.project == self.committed
    }

    pub fn undo(&mut self) {
        self.settle();
        if let Some(previous) = self.undo.pop() {
            self.redo
                .push(std::mem::replace(&mut self.project, previous));
            self.restored();
        }
    }

    pub fn redo(&mut self) {
        if self.settle() {
            return;
        }
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, next));
            self.restored();
        }
    }

    fn restored(&mut self) {
        self.committed = self.project.clone();
        self.drop_stale_selection();
    }

    fn drop_stale_selection(&mut self) {
        if self.selection.is_some_and(|s| self.range(s).is_none()) {
            self.selection = None;
        }
    }

    /// Writes the project next to earlier ones, if it changed. Untouched videos leave no file.
    pub fn save(&mut self) -> std::io::Result<()> {
        if !self.needs_save() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.source.directory)?;
        let assets = self.source.background_directory(&self.project);
        if let Some(name) = &self.project.look.frame.background.image_name
            && assets != self.source.directory
        {
            let destination = self.source.directory.join(name);
            let mut original = std::fs::File::open(assets.join(name))?;
            let mut copy = std::fs::File::create_new(&destination)?;
            if let Err(error) =
                std::io::copy(&mut original, &mut copy).and_then(|_| copy.sync_all())
            {
                drop(copy);
                let _ = std::fs::remove_file(destination);
                return Err(error);
            }
        }
        let partial = crate::media::Temp(
            self.file
                .with_extension(format!("{}.partial", Id::new_v4())),
        );
        let mut saved = self.project.clone();
        {
            use std::io::Write;
            let mut out = std::fs::File::create_new(&partial.0)?;
            // Keep private projects compatible with existing Rust builds.
            saved.look.camera.mirror ^= self.source.telemetry.camera_mirror_baked(&saved);
            out.write_all(&saved.encoded())?;
            out.sync_all()?;
        }
        std::fs::rename(&partial.0, &self.file)?;
        saved.look.camera.mirror = self.project.look.camera.mirror;
        self.saved = Some(saved);
        Ok(())
    }

    pub fn needs_save(&self) -> bool {
        self.saved.as_ref() != Some(&self.project)
    }

    /// Copies a picture into the project, so the project survives the original being moved.
    pub fn import_background(&mut self, path: &Path) -> std::io::Result<()> {
        if crate::render::load_picture(path, 64).is_none() {
            return Err(std::io::Error::other("this picture cannot be read"));
        }
        std::fs::create_dir_all(&self.source.directory)?;
        let extension = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let name = format!(
            "background-{}.{extension}",
            &Id::new_v4().simple().to_string()[..8]
        );
        std::fs::copy(path, self.source.directory.join(&name))?;
        let background = &mut self.project.look.frame.background;
        background.kind = BackgroundKind::Image;
        background.image_name = Some(name);
        self.project.look.frame.enabled = true;
        Ok(())
    }

    /// The start and end of an item in recording time.
    pub fn range(&self, selection: Selection) -> Option<(f64, f64)> {
        let p = &self.project;
        macro_rules! find {
            ($items:expr, $id:expr) => {
                $items
                    .iter()
                    .find(|s| s.id == $id)
                    .map(|s| (s.start_time, s.end_time))
            };
        }
        match selection {
            Selection::Zoom(id) => find!(p.zooms, id),
            Selection::Censor(id) => find!(p.censors, id),
            Selection::Text(id) => find!(p.texts, id),
            Selection::Cut(id) => find!(p.cuts, id),
            Selection::Speed(id) => find!(p.speeds, id),
            Selection::Caption(id) => find!(p.captions, id),
            Selection::Freeze(id) => p
                .freezes
                .iter()
                .find(|f| f.id == id)
                .map(|f| (f.at_time, f.at_time + f.hold_duration)),
        }
    }

    /// Moves or resizes an item. Zooms and speed changes stop at their neighbours.
    pub fn set_range(&mut self, selection: Selection, start: f64, end: f64, edge: Edge) {
        let start = start.clamp(0.0, self.duration());
        let end = end.clamp(start, self.duration());
        let p = &mut self.project;
        macro_rules! set {
            ($items:expr, $id:expr) => {
                if let Some(s) = $items.iter_mut().find(|s| s.id == $id) {
                    (s.start_time, s.end_time) = (start, end);
                }
            };
            ($items:expr, $id:expr, apart) => {{
                let others: Vec<_> = $items
                    .iter()
                    .filter(|s| s.id != $id)
                    .map(|s| (s.start_time, s.end_time))
                    .collect();
                if let Some(s) = $items.iter_mut().find(|s| s.id == $id) {
                    (s.start_time, s.end_time) =
                        resolve((start, end), edge, &others, (s.start_time, s.end_time));
                }
            }};
        }
        match selection {
            Selection::Zoom(id) => set!(p.zooms, id, apart),
            Selection::Speed(id) => set!(p.speeds, id, apart),
            Selection::Censor(id) => set!(p.censors, id),
            Selection::Text(id) => set!(p.texts, id),
            Selection::Cut(id) => set!(p.cuts, id),
            Selection::Caption(id) => set!(p.captions, id),
            Selection::Freeze(id) => {
                let last = (p.source_duration - 0.001).max(0.0);
                if let Some(f) = p.freezes.iter_mut().find(|f| f.id == id) {
                    f.at_time = start.min(last);
                }
            }
        }
    }

    pub fn delete_selection(&mut self) {
        let p = &mut self.project;
        match self.selection.take() {
            Some(Selection::Zoom(id)) => p.zooms.retain(|s| s.id != id),
            Some(Selection::Censor(id)) => p.censors.retain(|s| s.id != id),
            Some(Selection::Text(id)) => p.texts.retain(|s| s.id != id),
            Some(Selection::Cut(id)) => p.cuts.retain(|s| s.id != id),
            Some(Selection::Speed(id)) => p.speeds.retain(|s| s.id != id),
            Some(Selection::Freeze(id)) => p.freezes.retain(|s| s.id != id),
            Some(Selection::Caption(id)) => p.captions.retain(|s| s.id != id),
            None => {}
        }
    }

    /// A free stretch around `time` that overlaps nothing in `taken`.
    fn place(
        &self,
        time: f64,
        length: f64,
        taken: impl Iterator<Item = (f64, f64)>,
    ) -> Result<(f64, f64), &'static str> {
        let (mut before, mut after) = (0.0f64, self.duration());
        for (start, end) in taken {
            if start <= time && time < end {
                return Err(NO_ROOM);
            }
            if end <= time {
                before = before.max(end);
            }
            if start > time {
                after = after.min(start);
            }
        }
        let room = after - before;
        if room < 0.3 {
            return Err(NO_ROOM);
        }
        let length = length.min(room);
        let start = (time - 0.25).clamp(before, (after - length).max(before));
        Ok((start, start + length))
    }

    pub fn add_zoom(&mut self, time: f64) -> Result<(), &'static str> {
        if let Some(zoom) = self
            .project
            .zooms
            .iter()
            .find(|z| z.start_time <= time && time < z.end_time)
        {
            self.selection = Some(Selection::Zoom(zoom.id));
            return Ok(());
        }
        let taken = self
            .project
            .zooms
            .iter()
            .map(|z| (z.start_time, z.end_time));
        let (start_time, end_time) = self.place(time, 3.5, taken)?;
        let telemetry = &self.source.telemetry;
        let pointer = telemetry.raw_position(time).unwrap_or_default();
        let style = &self.project.look.zoom;
        let transition = style.transition.duration();
        let zoom = Zoom {
            start_time,
            end_time,
            zoom_level: style.default_level,
            center: Point::new(pointer.x.clamp(0.0, 1.0), pointer.y.clamp(0.0, 1.0)),
            fade_in: transition,
            fade_out: transition * 0.85,
            follows_cursor: telemetry.has_pointer(),
            ..Zoom::default()
        };
        self.selection = Some(Selection::Zoom(zoom.id));
        self.project.zooms.push(zoom);
        Ok(())
    }

    /// Replaces the automatic zooms. Returns how many were added.
    pub fn add_auto_zooms(&mut self) -> Result<usize, &'static str> {
        let p = &mut self.project;
        let telemetry = &self.source.telemetry;
        let manual: Vec<_> = p
            .zooms
            .iter()
            .filter(|z| !z.is_automatic)
            .map(|z| (z.start_time, z.end_time))
            .collect();
        let track = CursorTrack::new(telemetry, p.look.cursor.smoothing);
        let zooms = auto_zooms(
            telemetry,
            &track,
            (p.trim_start, p.trim_end),
            &p.look.zoom,
            &manual,
        );
        if zooms.is_empty() {
            return Err("No clicks or typing found to zoom into");
        }
        let count = zooms.len();
        p.zooms.retain(|z| !z.is_automatic);
        p.zooms.extend(zooms);
        Ok(count)
    }

    pub fn add_cut(&mut self, time: f64) -> Result<(), &'static str> {
        let p = &mut self.project;
        let start_time = (time - 0.5)
            .max(p.trim_start)
            .min((p.trim_end - 1.0).max(p.trim_start));
        let end_time = (start_time + 1.0).min(p.trim_end);
        if end_time - start_time < 0.1 {
            return Err(NO_ROOM);
        }
        let cut = Cut {
            start_time,
            end_time,
            ..Cut::default()
        };
        self.selection = Some(Selection::Cut(cut.id));
        p.cuts.push(cut);
        Ok(())
    }

    pub fn add_speed(&mut self, time: f64) -> Result<(), &'static str> {
        let taken = self
            .project
            .speeds
            .iter()
            .map(|s| (s.start_time, s.end_time));
        let (start_time, end_time) = self.place(time, 3.0, taken)?;
        let speed = Speed {
            start_time,
            end_time,
            ..Speed::default()
        };
        self.selection = Some(Selection::Speed(speed.id));
        self.project.speeds.push(speed);
        Ok(())
    }

    pub fn add_freeze(&mut self, time: f64) {
        let duration = self.duration();
        let at_time = if duration < 0.002 {
            duration / 2.
        } else {
            time.clamp(0.001, duration - 0.001)
        };
        let p = &mut self.project;
        if let Some(freeze) = p
            .freezes
            .iter()
            .find(|f| (f.at_time - at_time).abs() < 0.01)
        {
            self.selection = Some(Selection::Freeze(freeze.id));
            return;
        }
        let freeze = Freeze {
            at_time,
            ..Freeze::default()
        };
        self.selection = Some(Selection::Freeze(freeze.id));
        p.freezes.push(freeze);
    }

    /// Three seconds from `time`, or the last three seconds of the recording.
    fn overlay_range(&self, time: f64) -> (f64, f64) {
        let start = time.clamp(0.0, (self.duration() - 3.0).max(0.0));
        (start, (start + 3.0).min(self.duration()))
    }

    /// Adds a title styled like the last one. Returns a moment at which it is fully visible.
    pub fn add_text(&mut self, time: f64) -> f64 {
        let (start_time, end_time) = self.overlay_range(time);
        let style = self.title_style.clone().unwrap_or_default();
        let text = Text {
            id: Id::new_v4(),
            start_time,
            end_time,
            text: winshot_resources::tr("Title"),
            rect: Text::default().rect,
            ..style
        };
        self.selection = Some(Selection::Text(text.id));
        self.project.texts.push(text);
        (start_time + 0.3).min(end_time)
    }

    pub fn add_censor(&mut self, time: f64) {
        let (start_time, end_time) = self.overlay_range(time);
        let censor = Censor {
            start_time,
            end_time,
            ..Censor::default()
        };
        self.selection = Some(Selection::Censor(censor.id));
        self.project.censors.push(censor);
    }

    pub fn add_caption(&mut self, time: f64) -> Result<(), &'static str> {
        let taken = self
            .project
            .captions
            .iter()
            .map(|c| (c.start_time, c.end_time));
        let (start_time, end_time) = self.place(time, 2.0, taken)?;
        let caption = Caption {
            start_time,
            end_time,
            text: winshot_resources::tr("Caption"),
            ..Caption::default()
        };
        self.selection = Some(Selection::Caption(caption.id));
        self.project.captions.push(caption);
        self.project.look.captions.show = true;
        Ok(())
    }

    pub fn set_trim(&mut self, start: Option<f64>, end: Option<f64>) {
        let duration = self.duration();
        let least = duration.min(0.1);
        let p = &mut self.project;
        if let Some(start) = start {
            p.trim_start = start.min(p.trim_end - least).max(0.0);
        }
        if let Some(end) = end {
            p.trim_end = end.max(p.trim_start + least).min(duration);
        }
    }

    /// The moments the previous and next buttons jump to.
    pub fn boundaries(&self) -> Vec<f64> {
        let p = &self.project;
        let mut times = vec![p.trim_start, p.trim_end];
        times.extend(p.zooms.iter().flat_map(|s| [s.start_time, s.end_time]));
        times.extend(p.censors.iter().flat_map(|s| [s.start_time, s.end_time]));
        times.extend(p.texts.iter().flat_map(|s| [s.start_time, s.end_time]));
        times.extend(p.cuts.iter().flat_map(|s| [s.start_time, s.end_time]));
        times.extend(p.speeds.iter().flat_map(|s| [s.start_time, s.end_time]));
        times.extend(p.freezes.iter().map(|f| f.at_time));
        times
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
    Body,
}

/// Keeps a dragged range clear of its neighbours: an edge stops at them, a moved item stays put.
fn resolve(
    wanted: (f64, f64),
    edge: Edge,
    others: &[(f64, f64)],
    current: (f64, f64),
) -> (f64, f64) {
    const TOUCH: f64 = 1e-4;
    if !others
        .iter()
        .any(|o| o.0 < wanted.1 - TOUCH && o.1 > wanted.0 + TOUCH)
    {
        return wanted;
    }
    match edge {
        Edge::Start => {
            let wall = others
                .iter()
                .map(|o| o.1)
                .filter(|t| *t <= current.1 + TOUCH)
                .fold(wanted.0, f64::max);
            (wall, wanted.1)
        }
        Edge::End => {
            let wall = others
                .iter()
                .map(|o| o.0)
                .filter(|t| *t >= current.0 - TOUCH)
                .fold(wanted.1, f64::min);
            (wanted.0, wall)
        }
        Edge::Body => current,
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::media::{Media, Temp, testing};

    pub struct Fixture {
        pub root: PathBuf,
        pub video: Temp,
    }

    impl Fixture {
        pub fn new(seconds: usize) -> Self {
            let root = std::env::temp_dir().join(format!("winshot-studio-test-{}", Id::new_v4()));
            Self {
                root,
                video: testing::video(seconds),
            }
        }

        /// A silent synthetic WPF recording. The blue camera pauses in the
        /// upper left, then moves to the lower right over a quarter second.
        pub fn recorded_camera() -> Self {
            let root = std::env::temp_dir().join(Id::new_v4().to_string());
            std::fs::create_dir(&root).unwrap();
            let fixture = Self {
                video: Temp(root.join("Screen.mp4")),
                root,
            };
            let write = |name: &str, bytes: &str| {
                std::fs::write(fixture.root.join(name), bytes).unwrap();
            };
            write("session.json", r#"{"version":1,"filename":"Screen.mp4"}"#);
            write(
                "camera-placement.json",
                r#"[
                {"t":0,"x":0.2,"y":0.25,"s":0.25},
                {"t":0.75,"x":0.2,"y":0.25,"s":0.25},
                {"t":1,"x":0.8,"y":0.75,"s":0.4}
            ]"#,
            );
            for (file, color) in [("Screen.mp4", "black"), ("camera.mp4", "blue")] {
                let output = crate::media::ffmpeg()
                    .args([
                        "-f",
                        "lavfi",
                        "-i",
                        &format!("color={color}:s=160x90:r=30:d=2"),
                        "-an",
                        "-c:v",
                        "libx264",
                        "-preset",
                        "ultrafast",
                    ])
                    .arg(crate::media::file_arg(&fixture.root.join(file)))
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            fixture
        }

        pub fn open(&self) -> Document {
            Document::open(
                &self.video.0,
                Media::open(&self.video.0).unwrap(),
                &self.root,
            )
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::Fixture;
    use super::*;

    #[test]
    fn an_interrupted_take_recovers_only_complete_cursor_samples_in_its_own_session() {
        let fixture = Fixture::recorded_camera();
        let partial = fixture.root.join("Screen.winshot.partial");
        let data = br#"{"cursor":[{"ms":0,"x":40,"y":45},{"ms":10,"x":80,"y":90,"click":true},{"ms":20,"x":"#;
        std::fs::write(&partial, data).unwrap();
        let track = Telemetry::load(&fixture.video.0, 160., 90.);
        assert_eq!(
            track.raw_position(0.),
            Some(crate::model::Point::new(0.25, 0.50))
        );
        assert_eq!(track.clicks.len(), 1);
        assert_eq!(std::fs::read(&partial).unwrap(), data);
        std::fs::remove_file(fixture.root.join("session.json")).unwrap();
        assert!(!Telemetry::load(&fixture.video.0, 160., 90.).has_pointer());
    }

    #[test]
    fn named_camera_in_a_v1_session_keeps_its_recorded_orientation_and_size() {
        let fixture = Fixture::recorded_camera();
        std::fs::rename(
            fixture.root.join("camera.mp4"),
            fixture.root.join("Screen.camera.mp4"),
        )
        .unwrap();
        std::fs::write(fixture.root.join("Screen.winshot.json"),
            r#"{"camera":"Screen.camera.mp4","camera_frame":{"x":10,"y":10,"width":36,"height":36}}"#).unwrap();
        let mut document = fixture.open();
        assert!(document.recording);
        assert!(document.project.look.camera.mirror);
        assert!(
            document
                .source
                .telemetry
                .camera_mirror_baked(&document.project)
        );
        assert!((document.project.look.camera.size - 0.4).abs() < 0.001);
        // A WPF look, including one remembered without a camera, carries
        // the user's desired orientation regardless of the recorded pixels.
        document.apply_recording_look(Look::default());
        assert!(document.project.look.camera.mirror);
        document.project.muted = true;
        for mirror in [true, false] {
            document.project.look.camera.mirror = mirror;
            document.save().unwrap();
            assert!(!document.needs_save());
            let disk = Project::decode(&std::fs::read(&document.file).unwrap()).unwrap();
            assert_eq!(disk.look.camera.mirror, !mirror, "original Rust transform");
            let mut reopened = fixture.open();
            reopened.apply_recording_look(Look::default());
            assert_eq!(reopened.project, document.project);
        }
        document.project.camera_path = Some(fixture.root.join("replacement.mp4"));
        document.save().unwrap();
        let disk = Project::decode(&std::fs::read(&document.file).unwrap()).unwrap();
        assert_eq!(disk, document.project);
        assert_eq!(fixture.open().project, document.project);
    }

    #[test]
    fn a_recording_reopens_its_wpf_edit_and_keeps_private_edits_on_reopen() {
        let fixture = Fixture::recorded_camera();
        let project = fixture.video.0.with_extension("project.json");
        let original = include_bytes!("../tests/fixtures/wpf-v1.project.json");
        let mut wpf = Project::decode(original).unwrap();
        wpf.source_duration = 2.;
        wpf.look.frame.background.kind = BackgroundKind::Image;
        wpf.look.frame.background.image_name = Some("background-legacy.png".into());
        wpf.camera_path = Some("not-from-wpf.mp4".into());
        let session_bytes = wpf.encoded();
        std::fs::write(&project, &session_bytes).unwrap();
        let background = fixture.root.join("background-legacy.png");
        image::RgbaImage::new(8, 8).save(&background).unwrap();
        let mut doc = fixture.open();
        assert_eq!(doc.project.zooms.len(), 1);
        assert_eq!(doc.project.zooms[0].id, wpf.zooms[0].id);
        assert_eq!(doc.project.camera_path, None);
        assert_eq!(doc.source.background_directory(&doc.project), fixture.root);
        doc.save().unwrap();
        assert!(!doc.file.exists());
        doc.project.muted = true;
        doc.save().unwrap();
        assert_eq!(std::fs::read(&project).unwrap(), session_bytes);
        assert_eq!(
            doc.source.background_directory(&doc.project),
            doc.source.directory
        );
        std::fs::remove_file(background).unwrap();
        assert_eq!(fixture.open().project, doc.project);
    }

    #[test]
    fn a_wpf_audio_mix_reopens_its_own_project_and_the_recorded_camera() {
        use crate::media::Media;
        let fixture = Fixture::recorded_camera();
        let mix = fixture
            .root
            .join(format!("Screen_mixed_{}.mp4", Id::new_v4()));
        std::fs::copy(&fixture.video.0, &mix).unwrap();
        std::fs::write(
            mix.with_extension("project.json"),
            br#"{"sourceDuration":2,"muted":true}"#,
        )
        .unwrap();
        let open = || Document::open(&mix, Media::open(&mix).unwrap(), &fixture.root);
        let doc = open();
        assert!(doc.recording && doc.opened_project && doc.project.muted);
        assert_eq!(
            doc.source.telemetry.camera.as_ref().unwrap().path,
            fixture.root.join("camera.mp4")
        );
        assert!(!fixture.open().project.muted);
        std::fs::remove_file(&fixture.video.0).unwrap();
        let doc = open();
        assert!(!doc.recording && !doc.opened_project);
        assert!(doc.source.telemetry.camera.is_none());
    }

    #[test]
    fn recording_sidecars_must_belong_to_the_movie_being_edited() {
        let fixture = Fixture::recorded_camera();
        let project = fixture.video.0.with_extension("project.json");
        std::fs::write(&project, br#"{"sourceDuration":70,"muted":true}"#).unwrap();
        assert!(!fixture.open().project.muted, "different duration");
        std::fs::write(
            &project,
            br#"{"sourceDuration":2,"muted":true,"look":{"frame":{
            "background":{"kind":"image","imageName":"../foreign.png"}}}}"#,
        )
        .unwrap();
        let doc = fixture.open();
        assert!(doc.project.muted);
        assert!(doc.project.look.frame.background.image_name.is_none());
        std::fs::remove_file(fixture.root.join("session.json")).unwrap();
        assert!(!fixture.open().project.muted, "generic folder");
    }

    #[test]
    fn a_gesture_is_one_undo_step() {
        let fixture = Fixture::new(4);
        let mut d = fixture.open();
        assert!(!d.can_undo() && !d.is_dirty() && !d.settle());
        for padding in [0.1, 0.2, 0.3] {
            d.project.look.frame.padding = padding;
        }
        assert!(d.settle());
        d.add_cut(2.0).unwrap();
        d.undo();
        assert!(
            d.project.cuts.is_empty() && d.selection.is_none(),
            "an unsettled edit can be undone"
        );
        assert_eq!(d.project.look.frame.padding, 0.3);
        d.undo();
        assert_eq!(d.project.look.frame.padding, 0.08);
        assert!(!d.is_dirty() && !d.can_undo());
        d.redo();
        d.redo();
        assert_eq!(d.project.cuts.len(), 1);
        assert!(d.is_dirty() && !d.can_redo());
        d.mark_clean(&d.project.clone());
        assert!(!d.is_dirty());
    }

    #[test]
    fn projects_are_saved_and_found_again() {
        let fixture = Fixture::new(2);
        let mut d = fixture.open();
        d.save().unwrap();
        assert!(!fixture.root.exists(), "looking at a video writes nothing");
        d.add_text(0.5);
        d.save().unwrap();
        let again = fixture.open();
        assert_eq!(again.project, d.project);
        assert!(!again.is_dirty());
        std::fs::write(&d.file, b"{broken").unwrap();
        assert!(fixture.open().project.texts.is_empty());
        assert!(d.file.with_extension("damaged").exists());
    }

    #[test]
    fn new_items_find_room_and_neighbours_block_drags() {
        let fixture = Fixture::new(4);
        let mut d = fixture.open();
        d.project.source_duration = 10.0;
        d.project.trim_end = 10.0;
        d.add_speed(1.0).unwrap();
        d.add_speed(6.0).unwrap();
        assert_eq!(d.add_speed(6.5), Err(NO_ROOM));
        let first = Selection::Speed(d.project.speeds[0].id);
        assert_eq!(d.range(first), Some((0.75, 3.75)));
        d.set_range(first, 0.75, 7.0, Edge::End);
        assert_eq!(
            d.range(first),
            Some((0.75, 5.75)),
            "it stops at the next one"
        );
        d.set_range(first, 4.0, 9.0, Edge::Body);
        assert_eq!(d.range(first), Some((0.75, 5.75)));
        d.set_range(first, 0.0, 5.0, Edge::Body);
        assert_eq!(d.range(first), Some((0.0, 5.0)));

        d.add_zoom(2.0).unwrap();
        let zoom = d.selection;
        d.selection = None;
        d.add_zoom(2.5).unwrap();
        assert_eq!(
            (d.selection, d.project.zooms.len()),
            (zoom, 1),
            "an existing zoom is selected instead"
        );
        d.delete_selection();
        assert!(d.project.zooms.is_empty() && d.selection.is_none());

        d.set_trim(Some(9.99), None);
        assert!((d.project.trim_end - d.project.trim_start - 0.1).abs() < 1e-9);
    }

    #[test]
    fn recorder_data_sets_up_a_new_project() {
        let fixture = Fixture::new(1);
        let camera = fixture.video.0.with_extension("camera.mp4");
        let sidecar = Telemetry::path(&fixture.video.0);
        std::fs::copy(&fixture.video.0, &camera).unwrap();
        let json = serde_json::json!({
            "cursor": [{ "ms": 0, "x": 10, "y": 10, "click": false }, { "ms": 500, "x": 20, "y": 10, "click": true }],
            "keys": [],
            "camera": { "file": camera.file_name().unwrap().to_string_lossy(),
                        "frame": { "x": 0, "y": 0, "width": 45, "height": 45 }, "shape": "roundedRect" }
        });
        std::fs::write(&sidecar, json.to_string()).unwrap();
        let mut d = fixture.open();
        let look = &d.project.look;
        assert!(look.frame.enabled && look.camera.mirror);
        assert!(!look.camera.follows_recording);
        assert_eq!(
            (look.camera.position, look.camera.size),
            (Position::TopLeft, 0.5)
        );
        assert_eq!(d.add_auto_zooms(), Ok(1));
        assert!(d.project.zooms[0].is_automatic);
        std::fs::remove_file(camera).unwrap();
        std::fs::remove_file(sidecar).unwrap();
    }
}
