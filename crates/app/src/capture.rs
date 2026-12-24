//! A desktop is frozen once. Selection, re-selection and annotations share that
//! frame, so a copy or export can never capture Winshot's own handles.
use crate::{
    action::Action,
    document::{Document, Edit, buttons},
    host::{
        Flow, Host, Layout, Role, View,
        device::{Gpu, Texture},
    },
    media::{RecordAction, RecordPanel},
    operations::Task,
    output::{Output, Source},
    platform::{
        self,
        desktop::{self, Monitor, Region, SnapWindow},
    },
    preferences::Prefs,
    selection::{Adjustment, Change, Mode, Selection, Surface},
    style::{self, Tiles},
};
use anyhow::{Context, Result, ensure};
use egui::{self, Key, Rect, vec2};
use image::RgbaImage;
use std::{
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;
use winshot_imaging::BoundarySnapIndex;
use winshot_resources::tr;

mod countdown;
pub(crate) use countdown::{countdown_layout, countdown_ui};

mod hint;
mod layout;
pub(crate) mod zoom;

pub enum Goal {
    Capture(Action),
    Translate(String),
    Layer(crossbeam_channel::Sender<RgbaImage>),
}
struct Start {
    goal: Goal,
    auto_record: bool,
    previous: HWND,
    source: Source,
    requested_at: Option<Instant>,
}
impl Host {
    pub fn capture(&mut self, goal: Goal) -> Result<()> {
        let requested_at = Instant::now();
        if self.capture_busy() {
            return Ok(());
        }
        ensure!(
            !self.isolated,
            "Live captures are disabled in isolated mode"
        );
        if let Some(timing) = &self.device_timing {
            timing.set_busy(true);
        }
        let layer = matches!(goal, Goal::Layer(_));
        if !layer {
            crate::document::appearance::reset_for_capture(&mut self.prefs);
        }
        let seconds = if layer { 0 } else { self.prefs.delay() };
        let previous = if layer {
            self.current_hwnd
        } else {
            self.foreground()
        };
        let start = Start {
            auto_record: seconds > 0 && matches!(goal, Goal::Capture(Action::RecordScreen)),
            goal,
            previous,
            source: Source::foreground(previous),
            requested_at: Some(requested_at),
        };
        self.stash_capture_windows(previous, layer);
        if seconds > 0 {
            self.open(Countdown {
                start: Some(start),
                until: Instant::now() + Duration::from_secs(seconds.into()),
            });
        } else if let Err(e) = self.freeze(start) {
            self.restore_capture_windows();
            return Err(e);
        }
        Ok(())
    }
    fn freeze(&mut self, start: Start) -> Result<()> {
        platform::desktop_sync();
        let desktop = desktop::desktop();
        let screen = desktop::monitor(desktop::cursor()).bounds;
        let windows = desktop::windows(self.prefs.flag("browserElementSnapEnabled", true));
        // The window can be set up while the screens are copied. It is hidden
        // until its first frame, so the copy can't contain it.
        let cursor = self.prefs.flag("captureCursor", false);
        let mut overlay = Overlay::new(
            start,
            desktop,
            screen,
            windows,
            RgbaImage::default(),
            &self.prefs,
        );
        let gpu = self.gpu.clone();
        overlay.copying = Some(Task::start(move || {
            // Both take a while, and neither needs the other until the first screen is read.
            let (gpu, sent) = (&LazyLock::new(move || gpu.gpu()), &Mutex::new(vec![]));
            let image = std::thread::scope(|scope| {
                scope.spawn(|| LazyLock::force(gpu));
                desktop::capture_parts(desktop, cursor, &|part, pixels| {
                    if let Some(gpu) = &**gpu
                        && let Ok(texture) = gpu.upload(part.w, part.h, pixels)
                    {
                        sent.lock().unwrap().push((part.local(desktop), texture));
                    }
                })
            })?;
            let sent = std::mem::take(&mut *sent.lock().unwrap());
            Ok((image, (**gpu).clone().map(|gpu| (gpu, sent))))
        }));
        self.open(overlay);
        Ok(())
    }
}

struct Countdown {
    start: Option<Start>,
    until: Instant,
}
impl View for Countdown {
    fn layout(&self) -> Layout {
        let m = desktop::monitor(desktop::cursor());
        countdown_layout(m.bounds, m.scale, false)
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if countdown_ui(ctx, self.until) {
            if let Some(start) = self.start.take() {
                platform::hide(host.current_hwnd);
                platform::focus(start.previous);
            }
            return Ok(Flow::Close);
        }
        if Instant::now() >= self.until {
            platform::hide(host.current_hwnd);
            if let Some(start) = self.start.take() {
                platform::focus(start.previous);
                if let Err(e) = host.freeze(start) {
                    host.show_error(e);
                }
            }
            return Ok(Flow::Close);
        }
        Ok(Flow::Keep)
    }
}

/// The picture, and the same picture in GPU memory.
type Copied = (RgbaImage, Option<(Gpu, Vec<(Region, Texture)>)>);

pub struct Overlay {
    start: Start,
    desktop: Region,
    windows: Vec<SnapWindow>,
    copying: Option<Task<Copied>>,
    image: Arc<RgbaImage>,
    background: Option<Tiles>,
    selection: Selection,
    doc: Option<Document>,
    selected: Option<Region>,
    edges: Option<BoundarySnapIndex>,
    index: Option<Task<Option<BoundarySnapIndex>>>,
    adjust_after_index: Option<Region>,
    snapped_frame: Option<Task<RgbaImage>>,
    requested_frame: bool,
    recording: Option<RecordPanel>,
    record_move_remainder: egui::Vec2,
    initial: bool,
    copy_clicks: CopyClicks,
    zoom: zoom::Zoom,
    theme: winshot_canvas::Theme,
}
/// egui counts rapid clicks across an entire widget. On a desktop-sized
/// canvas, two different numbered markers must not confirm the capture.
#[derive(Default)]
struct CopyClicks {
    pressed: Option<u64>,
    first: Option<Click>,
}
struct Click {
    point: egui::Pos2,
    time: f64,
    before: u64,
    after: u64,
    tool: winshot_canvas::Tool,
}
impl CopyClicks {
    fn release(
        &mut self,
        canvas: &mut winshot_canvas::Canvas,
        point: Option<egui::Pos2>,
        time: f64,
    ) -> bool {
        let previous = self.first.take();
        let (Some(before), Some(point)) = (self.pressed.take(), point) else {
            return false;
        };
        if canvas.is_editing_text() {
            return false;
        }
        let click = Click {
            point,
            time,
            before,
            after: canvas.revision(),
            tool: canvas.tool(),
        };
        if let Some(first) = previous
            && first.tool == click.tool
            && first.after == before
            && (0.0..=0.5).contains(&(time - first.time))
            && first.point.distance(point) <= 4.0
        {
            // A tap with a stamp or number tool may have added a mark. Undo
            // only the two clicks belonging to this gesture.
            for _ in 0..2 {
                if canvas.revision() == first.before {
                    break;
                }
                canvas.undo();
            }
            return true;
        }
        self.first = Some(click);
        false
    }
}
fn stored_rect(prefs: &Prefs, key: &str) -> Option<[f64; 4]> {
    // Earlier releases stored WPF Rect.ToString() values. A later
    // release switched to a four-element JSON array.
    let values = prefs.get::<[f64; 4]>(key).or_else(|| {
        prefs
            .text(key, "")
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|s| !s.is_empty())
            .take(5)
            .map(|s| s.parse::<f64>().ok())
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()
    })?;
    (values.iter().all(|n| n.is_finite()) && values[2] >= 0. && values[3] >= 0.).then_some(values)
}
fn last_selection(prefs: &Prefs, bounds: Region) -> Option<Region> {
    let [x, y, w, h] = stored_rect(prefs, "lastSelectionRect")?;
    let rect = Region::new(
        x.round() as i32,
        y.round() as i32,
        w.round() as u32,
        h.round() as u32,
    );
    if let Some([sx, sy, sw, sh]) = stored_rect(prefs, "lastSelectionScreenFrame") {
        let prior = Region::new(
            sx.round() as i32,
            sy.round() as i32,
            sw.round() as u32,
            sh.round() as u32,
        );
        if prior != desktop::monitor(prior.center()).bounds {
            return None;
        }
    }
    rect.clip(bounds)
        .filter(|r| r.w >= 2 && r.h >= 2)
        .map(|r| r.local(bounds))
}
fn bounded(pos: egui::Pos2, size: egui::Vec2, screen: Rect) -> egui::Pos2 {
    pos.max(screen.min).min((screen.max - size).max(screen.min))
}

