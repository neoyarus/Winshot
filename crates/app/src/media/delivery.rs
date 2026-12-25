//! Review audio and publish an optional copy after the capture UI has closed.
//! Every operation starts from the recoverable take. The worker never mutates it.
use super::{
    Destination, Flow, Host, Layout, Prefs, Role, Task, View, session::Take, tr, unique_path,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU32, Ordering},
    },
    time::Duration,
};
use tempfile::{NamedTempFile, TempDir};
use winshot_recording::{Gif, Sidecar, convert_to_gif, mix_audio_with_progress};
use winshot_studio::FileStamp;

/// Session MP4s and published copies outlive this workflow. A converted GIF
/// belongs to it until a successful clipboard file-drop transfers its lease.
struct RecordingFile {
    path: PathBuf,
    scratch: Option<TempDir>,
}

impl From<PathBuf> for RecordingFile {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            scratch: None,
        }
    }
}

impl RecordingFile {
    fn gif(source: &Path, scratch: TempDir) -> Result<Self> {
        let path = scratch
            .path()
            .join(source.file_name().context("Missing filename")?)
            .with_extension("gif");
        Ok(Self {
            path,
            scratch: Some(scratch),
        })
    }

    fn copy_to_clipboard(self, copy: impl FnOnce(PathBuf) -> Result<()>) -> Result<()> {
        copy(self.path)?;
        if let Some(scratch) = self.scratch {
            let _ = scratch.keep();
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct Delivery {
    pub destination: Destination,
    pub relative: PathBuf,
    pub gif: Option<Gif>,
}

impl Delivery {
    pub fn start(&self, host: &mut Host, take: Take) -> Result<()> {
        if host.is_quitting() {
            return Ok(());
        }
        if !take.warnings.is_empty() {
            host.notice(take.warnings.join("\n"), true);
        }
        if take.review_audio {
            host.open(Processing::new(self, take.path, Operation::Mix));
            Ok(())
        } else {
            self.after_audio(host, take.path)
        }
    }

    fn after_audio(&self, host: &mut Host, path: PathBuf) -> Result<()> {
        if self.destination == Destination::Editor {
            return host.deliver_recording(
                path,
                self.destination,
                self.gif.as_ref().map(|g| g.fps),
            );
        }
        if let Some(gif) = &self.gif {
            let options = gif.clone();
            let mut work = Processing::new(self, path, Operation::Gif);
            work.run(move |source, state| {
                let output = RecordingFile::gif(source, super::share::recording_scratch()?)?;
                convert_to_gif(source, &output.path, options.fps, options.scale, |p| {
                    state.report(p)
                })?;
                Ok(output)
            });
            host.open(work);
            Ok(())
        } else {
            self.after_conversion(host, path.into())
        }
    }

    fn after_conversion(&self, host: &mut Host, source: RecordingFile) -> Result<()> {
        if self.destination == Destination::Clipboard {
            return source
                .copy_to_clipboard(|path| host.deliver_recording(path, self.destination, None));
        }
        let source = Arc::new(source);
        let plan = self.clone();
        let prefs = host.prefs.clone();
        // Probing a disconnected network folder can block for several seconds.
        host.job(
            move || Ok(save_folder(&prefs)),
            move |host, folder| {
                if let Some(folder) = folder {
                    plan.save(host, source, Target::Automatic(folder));
                } else if !host.is_quitting() {
                    plan.prompt(host, source);
                }
                Ok(())
            },
        );
        Ok(())
    }

    fn prompt(&self, host: &mut Host, source: Arc<RecordingFile>) {
        let plan = self.clone();
        let name = source
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let ext = extension(&source.path);
        host.job(
            move || {
                rfd::FileDialog::new()
                    .set_title(tr("Save Recording"))
                    .add_filter(ext.to_ascii_uppercase(), &[ext])
                    .set_file_name(name)
                    .save_file()
                    .map(Target::chosen)
                    .transpose()
            },
            move |host, chosen| {
                if !host.is_quitting()
                    && let Some(target) = chosen
                {
                    plan.save(host, source, target);
                }
                Ok(())
            },
        );
    }

    fn save(&self, host: &mut Host, source: Arc<RecordingFile>, target: Target) {
        let automatic = matches!(target, Target::Automatic(_));
        let name = self.relative.clone();
        let mut work = Processing::with_source(self, source, Operation::Save { automatic });
        work.run(move |source, state| publish_copy(source, &name, target, state));
        host.open(work);
    }
}

fn extension(path: &Path) -> &'static str {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
    {
        "gif"
    } else {
        "mp4"
    }
}

fn save_folder(prefs: &Prefs) -> Option<PathBuf> {
    ["recordingSaveDirectory", "saveDirectory"]
        .into_iter()
        .filter_map(|key| prefs.path(key))
        .find(|folder| folder.is_dir())
}

enum Target {
    Automatic(PathBuf),
    Chosen(PathBuf, Option<FileStamp>),
}

impl Target {
    /// Snapshot the user's selection before returning from the dialog worker.
    fn chosen(path: PathBuf) -> Result<Self> {
        let stamp = FileStamp::read(&path)?;
        Ok(Self::Chosen(path, stamp))
    }
}

fn publish_copy(
    source: &Path,
    name: &Path,
    target: Target,
    progress: &Progress,
) -> Result<PathBuf> {
    ensure!(progress.report(0.), "cancelled");
    let mut input = File::open(source).context("Could not open the recording")?;
    let size = input.metadata()?.len();
    ensure!(size > 0, "The recording is empty");
    let (path, replace) = match target {
        Target::Automatic(root) => (unique_path(&root, name, extension(source))?, None),
        Target::Chosen(file, stamp) => (file, stamp),
    };
    let folder = path.parent().context("Missing destination folder")?;
    ensure!(
        !path.is_file() || fs::canonicalize(source)? != fs::canonicalize(&path)?,
        "Choose a different destination from the original recording"
    );
    let mut output = NamedTempFile::new_in(folder)?;
    let mut buffer = vec![0; 512 * 1024];
    let mut copied = 0;
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        output.write_all(&buffer[..read])?;
        copied += read as u64;
        ensure!(
            progress.report((copied as f64 / size as f64).min(0.999)),
            "cancelled"
        );
    }
    ensure!(copied == size, "The recording changed while being saved");
    output.as_file().sync_all()?;
    ensure!(progress.report(1.), "cancelled");
    publish(output, &path, replace)?;
    Ok(path)
}

fn publish(output: NamedTempFile, path: &Path, replace: Option<FileStamp>) -> Result<()> {
    if replace.is_some() {
        ensure!(
            FileStamp::read(path)? == replace,
            "The destination changed during the copy. Choose Save As again."
        );
        output.persist(path)?;
    } else {
        output.persist_noclobber(path)?;
    }
    Ok(())
}

fn mixed_recording(source: &Path, volumes: [f32; 2], state: &Progress) -> Result<PathBuf> {
    let name = source.file_stem().unwrap_or_default().to_string_lossy();
    let file = source.with_file_name(format!(
        "{name}_mixed_{:?}.mp4",
        windows::core::GUID::new()?
    ));
    mix_audio_with_progress(source, &file, &volumes, |p| state.report(p))?;
    if winshot_studio::is_recording_take(source) {
        if let Err(error) = crate::preferences::write_json(
            &file.with_extension("mix.json"),
            &serde_json::json!({"source": source.file_name().unwrap_or_default().to_string_lossy()}),
        ) {
            let _ = fs::remove_file(&file);
            return Err(error);
        }
        return Ok(file);
    }
    // The named sidecar stores relative camera paths. Preserve those paths
    // and the editable pointer when Studio opens the new file.
    let sidecar = Sidecar::path_for(source);
    if sidecar.is_file()
        && let Err(error) = fs::copy(&sidecar, Sidecar::path_for(&file))
    {
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(Sidecar::path_for(&file));
        return Err(error.into());
    }
    Ok(file)
}

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const PUBLISHING: u8 = 2;

#[derive(Default)]
struct Progress {
    fraction: AtomicU32,
    state: AtomicU8,
}
impl Progress {
    fn report(&self, fraction: f64) -> bool {
        if fraction >= 1. {
            if self
                .state
                .compare_exchange(RUNNING, PUBLISHING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return false;
            }
        } else if self.state.load(Ordering::Acquire) == CANCELLED {
            return false;
        }
        self.fraction
            .store((fraction * 1000.) as u32, Ordering::Relaxed);
        true
    }
    fn cancel(&self) {
        let _ =
            self.state
                .compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
    }
    fn cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == CANCELLED
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Mix,
    Gif,
    Save { automatic: bool },
}

struct Processing {
    plan: Delivery,
    operation: Operation,
    source: Arc<RecordingFile>,
    volumes: [f32; 2],
    progress: Arc<Progress>,
    task: Option<Task<RecordingFile>>,
}

impl Processing {
    fn panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_gray(40))
                    .inner_margin(egui::Margin::symmetric(18, 12)),
            )
            .show(ctx, |ui| self.controls(ui));
    }

    fn new(plan: &Delivery, source: PathBuf, operation: Operation) -> Self {
        Self::with_source(plan, Arc::new(source.into()), operation)
    }

    fn with_source(plan: &Delivery, source: Arc<RecordingFile>, operation: Operation) -> Self {
        Self {
            plan: plan.clone(),
            source,
            operation,
            volumes: [1., 1.],
            progress: Default::default(),
            task: None,
        }
    }

    fn run<T: Into<RecordingFile>>(
        &mut self,
        worker: impl FnOnce(&Path, &Progress) -> Result<T> + Send + 'static,
    ) {
        let (source, state) = (self.source.clone(), self.progress.clone());
        self.task = Some(Task::start(move || {
            worker(&source.path, &state).map(Into::into)
        }));
    }

    fn complete(&self, result: Result<RecordingFile>, host: &mut Host) -> Result<()> {
        if host.is_quitting() {
            // An in-flight GIF export can still have a requested folder copy.
            // Leave the original take intact and avoid prompting during exit.
            if let Ok(file) = result
                && matches!(
                    self.plan.destination,
                    Destination::Explorer | Destination::Save
                )
            {
                match self.operation {
                    Operation::Gif => self.plan.after_conversion(host, file)?,
                    Operation::Mix if self.task.is_some() => {
                        self.plan.after_audio(host, file.path)?
                    }
                    _ => {}
                }
            }
            return Ok(());
        }
        let file = match result {
            Ok(file) => file,
            Err(error) => {
                if !self.progress.cancelled() {
                    if self.operation == (Operation::Save { automatic: true })
                        && self.plan.destination == Destination::Explorer
                    {
                        self.plan.prompt(host, self.source.clone());
                        return Ok(());
                    }
                    host.show_error(if self.operation == Operation::Gif {
                        error.context(tr("Export failed"))
                    } else {
                        error
                    });
                }
                match self.operation {
                    Operation::Mix => self.source.path.clone().into(),
                    Operation::Gif if !self.progress.cancelled() => self.source.path.clone().into(),
                    _ => return Ok(()),
                }
            }
        };
        match self.operation {
            Operation::Mix => self.plan.after_audio(host, file.path),
            Operation::Gif => self.plan.after_conversion(host, file),
            Operation::Save { .. } => {
                host.deliver_recording(file.path, self.plan.destination, None)
            }
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let pending = self.task.is_some();
        if pending {
            let p = self.progress.fraction.load(Ordering::Relaxed) as f32 / 1000.;
            let status = if self.progress.cancelled() {
                "Cancelling..."
            } else if matches!(self.operation, Operation::Save { .. }) {
                "Saving..."
            } else {
                "Exporting..."
            };
            ui.strong(format!("{}  {:.0}%", tr(status), p * 100.));
            ui.add(egui::ProgressBar::new(p).desired_height(8.));
        } else {
            ui.strong(tr("Adjust volume for each audio track:"));
        }
        if self.operation == Operation::Mix {
            ui.add_enabled_ui(!pending, |ui| {
                egui::Grid::new("mix")
                    .min_col_width(90.)
                    .spacing([6., 6.])
                    .show(ui, |ui| {
                        ui.spacing_mut().slider_width = 224.;
                        for (index, label) in
                            ["Microphone:", "System audio:"].into_iter().enumerate()
                        {
                            ui.label(egui::RichText::new(tr(label)).size(12.));
                            let mut volume = f64::from(self.volumes[index]);
                            if crate::style::slider(ui, &mut volume, 0. ..=1., 0.).changed() {
                                self.volumes[index] = volume as f32;
                            }
                            ui.end_row();
                        }
                    });
            });
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = |key| egui::Button::new(tr(key)).min_size(egui::vec2(115., 30.));
                if self.operation == Operation::Mix
                    && (ui.add_enabled(!pending, button("Merge Audio")).clicked()
                        || (!pending && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                {
                    let volumes = self.volumes;
                    self.run(move |source, state| mixed_recording(source, volumes, state));
                }
                if ui
                    .add_enabled(
                        self.progress.state.load(Ordering::Acquire) == RUNNING,
                        button(if pending { "Cancel" } else { "Keep Separate" }),
                    )
                    .clicked()
                {
                    self.progress.cancel();
                }
            });
        });
    }
}