fn display_point(desktop: Region, selection: Option<Region>, pointer: (i32, i32)) -> (i32, i32) {
    selection.map_or(pointer, |r| r.global(desktop).center())
}
impl Overlay {
    fn new(
        start: Start,
        desktop: Region,
        screen: Region,
        windows: Vec<SnapWindow>,
        image: RgbaImage,
        prefs: &Prefs,
    ) -> Self {
        let mut selection = Selection::new(
            match prefs.int("captureSnapMode", -1) {
                value @ 0..=2 => value,
                _ if !prefs.flag("windowSnapEnabled", true) => 2,
                _ => 0,
            },
            prefs.flag("startCapturesInMoveMode", false),
        );
        selection.load_presets(prefs);
        selection.rect = match &start.goal {
            Goal::Capture(Action::Screen | Action::RecordScreen) => {
                screen.clip(desktop).map(|r| r.local(desktop))
            }
            Goal::Capture(Action::Last) => last_selection(prefs, desktop),
            _ => None,
        };
        let mut overlay = Self {
            start,
            desktop,
            windows,
            copying: None,
            image: Default::default(),
            background: None,
            selection,
            doc: None,
            selected: None,
            edges: None,
            index: None,
            adjust_after_index: None,
            snapped_frame: None,
            requested_frame: false,
            recording: None,
            record_move_remainder: egui::Vec2::ZERO,
            initial: true,
            copy_clicks: Default::default(),
            zoom: Default::default(),
            theme: crate::settings::theme(prefs),
        };
        if image.width() > 0 {
            overlay.set_image(image, prefs);
        }
        overlay
    }
    fn set_image(&mut self, image: RgbaImage, prefs: &Prefs) {
        self.image = Arc::new(image);
        self.index = prefs.flag("boundarySnapEnabled", true).then(|| {
            let copy = self.image.clone();
            Task::start(move || Ok(BoundarySnapIndex::new(&copy)))
        });
    }
    pub fn fixture(image: RgbaImage, selection: Option<Region>, prefs: &Prefs) -> Self {
        let desktop = Region::new(0, 0, image.width(), image.height());
        let mut result = Self::new(
            Start {
                goal: Goal::Capture(Action::Area),
                auto_record: false,
                previous: std::ptr::null_mut(),
                source: Source::default(),
                requested_at: None,
            },
            desktop,
            desktop,
            vec![],
            image,
            prefs,
        );
        result.selection.rect = selection;
        result
    }
    pub(crate) fn fixture_recording(&mut self) {
        self.start.goal = Goal::Capture(Action::Record);
    }
    #[cfg(test)]
    pub(crate) fn fixture_document(&mut self, host: &mut Host) -> Result<&mut Document> {
        if self.initial {
            self.initial = false;
            self.select(host)?;
        }
        self.doc.as_mut().context("Missing test document")
    }
    pub(crate) fn fixture_result(&mut self) -> Result<winshot_storage::Project> {
        self.doc
            .as_mut()
            .context("The test drag did not select an area")?
            .project()
    }
    fn remember(&self, host: &mut Host) {
        if let Some(r) = self.selection.rect {
            let a = r.global(self.desktop);
            host.prefs
                .set("lastSelectionRect", [a.x, a.y, a.w as i32, a.h as i32]);
            let m = desktop::monitor(a.center()).bounds;
            host.prefs.set(
                "lastSelectionScreenFrame",
                [m.x, m.y, m.w as i32, m.h as i32],
            );
        }
        if let Some(doc) = &self.doc {
            doc.remember(host);
        }
    }
    fn restore(&self, host: &mut Host) {
        if !host.isolated {
            platform::hide(host.current_hwnd);
            if matches!(self.start.goal, Goal::Layer(_)) {
                host.restore_capture_windows();
            }
            platform::focus(self.start.previous);
        }
    }
    fn select(&mut self, host: &mut Host) -> Result<Option<Edit>> {
        self.adjust_after_index = None;
        self.copy_clicks = Default::default();
        let Some(rect) = self.selection.rect else {
            self.doc = None;
            self.selected = None;
            self.recording = None;
            self.snapped_frame = None;
            self.requested_frame = false;
            return Ok(None);
        };
        let window = self.selection.snapped_window;
        if self.selected == Some(rect)
            && self
                .doc
                .as_ref()
                .is_some_and(|doc| doc.is_window == window.is_some())
        {
            return Ok(None);
        }
        self.zoom = Default::default();
        self.snapped_frame = None;
        self.requested_frame = false;
        let raw = rect.crop(&self.image)?;
        if let Goal::Layer(ref tx) = self.start.goal {
            let _ = tx.send(raw);
            return Ok(Some(Edit::Close));
        }
        let area = rect.global(self.desktop);
        let monitor = Self::monitor(self.desktop, area.center(), host.isolated);
        let snap = window.map(|w| desktop::app_name(w.process_id));
        let source = self
            .start
            .source
            .for_selection(area, monitor.bounds, monitor.scale, snap);
        if let (Some(doc), Some(old)) = (&mut self.doc, self.selected) {
            doc.source = source;
            // Annotations belong to the frozen desktop, even when the
            // selection changes position without changing its dimensions.
            doc.reselect(raw, old.x - rect.x, old.y - rect.y);
            doc.is_window = window.is_some();
            if let Some(frame) = &mut doc.effects.beautify {
                frame.is_window_snap = doc.is_window;
            }
            self.selected = Some(rect);
            return Ok(None);
        }
        let mut doc = Document::capture(raw, monitor.scale, source, &host.prefs)?;
        doc.is_window = window.is_some();
        if let Some(frame) = &mut doc.effects.beautify {
            frame.is_window_snap = doc.is_window;
        }
        self.selected = Some(rect);
        self.doc = Some(doc);
        Ok(match &self.start.goal {
            Goal::Capture(Action::Quick) => Some(Edit::Output(Output::Confirm)),
            Goal::Capture(Action::Ocr) => Some(Edit::Ocr),
            Goal::Capture(Action::Scroll) => Some(Edit::Scroll),
            Goal::Capture(a) if a.is_record() => Some(Edit::Record),
            Goal::Translate(_) => Some(Edit::Translate),
            _ if self.selection.allow_detach
                && host.prefs.flag("openEditorAfterSelection", false) =>
            {
                Some(Edit::Detach)
            }
            _ => None,
        })
    }
    fn monitor(desktop: Region, point: (i32, i32), isolated: bool) -> Monitor {
        if isolated {
            Monitor {
                bounds: desktop,
                work: desktop,
                scale: 1.,
            }
        } else {
            desktop::monitor(point)
        }
    }

    fn adjust_selection(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<()> {
        let Some(rect) = self.selected else {
            return Ok(());
        };
        if let Some(edges) = self.edges.as_ref() {
            let bounds = Region::new(0, 0, self.desktop.w, self.desktop.h);
            let message = match self.selection.auto_adjust(edges, bounds) {
                Some(Adjustment::Adjusted) => {
                    self.select(host)?;
                    "Selection adjusted"
                }
                Some(Adjustment::Aligned) => "Selection is already aligned",
                Some(Adjustment::NoEdges) => "No nearby edges found",
                None => return Ok(()),
            };
            self.set_status(ctx, message, false);
        } else {
            if self.adjust_after_index != Some(rect) {
                self.set_status(ctx, "Detecting nearby edges…", false);
            }
            self.adjust_after_index = Some(rect);
            if self.index.is_none() {
                let image = self.image.clone();
                self.index = Some(Task::start(move || Ok(BoundarySnapIndex::new(&image))));
            }
        }
        Ok(())
    }
    fn perform(&mut self, action: Edit, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if action == Edit::Close {
            self.restore(host);
            return Ok(Flow::Close);
        }
        let rect = self
            .selection
            .rect
            .context("Select a region first")?
            .global(self.desktop);
        let doc = self.doc.as_mut().context("The capture is empty")?;
        match action {
            Edit::Output(out) => {
                let hide = !host.isolated && !matches!(out, Output::Pin | Output::Upload);
                let hwnd = host.current_hwnd;
                if hide {
                    platform::set_capture_visibility(hwnd, false);
                }
                let result = doc.project().and_then(|project| {
                    host.output(&project, &doc.source, out, Some(rect))
                        .map(|done| done.then_some(project))
                });
                if let Ok(Some(project)) = result {
                    self.remember(host);
                    self.restore(host);
                    // Save As finishes with no automatic thumbnail, history entry
                    // or detached editor. The user already chose a destination.
                    if !host.asks_for_path(out) {
                        host.remember(project, out);
                    }
                    return Ok(Flow::Close);
                }
                if hide {
                    platform::set_capture_visibility(hwnd, true);
                    platform::focus(hwnd);
                }
                result?;
            }
            Edit::Translate | Edit::Retranslate => {
                let target = match &self.start.goal {
                    Goal::Translate(language) => language.clone(),
                    _ => host.prefs.string("translateTargetLang", "en"),
                };
                if matches!(self.start.goal, Goal::Translate(_)) {
                    self.start.goal = Goal::Capture(Action::Area);
                }
                doc.translate(host, target, action == Edit::Retranslate)?;
            }
            Edit::Ocr => {
                doc.recognize(&host.prefs);
                if matches!(self.start.goal, Goal::Capture(Action::Ocr)) {
                    self.start.goal = Goal::Capture(Action::Area);
                }
            }
            Edit::Adjust => self.adjust_selection(ctx, host)?,
            Edit::Detach => {
                self.remember(host);
                host.edit_document(self.doc.take().unwrap());
                return Ok(Flow::Close);
            }
            Edit::Scroll => {
                self.remember(host);
                self.restore(host);
                platform::desktop_sync();
                host.start_scroll(rect);
                return Ok(Flow::Close);
            }
            Edit::Record => {
                self.recording = Some(RecordPanel::new(
                    matches!(self.start.goal, Goal::Capture(Action::Gif)),
                    &host.prefs,
                    !host.isolated,
                ))
            }
            Edit::Project | Edit::ProjectAs => {
                if host.save_project(&doc.project()?, None)?.is_some() {
                    self.remember(host);
                    self.restore(host);
                    return Ok(Flow::Close);
                }
            }
            Edit::Paste => doc.paste()?,
            Edit::Share => {
                doc.share(host, true)?;
            }
            _ => {}
        }
        Ok(Flow::Keep)
    }
    fn set_snap_preference(&self, prefs: &mut Prefs) {
        prefs.set("windowSnapEnabled", self.selection.mode != Mode::Off);
        prefs.set(
            "captureSnapMode",
            match self.selection.mode {
                Mode::Window => 0,
                Mode::Element => 1,
                Mode::Off => 2,
            },
        );
    }
    fn controls(
        &mut self,
        ctx: &egui::Context,
        area: Rect,
        screen: Rect,
        monitor: Region,
        host: &mut Host,
    ) -> Result<Option<Edit>> {
        let bounds = monitor.local(self.desktop);
        let mut action = None;
        let mut resized = false;
        let hidden = host.prefs.flag("hideBottomToolbar", false);
        let size = self
            .doc
            .as_mut()
            .map(|doc| {
                doc.canvas.set_selection_move_mode(self.selection.moving);
                doc.canvas.toolbar_size()
            })
            .unwrap_or_default();
        let anchor = self.doc.as_ref().map_or(area, |doc| doc.frame_rect(area));
        let layout = layout::Controls::layout(
            area,
            anchor,
            screen,
            if hidden { egui::Vec2::ZERO } else { size },
            buttons::size(true, &host.prefs),
        );
        let pos = layout.resolution;
        egui::Area::new(egui::Id::new(("resolution", ctx.viewport_id())))
            .movable(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let theme = self
                    .doc
                    .as_ref()
                    .map(|d| d.canvas.config.theme)
                    .unwrap_or(winshot_canvas::Theme::DARK);
                ui.visuals_mut().override_text_color = Some(theme.icon.into());
                egui::Frame::new()
                    .fill(theme.background.into())
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(6, 2))
                    .show(ui, |ui| {
                        ui.set_width(166.);
                        ui.spacing_mut().interact_size = vec2(56., 22.);
                        ui.spacing_mut().button_padding = vec2(3., 1.);
                        ui.style_mut()
                            .text_styles
                            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.));
                        ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
                        resized = self.selection.resolution(ui, bounds);
                    });
            });
        self.selection.save_presets(&mut host.prefs);
        if resized {
            action = self.select(host)?;
        }
        if std::mem::take(&mut self.selection.adjust_requested) {
            action = Some(Edit::Adjust);
        }
        let Some(doc) = self.doc.as_mut() else {
            return Ok(action);
        };
        let pos = layout.tools;
        doc.canvas.config.options_above = false;
        if !hidden {
            egui::Area::new(egui::Id::new(("tools", ctx.viewport_id())))
                .movable(false)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    ui.set_max_width(screen.width());
                    if size.x > screen.width() {
                        egui::ScrollArea::horizontal()
                            .max_width(screen.width())
                            .show(ui, |ui| {
                                doc.toolbar(ui, &host.prefs);
                            });
                    } else {
                        doc.toolbar(ui, &host.prefs);
                    }
                });
            self.selection.moving = doc.canvas.selection_move_mode();
        }
        if let Some(cmd) = doc.outputs(ctx, layout.output, true, self.selection.moving, host) {
            action = Some(cmd);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape))
            && let Some(close) = doc.keys(ctx, true, &host.prefs)
        {
            return Ok(Some(close));
        }
        if self.selection.dragging() {
            return Ok(None);
        }
        if let Some(result) = doc.update(ctx, host, true)? {
            use crate::document::Completion;
            match result {
                Completion::Background(project) => {
                    let rect = self
                        .selection
                        .rect
                        .context("Select a region first")?
                        .global(self.desktop);
                    if !host.output(&project, &doc.source, Output::Confirm, Some(rect))? {
                        return Ok(None);
                    }
                    host.remember(project, Output::Confirm);
                }
                Completion::Ocr(preview) => {
                    host.capture_sound();
                    host.deliver_ocr(*preview, None);
                }
            }
            self.remember(host);
            return Ok(Some(Edit::Close));
        }
        Ok(action.or_else(|| doc.keys(ctx, true, &host.prefs)))
    }
}