impl View for Processing {
    fn needs_shutdown_wait(&self) -> bool {
        true
    }

    fn layout(&self) -> Layout {
        let mut layout = if self.operation == Operation::Mix {
            Layout::window(Role::Progress, tr("Audio Tracks"), 380., 160.)
        } else {
            Layout::window(
                Role::Progress,
                tr(if self.operation == Operation::Gif {
                    "Exporting..."
                } else {
                    "Saving..."
                }),
                380.,
                122.,
            )
        };
        layout.builder = layout
            .builder
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false);
        layout
    }
    fn close(&mut self, _: &mut Host) -> bool {
        self.progress.cancel();
        false
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        // A pending audio review needs no choice during shutdown. A running
        // conversion or file copy must drain before the host can exit.
        if (host.is_quitting() && self.task.is_none())
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.progress.cancel();
        }
        self.panel(ctx);
        let result = match &self.task {
            Some(task) => task.poll(),
            None if self.progress.cancelled() => Some(Ok(self.source.path.clone().into())),
            None => None,
        };
        if let Some(result) = result {
            if let Err(error) = self.complete(result, host) {
                host.show_error(error);
            }
            return Ok(Flow::Close);
        }
        if self.task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        Ok(Flow::Keep)
    }
}

impl Drop for Processing {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_converted_gif_survives_only_a_successful_file_drop() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("Take.1.mp4");
        fs::write(&source, b"original")?;
        let convert = || -> Result<RecordingFile> {
            let file = RecordingFile::gif(&source, tempfile::tempdir_in(root.path())?)?;
            assert_eq!(file.path.file_name().unwrap(), "Take.1.gif");
            fs::write(&file.path, b"GIF89a...")?;
            Ok(file)
        };
        let cancelled = convert()?;
        let scratch = cancelled.path.parent().unwrap().to_owned();
        drop(cancelled);
        assert!(!scratch.exists());