impl View for Overlay {
    fn first_presented(&mut self) {
        if let Some(started) = self.start.requested_at.take() {
            let elapsed = started.elapsed().as_secs_f64() * 1000.;
            std::thread::spawn(move || {
                log::info!(target: "winshot_diagnostics", "Capture to first overlay: {elapsed:.2} ms");
            });
        }
    }
    fn preferences_changed(&mut self, prefs: &Prefs) {
        self.theme = crate::settings::theme(prefs);
        if let Some(doc) = self.doc.as_mut() {
            crate::settings::refresh_canvas_controls(&mut doc.canvas, prefs);
        }
    }
    fn layout(&self) -> Layout {
        Layout::float(
            Role::Overlay,
            format!("Winshot · {}", tr("Capture")),
            self.desktop,
            true,
        )
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if let Some(copying) = self.copying.take() {
            match copying.wait() {
                Ok((image, sent)) => {
                    let bounds = Region::new(0, 0, image.width(), image.height());
                    self.background =
                        sent.and_then(|(gpu, sent)| Tiles::shown(&gpu, &host.gpu, sent, bounds));
                    self.set_image(image, &host.prefs);
                }
                Err(error) => {
                    host.show_error(error);
                    return self.perform(Edit::Close, ctx, host);
                }
            }
        }
        let desktop = self.desktop;
        let isolated = host.isolated;
        let pointer = if isolated {
            desktop.center()
        } else {
            desktop::cursor()
        };
        self.show_desktop(ctx, host, pointer, |p| Self::monitor(desktop, p, isolated))
    }
}

impl Overlay {
    fn show_desktop(
        &mut self,
        ctx: &egui::Context,
        host: &mut Host,
        pointer: (i32, i32),
        monitor_at: impl Fn((i32, i32)) -> Monitor,
    ) -> Result<Flow> {
        if ctx.input(|i| i.key_pressed(Key::Escape))
            && self.doc.as_ref().is_some_and(Document::recognizing_text)
        {
            return self.perform(Edit::Close, ctx, host);
        }
        if let Some(task) = &self.index
            && let Some(found) = task.poll()
        {
            self.edges = found.ok().flatten();
            self.index = None;
            if let Some(previous) = self.adjust_after_index.take()
                && self.selection.rect == Some(previous)
                && !self.selection.dragging()
            {
                if self.edges.is_some() {
                    self.adjust_selection(ctx, host)?;
                } else {
                    self.set_status(ctx, "Could not analyze selection edges", true);
                }
            }
        }
        if self.index.is_some() {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
        // A snapped window may be partially covered. Only request its own
        // frame when the user chooses Beautify for that exact selection.
        if let (Some(doc), Some(r)) = (&mut self.doc, self.selected) {
            if doc.is_window
                && doc.effects.beautify.is_some()
                && !self.requested_frame
                && !host.isolated
            {
                self.requested_frame = true;
                let area = r.global(self.desktop);
                if let Some(window) = self.selection.snapped_window {
                    self.snapped_frame = Some(Task::start(move || {
                        platform::window_capture::snapped(window, area)
                    }));
                }
            }
            if let Some(task) = &self.snapped_frame {
                if let Some(found) = task.poll() {
                    if let Ok(pixels) = found {
                        doc.set_window_image(pixels);
                    }
                    self.snapped_frame = None;
                } else {
                    ctx.request_repaint_after(Duration::from_millis(25));
                }
            }
        }
        let mut command = None;
        if self.initial {
            self.initial = false;
            command = self.select(host)?;
        }
        if self.selection.rect.is_none()
            && !self.selection.dragging()
            && !ctx.wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input(|i| i.key_pressed(Key::R) && i.modifiers.is_none())
        {
            self.selection.rect = last_selection(&host.prefs, self.desktop);
            command = self.select(host)?;
        }
        let mut mapped = None;
        let mut change = Change::Idle;
        let mut double = false;
        let mut active_screen = ctx.content_rect();
        let snap = host.prefs.flag("boundarySnapEnabled", true);
        let mut monitor = monitor_at(display_point(self.desktop, self.selection.rect, pointer));
        self.selection.pixel_scale = monitor.scale;
        let mut pointer_pixel = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| -> Result<()> {
                let bounds = ui.max_rect();
                let surface = Surface {
                    bounds,
                    desktop: self.desktop,
                    monitor: monitor.bounds,
                    cursor: (!host.isolated).then_some(pointer),
                    windows: &self.windows,
                    edges: if snap { self.edges.as_ref() } else { None },
                    crop: false,
                };
                pointer_pixel = ctx
                    .pointer_interact_pos()
                    .map(|point| surface.pointer_pixel(point));
                self.background
                    .get_or_insert_with(|| Tiles::new(ctx, &self.image))
                    .paint(ui.painter(), bounds);
                let blocked = self
                    .doc
                    .as_ref()
                    .is_some_and(|d| d.canvas.is_editing_text() || d.busy());
                Document::track_copy_guard(
                    ui,
                    bounds,
                    self.recording.is_some() || self.selection.anchored() || blocked,
                );
                let old = self.selection.mode;
                let moving = self.selection.moving;
                let panning = !blocked
                    && !self.selection.dragging()
                    && self.recording.is_none()
                    && self.selected.is_some_and(|r| {
                        self.zoom
                            .navigate(ui, surface.map(r), &mut self.selection.moving)
                    });
                if moving != self.selection.moving
                    && let Some(doc) = &mut self.doc
                {
                    doc.canvas.select(&[]);
                }
                if self.recording.is_some() {
                    self.selection.moving = true;
                }
                let moving = self.selection.moving;
                let painter = ui.painter().clone();
                let mark_control = |point| {
                    !moving
                        && self
                            .selected
                            .zip(self.doc.as_ref())
                            .is_some_and(|(region, doc)| {
                                let area = surface.map(region);
                                let view = self.zoom.view(area).unwrap_or(area);
                                doc.canvas.hits_annotation_control(&painter, view, point)
                            })
                };
                change = self
                    .selection
                    .interact(ui, &surface, blocked || panning, mark_control);
                if old != self.selection.mode {
                    self.set_snap_preference(&mut host.prefs);
                }
                monitor = monitor_at(display_point(self.desktop, self.selection.rect, pointer));
                self.selection.pixel_scale = monitor.scale;
                if let Some(r) = monitor.bounds.clip(self.desktop) {
                    active_screen = surface.map(r.local(self.desktop));
                }
                let mut dim = !host.prefs.flag("disableSelectionOutsideShadow", false);
                if let Some(region) = self.selection.rect {
                    let area = surface.map(region);
                    mapped = Some(area);
                    if change == Change::Idle
                        && self.recording.is_none()
                        && let Some(doc) = &mut self.doc
                    {
                        // Dim before painting a frame. Its padding extends outside
                        // the selection and must retain its original colors.
                        if dim {
                            style::shadow_outside(ui.painter(), bounds, area, 115);
                            dim = false;
                        }
                        // Cover the original desktop if the image contains transparent pixels.
                        ui.painter().rect_filled(area, 0, style::CANVAS);
                        doc.canvas.set_selection_move_mode(self.selection.moving);
                        if ui.input(|i| i.pointer.primary_pressed()) {
                            self.copy_clicks.pressed = (!doc.canvas.is_editing_text()
                                && !doc.busy())
                            .then(|| doc.canvas.revision());
                        }
                        let response = doc.show_view(
                            ui,
                            doc.frame_rect(area),
                            !panning,
                            self.zoom.view(area),
                        )?;
                        self.selection.moving = doc.canvas.selection_move_mode();
                        if !self.selection.moving {
                            doc.canvas
                                .show_external_sampler(ui, &self.image, bounds, area);
                        }
                        self.zoom.badge(ctx, area, doc.canvas.config.theme);
                        if ui.input(|i| i.pointer.primary_released())
                            && host.prefs.flag("doubleClickToCopy", true)
                        {
                            let point = ctx.pointer_interact_pos().filter(|p| {
                                response.clicked_by(egui::PointerButton::Primary)
                                    || (!area.contains(*p)
                                        && ui.rect_contains_pointer(bounds)
                                        && ui.input(|i| i.pointer.primary_clicked())
                                        && !panning)
                            });
                            double = self.copy_clicks.release(
                                &mut doc.canvas,
                                point,
                                ui.input(|i| i.time),
                            );
                        }
                    } else if self.recording.is_none()
                        && let (Some(doc), Some(old)) = (&mut self.doc, self.selected)
                    {
                        if dim {
                            style::shadow_outside(ui.painter(), bounds, area, 115);
                            dim = false;
                        }
                        let original = surface.map(old);
                        doc.canvas.paint_selection_preview(
                            ui,
                            self.zoom.view(original).unwrap_or(original),
                            area,
                        );
                    }
                }
                self.selection.paint(
                    ui,
                    &surface,
                    dim,
                    self.theme.accent.into(),
                    self.doc.as_ref().is_none_or(|d| d.effects.is_identity())
                        || self.selection.dragging(),
                );
                Ok(())
            })
            .inner?;
        ctx.set_pixels_per_point(monitor.scale);
        self.draw_status(ctx, active_screen);
        if change == Change::Committed {
            command = self.select(host)?;
            ctx.request_repaint();
        }
        if let Some(action) = command {
            ctx.request_repaint();
            return self.perform(action, ctx, host);
        }
        if let Some(area) = mapped.filter(|_| !self.selection.drawing()) {
            let screen = active_screen;
            if let Some(rec) = &mut self.recording {
                let region = self.selection.rect.unwrap().global(self.desktop);
                let action = if std::mem::take(&mut self.start.auto_record) && !host.isolated {
                    RecordAction::Start(false)
                } else {
                    rec.show(ctx, host, area, screen, region, self.selection.pixel_scale)
                };
                match action {
                    RecordAction::Start(gif) => {
                        let options = rec.options;
                        let area = match host.check_recording(region) {
                            Ok(area) => area,
                            Err(e) => {
                                host.show_error(e);
                                return Ok(Flow::Keep);
                            }
                        };
                        let preview = rec.take_camera();
                        self.remember(host);
                        self.restore(host);
                        platform::desktop_sync();
                        host.start_recording(
                            area,
                            gif,
                            options,
                            self.doc
                                .as_ref()
                                .map_or(&self.start.source, |doc| &doc.source),
                            preview,
                            self.start.previous,
                        );
                        return Ok(Flow::Close);
                    }
                    RecordAction::Move(delta) => {
                        let limit = if host.isolated {
                            self.desktop
                        } else {
                            desktop::monitor(region.center())
                                .bounds
                                .clip(self.desktop)
                                .unwrap_or(self.desktop)
                        };
                        let scale = vec2(region.w as f32, region.h as f32) / area.size();
                        let distance = self.record_move_remainder + delta * scale;
                        let pixels = distance.round();
                        self.record_move_remainder = distance - pixels;
                        let moved = Region {
                            x: region.x.saturating_add(pixels.x as i32),
                            y: region.y.saturating_add(pixels.y as i32),
                            ..region
                        }
                        .inside(limit);
                        if moved != region {
                            self.selection.snapped_window = None;
                            self.selection.rect = Some(moved.local(self.desktop));
                            self.select(host)?;
                            ctx.request_repaint();
                        }
                    }
                    RecordAction::Cancel => return self.perform(Edit::Close, ctx, host),
                    RecordAction::Wait => {}
                }
            } else {
                let monitor = monitor.bounds.clip(self.desktop).unwrap_or(self.desktop);
                let cmd = self.controls(ctx, area, screen, monitor, host)?;
                if let Some(action) = cmd.or(double.then_some(Edit::Output(Output::Copy))) {
                    ctx.request_repaint();
                    if action == Edit::Move {
                        if let Some(point) = pointer_pixel {
                            self.selection.begin_move(point);
                        }
                    } else {
                        return self.perform(action, ctx, host);
                    }
                }
            }
        } else {
            if change == Change::Idle
                && self.selection.rect.is_none()
                && !host.prefs.flag("hideCaptureInstructions", false)
            {
                self.preselect(ctx, active_screen, monitor.bounds, &mut host.prefs);
            }
            if self.selection.drawing()
                && let Some(area) = mapped
                && area.width() >= 1.
                && area.height() >= 1.
                && !host.prefs.flag("hideCaptureInstructions", false)
            {
                self.selecting_hint(ctx, area, active_screen);
            }
            if !egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(Key::Escape)) {
                return self.perform(Edit::Close, ctx, host);
            }
        }
        Ok(Flow::Keep)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{host::raster::Raster, preferences::Paths};
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Shape, pos2};
    use image::Rgba;
    use winshot_canvas::{Annotation, Color, Tool, pt};

    const DESKTOP: [u32; 2] = [720, 480];
    const SELECTION: Region = Region::new(140, 120, 300, 190);

    fn fixture(selection: Option<Region>) -> Result<(tempfile::TempDir, Host, Overlay)> {
        let folder = tempfile::tempdir()?;
        let mut prefs = Prefs::default();
        prefs.set("appLanguage", "en");
        prefs.set("boundarySnapEnabled", false);
        let host = Host::create(Paths::isolated(folder.path()), prefs, true)?;
        let image = RgbaImage::from_pixel(DESKTOP[0], DESKTOP[1], Rgba([28, 31, 34, 255]));
        let overlay = Overlay::fixture(image, selection, &host.prefs);
        Ok((folder, host, overlay))
    }

    fn frame(
        ctx: &egui::Context,
        host: &mut Host,
        overlay: &mut Overlay,
        events: Vec<Event>,
    ) -> Result<(Flow, egui::FullOutput)> {
        let mut flow = Ok(Flow::Keep);
        let output = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    vec2(DESKTOP[0] as f32, DESKTOP[1] as f32),
                )),
                events,
                ..Default::default()
            },
            |ctx| flow = overlay.show(ctx, host),
        );
        Ok((flow?, output))
    }

    fn click(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn text_at(output: &egui::FullOutput, label: &str) -> Option<Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == label => Some(text.pos),
            _ => None,
        })
    }

    #[test]
    fn move_button_drag_keeps_the_mark_and_toolbar_visible() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(Some(SELECTION))?;
        assert!(!overlay.layout().exclude);
        let canvas = &mut overlay.fixture_document(&mut host)?.canvas;
        canvas.add(Annotation::new(
            Tool::Line,
            pt(65., 85.),
            pt(175., 85.),
            Color::RED,
            5.,
        ));

        let ctx = egui::Context::default();
        let mut raster = Raster::default();
        let mut draw = |host: &mut Host, overlay: &mut Overlay, events| {
            let (_, output) = frame(&ctx, host, overlay, events)?;
            raster
                .frame(&ctx, output, DESKTOP, true)
                .map(Option::unwrap)
        };
        for _ in 0..3 {
            draw(&mut host, &mut overlay, vec![])?;
        }
        let screen = ctx.content_rect();
        let area = Rect::from_min_size(
            pos2(SELECTION.x as f32, SELECTION.y as f32),
            vec2(SELECTION.w as f32, SELECTION.h as f32),
        );
        let controls = layout::Controls::layout(
            area,
            area,
            screen,
            overlay.doc.as_ref().unwrap().canvas.toolbar_size(),
            buttons::size(true, &host.prefs),
        );
        let start = controls.output.min + vec2(20., 54.);
        let end = start + vec2(28., 13.);
        draw(&mut host, &mut overlay, vec![Event::PointerMoved(start)])?;
        draw(&mut host, &mut overlay, vec![click(start, true)])?;
        assert!(overlay.selection.dragging());
        let image = draw(&mut host, &mut overlay, vec![Event::PointerMoved(end)])?;
        let moved = Region::new(SELECTION.x + 28, SELECTION.y + 13, SELECTION.w, SELECTION.h);
        assert_eq!(overlay.selection.rect, Some(moved));
        assert_eq!(overlay.selected, Some(SELECTION));
        assert!(image[(240, 205)][0] > 200 && image[(240, 205)][1] < 90);
        let moved_controls = layout::Controls::layout(
            area.translate(end - start),
            area.translate(end - start),
            screen,
            overlay.doc.as_ref().unwrap().canvas.toolbar_size(),
            buttons::size(true, &host.prefs),
        );
        let toolbar_pixel = moved_controls.output.min + vec2(2., 17.);
        let bg: egui::Color32 = overlay
            .doc
            .as_ref()
            .unwrap()
            .canvas
            .config
            .theme
            .background
            .into();
        assert_eq!(
            image[(toolbar_pixel.x as u32, toolbar_pixel.y as u32)],
            Rgba(bg.to_array())
        );
        draw(&mut host, &mut overlay, vec![click(end, false)])?;
        assert!(!overlay.selection.dragging() && !overlay.selection.moving);
        assert_eq!(overlay.selected, Some(moved));
        let project = overlay.fixture_result()?;
        assert!(
            project
                .image
                .pixels()
                .all(|pixel| *pixel == Rgba([28, 31, 34, 255]))
        );
        assert!(project.composite()[(72, 72)][0] > 200);
        Ok(())
    }

    #[test]
    fn annotation_waypoint_and_delete_win_over_the_top_grip() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(Some(SELECTION))?;
        let canvas = &mut overlay.fixture_document(&mut host)?.canvas;
        let id = canvas.add(Annotation::new(
            Tool::Line,
            pt(60., 0.),
            pt(120., 45.),
            Color::RED,
            3.,
        ));
        canvas.select(&[id]);
        let ctx = egui::Context::default();
        let start = pos2(200., 120.);
        let end = start + vec2(12., 0.);
        for events in [
            vec![],
            vec![Event::PointerMoved(start)],
            vec![click(start, true)],
            vec![Event::PointerMoved(end)],
            vec![click(end, false)],
        ] {
            frame(&ctx, &mut host, &mut overlay, events)?;
        }
        assert_eq!(
            overlay
                .doc
                .as_ref()
                .unwrap()
                .canvas
                .annotations()
                .next()
                .unwrap()
                .start,
            pt(72., 0.)
        );
        let delete = pos2(280., 121.);
        for events in [
            vec![Event::PointerMoved(delete)],
            vec![click(delete, true)],
            vec![click(delete, false)],
        ] {
            frame(&ctx, &mut host, &mut overlay, events)?;
        }
        assert_eq!(overlay.selection.rect, Some(SELECTION));
        assert_eq!(overlay.doc.unwrap().canvas.annotations().count(), 0);
        Ok(())
    }

    #[test]
    fn pressing_the_current_tool_exits_move_mode_and_restores_its_row() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(Some(SELECTION))?;
        let canvas = &mut overlay.fixture_document(&mut host)?.canvas;
        canvas.set_tool(Tool::Arrow);
        canvas.config.tools = vec![Tool::Arrow];
        canvas.config.shortcuts.tools = vec![(Key::A, Tool::Arrow)];
        overlay.selection.moving = true;
        let ctx = egui::Context::default();
        frame(&ctx, &mut host, &mut overlay, vec![])?;
        frame(&ctx, &mut host, &mut overlay, vec![])?;
        let (_, output) = frame(&ctx, &mut host, &mut overlay, vec![])?;
        let canvas = &overlay.doc.as_ref().unwrap().canvas;
        let accent = egui::Color32::from(canvas.config.theme.accent);
        let highlighted_tool = |output: &egui::FullOutput| {
            output.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r)
                if r.fill == accent && r.rect.width() == winshot_canvas::BUTTON_SIZE && r.corner_radius.nw == 6))
        };
        assert_eq!(canvas.toolbar_size().y, winshot_canvas::STRIP_HEIGHT);
        assert!(!highlighted_tool(&output));
        frame(&ctx, &mut host, &mut overlay, vec![key(Key::A, true)])?;
        let (_, output) = frame(&ctx, &mut host, &mut overlay, vec![key(Key::A, false)])?;
        let canvas = &overlay.doc.as_ref().unwrap().canvas;
        assert!(!overlay.selection.moving);
        assert_eq!(canvas.tool(), Tool::Arrow);
        assert!(canvas.toolbar_size().y > winshot_canvas::STRIP_HEIGHT);
        assert!(highlighted_tool(&output));
        Ok(())
    }

    #[test]
    fn only_new_selection_drags_show_instructions() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(None)?;
        let ctx = egui::Context::default();
        let label = tr("Hold Space to move. Release to annotate and edit");
        let start = pos2(140., 120.);
        let end = pos2(440., 310.);
        frame(
            &ctx,
            &mut host,
            &mut overlay,
            vec![Event::PointerMoved(start)],
        )?;
        frame(&ctx, &mut host, &mut overlay, vec![click(start, true)])?;
        let (_, output) = frame(
            &ctx,
            &mut host,
            &mut overlay,
            vec![Event::PointerMoved(end)],
        )?;
        assert!(text_at(&output, &label).is_some());
        frame(&ctx, &mut host, &mut overlay, vec![click(end, false)])?;

        let grip = pos2(440., 220.);
        frame(
            &ctx,
            &mut host,
            &mut overlay,
            vec![Event::PointerMoved(grip)],
        )?;
        frame(&ctx, &mut host, &mut overlay, vec![click(grip, true)])?;
        let (_, output) = frame(
            &ctx,
            &mut host,
            &mut overlay,
            vec![Event::PointerMoved(grip + vec2(18., 0.))],
        )?;
        assert!(overlay.selection.dragging());
        assert!(text_at(&output, &label).is_none());
        Ok(())
    }

    #[test]
    fn escape_closes_the_capture_with_beautify_controls_open() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(Some(SELECTION))?;
        overlay.fixture_document(&mut host)?.frame_options = true;
        let ctx = egui::Context::default();
        frame(&ctx, &mut host, &mut overlay, vec![])?;
        assert!(overlay.doc.as_ref().unwrap().canvas.custom_options_active());
        assert_eq!(
            frame(&ctx, &mut host, &mut overlay, vec![key(Key::Escape, true)])?.0,
            Flow::Close
        );
        Ok(())
    }

    #[test]
    fn adjusting_reports_progress_and_results_at_the_top_of_the_overlay() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(Some(SELECTION))?;
        overlay.fixture_document(&mut host)?;
        let ctx = egui::Context::default();
        let (hold, worker) = crossbeam_channel::bounded::<()>(1);
        overlay.index = Some(Task::start(move || {
            let _ = worker.recv();
            Ok(None)
        }));
        frame(&ctx, &mut host, &mut overlay, vec![key(Key::S, true)])?;
        let (_, output) = frame(&ctx, &mut host, &mut overlay, vec![key(Key::S, false)])?;
        assert!(overlay.adjust_after_index.is_some());
        let pos = text_at(&output, &tr("Detecting nearby edges…")).unwrap();
        assert_eq!(pos.y, 46.);
        assert!((pos.x - DESKTOP[0] as f32 / 2.).abs() < 120.);

        drop(hold);
        overlay.index = None;
        overlay.adjust_after_index = None;
        let card = Region::new(153, 130, 267, 170);
        let image = RgbaImage::from_fn(DESKTOP[0], DESKTOP[1], |x, y| {
            let gray = if card.contains(x as i32, y as i32) {
                240
            } else {
                25
            };
            Rgba([gray, gray, gray, 255])
        });
        overlay.edges = BoundarySnapIndex::new(&image);
        for label in [
            "Selection adjusted",
            "Selection is already aligned",
            "No nearby edges found",
        ] {
            if label == "No nearby edges found" {
                overlay.edges = BoundarySnapIndex::new(&overlay.image);
            }
            frame(&ctx, &mut host, &mut overlay, vec![key(Key::S, true)])?;
            let (_, output) = frame(&ctx, &mut host, &mut overlay, vec![key(Key::S, false)])?;
            assert_eq!(text_at(&output, &tr(label)).unwrap().y, 46.);
            assert_eq!(overlay.selection.rect, Some(card));
        }
        Ok(())
    }

    #[test]
    fn display_follows_region_center_or_pointer_before_selection() -> Result<()> {
        let (_folder, mut host, mut overlay) = fixture(None)?;
        let ctx = egui::Context::default();
        let left = Region::new(0, 0, 360, 480);
        let right = Region::new(360, 0, 360, 480);
        let monitor_at = |(x, _)| {
            let (bounds, scale) = if x < right.x {
                (left, 1.)
            } else {
                (right, 1.5)
            };
            Monitor {
                bounds,
                work: bounds,
                scale,
            }
        };
        let mut frame = |pointer, events| -> Result<f32> {
            let mut flow = Ok(Flow::Keep);
            let size = vec2(DESKTOP[0] as f32, DESKTOP[1] as f32) / ctx.zoom_factor();
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ctx| flow = overlay.show_desktop(ctx, &mut host, pointer, monitor_at),
            );
            assert_eq!(flow?, Flow::Keep);
            Ok(output.pixels_per_point)
        };
        assert_eq!(frame(left.center(), vec![])?, 1.);
        frame(right.center(), vec![])?;
        assert_eq!(frame(right.center(), vec![key(Key::F, true)])?, 1.5);
        assert_eq!(frame(left.center(), vec![key(Key::F, false)])?, 1.5);
        assert_eq!(overlay.selection.rect, Some(right));
        Ok(())
    }

    #[test]
    fn last_selection_accepts_legacy_strings_on_negative_coordinates() {
        let desktop = Region::new(-900, -200, 1800, 1600);
        let mut prefs = Prefs::default();
        prefs.set("lastSelectionRect", "-400, -72, 120, 330");
        assert_eq!(
            last_selection(&prefs, desktop),
            Some(Region::new(500, 128, 120, 330))
        );
        for bad in ["-400,NaN,2,30", "1,2,3,4,5", "Empty", "0 0 -2 9"] {
            prefs.set("lastSelectionRect", bad);
            assert_eq!(last_selection(&prefs, desktop), None);
        }
    }
    #[test]
    fn double_click_is_local_and_does_not_leave_a_number() {
        use winshot_canvas::{Annotation, Canvas, Color, Tool, pt};
        let mut canvas = Canvas::new(RgbaImage::new(320, 200));
        canvas.set_tool(Tool::Number);
        let mut clicks = CopyClicks::default();
        let mut tap = |x: f32, time: f64| {
            let p = pt(f64::from(x), 50.);
            clicks.pressed = Some(canvas.revision());
            canvas.add(Annotation::new(Tool::Number, p, p, Color::RED, 3.));
            clicks.release(&mut canvas, Some(pos2(x, 50.)), time)
        };
        assert!(!tap(12., 0.1));
        assert!(!tap(120., 0.2));
        assert!(!tap(121., 0.85));
        assert!(tap(122., 0.95));
        assert_eq!(canvas.annotations().count(), 2);
    }

    #[test]
    fn recent_selection_release_blocks_only_the_keyboard_copy() -> Result<()> {
        use crate::preferences::Paths;
        use egui::{Context, Event, Modifiers, PointerButton, RawInput};
        let dir = tempfile::tempdir()?;
        let mut prefs = Prefs::default();
        prefs.set("captureSnapMode", 2);
        prefs.set("boundarySnapEnabled", false);
        prefs.set("hideBottomToolbar", true);
        let mut host = Host::create(Paths::isolated(dir.path()), prefs, true)?;
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(900., 620.));
        let control = Modifiers::CTRL | Modifiers::COMMAND;
        let a = pos2(120., 85.);
        let b = pos2(660., 515.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let copy = || Event::Key {
            key: Key::C,
            physical_key: Some(Key::C),
            pressed: true,
            repeat: false,
            modifiers: control,
        };
        for bypass in ["keyboard", "double click", "toolbar"] {
            let ctx = Context::default();
            let mut overlay = Overlay::fixture(RgbaImage::new(900, 620), None, &host.prefs);
            let strip = buttons::size(true, &host.prefs);
            let mut frame = |time, events| {
                let mut result = Ok(Flow::Keep);
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| result = overlay.show(ctx, &mut host),
                );
                result
            };
            assert_eq!(frame(0., vec![])?, Flow::Keep);
            assert_eq!(
                frame(0.1, vec![Event::PointerMoved(a), button(a, true)])?,
                Flow::Keep
            );
            assert_eq!(frame(0.2, vec![Event::PointerMoved(b)])?, Flow::Keep);
            assert_eq!(frame(1., vec![button(b, false)])?, Flow::Keep);
            assert_eq!(frame(1.015, vec![copy()])?, Flow::Keep);
            let result = match bypass {
                "keyboard" => frame(1.25, vec![copy()]),
                "double click" => {
                    let at = Rect::from_min_max(a, b).center();
                    frame(1.5, vec![Event::PointerMoved(at)])?;
                    frame(1.55, vec![button(at, true)])?;
                    frame(1.6, vec![button(at, false)])?;
                    frame(1.65, vec![button(at, true)])?;
                    frame(1.7, vec![button(at, false)])
                }
                _ => {
                    let area = Rect::from_min_max(a, b);
                    let layout =
                        layout::Controls::layout(area, area, screen, egui::Vec2::ZERO, strip);
                    let at = layout.output.min + vec2(20., 20. + 3. * 34.);
                    frame(1.03, vec![Event::PointerMoved(at)])?;
                    frame(1.04, vec![button(at, true)])?;
                    frame(1.06, vec![button(at, false)])
                }
            };
            assert!(
                result.expect_err(bypass).to_string().contains("clipboard"),
                "{bypass}"
            );
        }
        Ok(())
    }
    #[test]
    fn last_area_is_global_clipped_and_rebased() {
        let mut prefs = Prefs::default();
        prefs.set("lastSelectionRect", [-1250, 100, 400, 720]);
        let desktop = Region::new(-1000, -120, 3000, 800);
        assert_eq!(
            last_selection(&prefs, desktop),
            Some(Region::new(0, 220, 150, 580))
        );
        prefs.set("lastSelectionRect", [3400, 0, 100, 100]);
        assert!(last_selection(&prefs, desktop).is_none());
        prefs.set("lastSelectionRect", [50, 60, -1, 0]);
        assert!(last_selection(&prefs, desktop).is_none());
    }
}