        let failed = convert()?;
        let scratch = failed.path.parent().unwrap().to_owned();
        assert!(failed.copy_to_clipboard(|_| anyhow::bail!("busy")).is_err());
        assert!(!scratch.exists());

        let waiting = Arc::new(convert()?);
        let worker = waiting.clone();
        let scratch = waiting.path.parent().unwrap().to_owned();
        drop(waiting);
        let saved = publish_copy(
            &worker.path,
            Path::new("saved"),
            Target::Automatic(root.path().to_owned()),
            &Progress::default(),
        )?;
        drop(worker);
        assert!(!scratch.exists());
        assert_eq!(fs::read(&saved)?, b"GIF89a...");

        let clipboard = convert()?;
        let path = clipboard.path.clone();
        clipboard.copy_to_clipboard(|offered| {
            assert_eq!(offered, path);
            assert!(path.exists());
            Ok(())
        })?;
        assert_eq!(fs::read(&path)?, b"GIF89a...");
        assert_eq!(fs::read(&source)?, b"original");
        Ok(())
    }

    #[test]
    fn late_file_changes_never_inherit_the_save_as_confirmation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("saved.mp4");
        let source = root.path().join("take.mp4");
        fs::write(&source, b"recording")?;
        let copy = |target| publish_copy(&source, Path::new("saved"), target, &Progress::default());
        let new_file = Target::chosen(path.clone())?;
        fs::write(&path, b"someone else")?;
        assert!(copy(new_file).is_err());
        assert_eq!(fs::read(&path)?, b"someone else");
        let replace = Target::chosen(path.clone())?;
        fs::write(&path, b"external edit after the prompt")?;
        assert!(copy(replace).is_err());
        assert_eq!(fs::read(&path)?, b"external edit after the prompt");
        let removed = Target::chosen(path.clone())?;
        fs::remove_file(&path)?;
        assert!(copy(removed).is_err());
        assert!(!path.exists());
        assert!(Target::chosen(root.path().to_owned()).is_err());

        let automatic = unique_path(root.path(), Path::new("saved"), "mp4")?;
        let mut staged = NamedTempFile::new_in(root.path())?;
        staged.write_all(b"ready to publish")?;
        fs::write(&automatic, b"claimed after staging")?;
        assert!(publish(staged, &automatic, None).is_err());
        assert_eq!(fs::read(&automatic)?, b"claimed after staging");
        assert_eq!(fs::read_dir(root.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn quit_drains_the_running_export_and_finishes_its_folder_copy() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let mut prefs = Prefs::default();
        prefs.set("recordingSaveDirectory", folder.path());
        let mut host = Host::create(
            crate::preferences::Paths::isolated(folder.path()),
            prefs,
            true,
        )?;
        let plan = Delivery {
            destination: Destination::Save,
            relative: "result".into(),
            gif: None,
        };
        let path = folder.path().join("source.mp4");
        fs::write(&path, b"original recording")?;
        let mut converting = Processing::new(&plan, path.clone(), Operation::Gif);
        let scratch = tempfile::tempdir_in(folder.path())?;
        let scratch_path = scratch.path().to_owned();
        let (release, barrier) = crossbeam_channel::bounded(1);
        converting.run(move |source, progress| {
            barrier.recv_timeout(Duration::from_secs(5))?;
            ensure!(progress.report(0.7), "Export was cancelled by Quit");
            let converted = RecordingFile::gif(source, scratch)?;
            fs::write(&converted.path, b"GIF89a...")?;
            Ok(converted)
        });
        let ctx = egui::Context::default();
        host.quit();
        let mut flow = Flow::Keep;
        let _ = ctx.run(Default::default(), |ctx| {
            flow = converting.show(ctx, &mut host).unwrap()
        });
        assert!(converting.needs_shutdown_wait() && !converting.progress.cancelled());
        release.send(())?;
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while flow != Flow::Close || !host.has(Role::Progress) {
            ensure!(std::time::Instant::now() < end, "No final save was started");
            if flow != Flow::Close {
                let _ = ctx.run(Default::default(), |ctx| {
                    flow = converting.show(ctx, &mut host).unwrap()
                });
            }
            host.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        let copy = folder.path().join("result.gif");
        while !copy.is_file() {
            ensure!(std::time::Instant::now() < end, "Final copy did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(fs::read(copy)?, b"GIF89a...");
        assert_eq!(fs::read(path)?, b"original recording");
        drop(host);
        while scratch_path.exists() {
            ensure!(
                std::time::Instant::now() < end,
                "GIF scratch outlived the final copy"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    #[test]
    fn review_controls_allow_independent_levels_and_keep_separate() {
        use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
        let plan = Delivery {
            destination: Destination::Editor,
            relative: "take".into(),
            gif: None,
        };
        let mut review = Processing::new(&plan, "take.mp4".into(), Operation::Mix);
        let ctx = egui::Context::default();
        crate::style::apply(&ctx);
        ctx.set_pixels_per_point(2.);
        let mut raster = crate::host::raster::Raster::default();
        let mut frame = |events| {
            let output = ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(380., 160.))),
                    ..Default::default()
                },
                |ctx| review.panel(ctx),
            );
            raster
                .frame(&ctx, output, [760, 320], true)
                .unwrap()
                .unwrap()
        };
        frame(vec![]);
        let image = frame(vec![]);
        if let Some(dir) = std::env::var_os("WINSHOT_RECORDING_SNAPSHOTS") {
            image
                .save(std::path::Path::new(&dir).join("audio-review.png"))
                .unwrap();
        }
        for pos in [pos2(180., 49.), pos2(180., 130.)] {
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }
        assert!(review.volumes[0] < 0.5 && review.volumes[0] > 0.1);
        assert_eq!(review.volumes[1], 1.);
        assert!(review.progress.cancelled());
        assert!(review.task.is_none());
    }

    #[test]
    fn missing_or_stale_output_settings_prompt_instead_of_saving_to_pictures() {
        let base = tempfile::tempdir().unwrap();
        let general = base.path().join("common");
        let recording = base.path().join("takes");
        let mut prefs = Prefs::default();
        assert_eq!(save_folder(&prefs), None);
        prefs.set("recordingSaveDirectory", &recording);
        prefs.set("saveDirectory", &general);
        assert_eq!(save_folder(&prefs), None);
        fs::create_dir(&general).unwrap();
        assert_eq!(save_folder(&prefs).as_ref(), Some(&general));
        fs::create_dir(&recording).unwrap();
        assert_eq!(save_folder(&prefs).as_ref(), Some(&recording));
        assert!(!general.join("Recordings").exists());
    }

    #[test]
    fn copies_do_not_consume_a_take_and_only_explicit_save_replaces_a_prior_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("take.mp4");
        let name = Path::new("collection/session.1");
        let before = vec![35; 750_000];
        fs::write(&source, &before).unwrap();
        let auto = || Target::Automatic(root.to_path_buf());
        let first = publish_copy(&source, name, auto(), &Progress::default()).unwrap();
        assert_eq!(first, root.join("collection/session.1.mp4"));
        fs::write(&first, b"old").unwrap();
        let second = publish_copy(&source, name, auto(), &Progress::default()).unwrap();
        assert_eq!(second, root.join("collection/session.1 (2).mp4"));
        assert_eq!(fs::read(&first).unwrap(), b"old");
        assert_eq!(fs::read(&second).unwrap(), before);
        let chosen = || Target::chosen(first.clone()).unwrap();
        let cancelled = Progress::default();
        cancelled.cancel();
        assert!(publish_copy(&source, name, chosen(), &cancelled).is_err());
        assert!(
            publish_copy(
                &root.join("missing.mp4"),
                name,
                chosen(),
                &Progress::default()
            )
            .is_err()
        );
        assert!(
            publish_copy(
                &source,
                name,
                Target::chosen(source.clone()).unwrap(),
                &Progress::default()
            )
            .is_err()
        );
        assert_eq!(fs::read(&first).unwrap(), b"old");
        let completed = Progress::default();
        assert_eq!(
            publish_copy(&source, name, chosen(), &completed).unwrap(),
            first
        );
        completed.cancel();
        assert!(!completed.cancelled());
        assert_eq!(fs::read(&first).unwrap(), before);
        assert_eq!(fs::read(&source).unwrap(), before);
        assert_eq!(fs::read_dir(first.parent().unwrap()).unwrap().count(), 2);
    }

    #[test]
    fn cancellation_wins_until_the_final_publication_boundary() {
        let state = Progress::default();
        assert!(state.report(0.75));
        state.cancel();
        assert!(!state.report(1.));
        assert!(state.cancelled());
        let committed = Progress::default();
        assert!(committed.report(1.));
        committed.cancel();
        assert!(!committed.cancelled());
    }

    #[test]
    fn dual_track_review_keeps_both_original_streams_and_editable_sidecars() {
        let Some(ffmpeg) = std::env::var_os("WINSHOT_FFMPEG_DIR") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let session = dir
            .path()
            .join(format!("{:?}", windows::core::GUID::new().unwrap()));
        fs::create_dir(&session).unwrap();
        fs::write(
            session.join("session.json"),
            br#"{"version":1,"filename":"Recording.mp4"}"#,
        )
        .unwrap();
        let source = session.join("Recording.mp4");
        let produced = std::process::Command::new(Path::new(&ffmpeg).join("ffmpeg.exe"))
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=320x180:d=0.8",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=0.8",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "1:a",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
                "-threads",
                "1",
            ])
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            produced.status.success(),
            "{}",
            String::from_utf8_lossy(&produced.stderr)
        );
        let sidecar =
            br#"{"cursor":[{"ms":0,"x":40,"y":45}],"keys":[],"camera":"Recording.camera.mp4"}"#;
        fs::write(Sidecar::path_for(&source), sidecar).unwrap();
        fs::write(session.join("Recording.camera.mp4"), []).unwrap();
        let dest = mixed_recording(&source, [0.4, 0.8], &Progress::default()).unwrap();
        assert_eq!(
            winshot_recording::video_info(&source).unwrap().audio_tracks,
            2
        );
        assert_eq!(
            winshot_recording::video_info(&dest).unwrap().audio_tracks,
            1
        );
        let link: serde_json::Value =
            serde_json::from_slice(&fs::read(dest.with_extension("mix.json")).unwrap()).unwrap();
        assert_eq!(link["source"], "Recording.mp4");
        let track = winshot_studio::Telemetry::load(&dest, 320., 180.);
        assert!(track.has_pointer());
        assert_eq!(
            track.camera.unwrap().path,
            session.join("Recording.camera.mp4")
        );
        assert_eq!(fs::read(Sidecar::path_for(&source)).unwrap(), sidecar);
        assert_ne!(source, dest);
    }
}
