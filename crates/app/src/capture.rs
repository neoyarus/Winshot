//! A desktop is frozen once. Selection, re-selection and annotations share that
//! frame, so a copy or export can never capture Winshot's own handles.
use crate::{
    action::Action,
    document::{Document, Edit},
    host::{Flow, Host, Layout, Role, View},
    media::{RecordAction, RecordPanel},
    operations::Task,
    output::{Output, Source},
    platform::{
        self,
        desktop::{self, Region, SnapWindow},
    },
    preferences::Prefs,
    selection::{Change, Mode, Selection, Surface},
    style::{self, Tiles},
};
use anyhow::{Context, Result, ensure};
use egui::{self, Key, Rect, pos2, vec2};
use image::RgbaImage;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::HWND;
use winshot_imaging::BoundarySnapIndex;
use winshot_resources::{icon_button, tr};

pub enum Goal {
    Capture(Action),
    Translate(String),
    Layer(crossbeam_channel::Sender<RgbaImage>),
}
struct Start {
    goal: Goal,
    previous: HWND,
    source: Source,
}
impl Host {
    pub fn capture(&mut self, goal: Goal) -> Result<()> {
        if self.capture_busy() {
            return Ok(());
        }
        ensure!(
            !self.isolated,
            "Live captures are disabled in isolated mode"
        );
        let start = Start {
            goal,
            previous: self.foreground(),
            source: Source::foreground(),
        };
        self.set_capture_hidden(true);
        let seconds = if matches!(start.goal,Goal::Capture(a) if a.is_record()) {
            0
        } else {
            self.prefs.delay()
        };
        if seconds > 0 {
            self.open(Countdown {
                start: Some(start),
                until: Instant::now() + Duration::from_secs(seconds.into()),
                seconds,
            });
        } else if let Err(e) = self.freeze(start) {
            self.set_capture_hidden(false);
            return Err(e);
        }
        Ok(())
    }
    fn freeze(&mut self, start: Start) -> Result<()> {
        platform::desktop_sync();
        let desktop = desktop::desktop();
        let screen = desktop::monitor(desktop::cursor()).bounds;
        let windows = desktop::windows();
        let image = desktop::capture(desktop, self.prefs.flag("captureCursor", false))?;
        self.open(Overlay::new(
            start,
            desktop,
            screen,
            windows,
            image,
            &self.prefs,
        ));
        Ok(())
    }
}

struct Countdown {
    start: Option<Start>,
    until: Instant,
    seconds: u32,
}
impl View for Countdown {
    fn layout(&self) -> Layout {
        let m = desktop::monitor(desktop::cursor());
        let bounds = m
            .work
            .centered((236. * m.scale) as u32, (68. * m.scale) as u32);
        Layout::float(Role::Countdown, "Winshot", bounds, true).excluded()
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        let left = self.until.saturating_duration_since(Instant::now());
        let mut cancel = ctx.input(|i| i.key_pressed(Key::Escape));
        egui::CentralPanel::default()
            .frame(style::surface().inner_margin(12))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{}", left.as_secs_f32().ceil() as u32))
                            .monospace()
                            .size(24.),
                    );
                    ui.add(
                        egui::ProgressBar::new(1. - left.as_secs_f32() / self.seconds as f32)
                            .desired_width(128.)
                            .desired_height(6.),
                    );
                    cancel |= icon_button(ui, "xmark", "Cancel", false).clicked();
                });
            });
        if cancel {
            return Ok(Flow::Close);
        }
        if left.is_zero() {
            platform::hide(host.current_hwnd);
            if let Some(start) = self.start.take() {
                platform::focus(start.previous);
                if let Err(e) = host.freeze(start) {
                    host.show_error(e);
                }
            }
            return Ok(Flow::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(40));
        Ok(Flow::Keep)
    }
}

pub struct Overlay {
    start: Start,
    desktop: Region,
    windows: Vec<SnapWindow>,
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
    initial: bool,
    copy_clicks: CopyClicks,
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
fn last_selection(prefs: &Prefs, bounds: Region) -> Option<Region> {
    let [x, y, w, h] = prefs.get::<[f64; 4]>("lastSelectionRect")?;
    let rect = Region::new(
        x.round() as i32,
        y.round() as i32,
        w.round() as u32,
        h.round() as u32,
    );
    if let Some([sx, sy, sw, sh]) = prefs.get::<[f64; 4]>("lastSelectionScreenFrame") {
        let prior = Region::new(
            sx.round() as i32,
            sy.round() as i32,
            sw.round() as u32,
            sh.round() as u32,
        );
        if prior != desktop::monitor(rect.center()).bounds {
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
/// Place the tools on the same monitor as the selection. Try the bottom and
/// top edges first, falling back to the inside for a full-screen selection.
fn toolbar_layout(selection: Rect, screen: Rect, size: egui::Vec2) -> (egui::Pos2, bool) {
    let below = selection.bottom() + 12.;
    let above = selection.top() - 12. - size.y;
    let y = if below + size.y <= screen.bottom() {
        below
    } else if above >= screen.top() {
        above
    } else {
        screen.bottom() - size.y
    };
    (
        bounded(pos2(selection.center().x - size.x / 2., y), size, screen),
        y < selection.top(),
    )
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
            prefs.int("captureSnapMode", 0),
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
        let image = Arc::new(image);
        let index = prefs.flag("boundarySnapEnabled", true).then(|| {
            let copy = image.clone();
            Task::start(move || Ok(BoundarySnapIndex::new(&copy)))
        });
        Self {
            start,
            desktop,
            windows,
            image,
            background: None,
            selection,
            doc: None,
            selected: None,
            edges: None,
            index,
            adjust_after_index: None,
            snapped_frame: None,
            requested_frame: false,
            recording: None,
            initial: true,
            copy_clicks: Default::default(),
        }
    }
    pub fn fixture(image: RgbaImage, selection: Option<Region>, prefs: &Prefs) -> Self {
        let desktop = Region::new(0, 0, image.width(), image.height());
        let mut result = Self::new(
            Start {
                goal: Goal::Capture(Action::Area),
                previous: std::ptr::null_mut(),
                source: Source::default(),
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
    fn restore(&self, host: &Host) {
        if !host.isolated {
            platform::hide(host.current_hwnd);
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
        if self.selected == Some(rect) {
            return Ok(None);
        }
        self.snapped_frame = None;
        self.requested_frame = false;
        let raw = rect.crop(&self.image)?;
        if let Goal::Layer(ref tx) = self.start.goal {
            let _ = tx.send(raw);
            return Ok(Some(Edit::Close));
        }
        if let (Some(doc), Some(old)) = (&mut self.doc, self.selected) {
            let moving = old.w == rect.w && old.h == rect.h;
            let (dx, dy) = if moving {
                (0, 0)
            } else {
                (old.x - rect.x, old.y - rect.y)
            };
            doc.reselect(raw, dx, dy);
            doc.is_window = self.selection.snapped_window;
            if let Some(frame) = &mut doc.effects.beautify {
                frame.is_window_snap = doc.is_window;
            }
            self.selected = Some(rect);
            return Ok(None);
        }
        let scale = if host.isolated {
            1.
        } else {
            desktop::monitor(rect.global(self.desktop).center()).scale
        };
        let mut doc = Document::capture(raw, scale, self.start.source.clone(), &host.prefs)?;
        doc.is_window = self.selection.snapped_window;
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
            _ if host.prefs.flag("openEditorAfterSelection", false) => Some(Edit::Detach),
            _ => None,
        })
    }
    fn adjust_selection(&mut self, host: &mut Host) -> Result<()> {
        let Some(rect) = self.selected else {
            return Ok(());
        };
        if let Some(edges) = self.edges.as_ref() {
            let bounds = Region::new(0, 0, self.desktop.w, self.desktop.h);
            if self.selection.auto_adjust(edges, bounds) {
                self.select(host)?;
            } else if !self.selection.adjust_found_edges {
                host.notice(tr("No edges found"), false);
            }
        } else {
            self.adjust_after_index = Some(rect);
            if self.index.is_none() {
                let image = self.image.clone();
                self.index = Some(Task::start(move || Ok(BoundarySnapIndex::new(&image))));
            }
        }
        Ok(())
    }
    fn perform(&mut self, action: Edit, host: &mut Host) -> Result<Flow> {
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
                let project = doc.project()?;
                if host.output(&project, &doc.source, out, Some(rect))? {
                    self.remember(host);
                    self.restore(host);
                    host.remember(project, out, Some(rect));
                    return Ok(Flow::Close);
                }
            }
            Edit::Ocr | Edit::Translate => {
                let target = if action == Edit::Ocr {
                    None
                } else {
                    Some(match &self.start.goal {
                        Goal::Translate(language) => language.clone(),
                        _ => host.prefs.string("translateTargetLang", "en"),
                    })
                };
                let image = doc.project()?.composite().clone();
                self.remember(host);
                self.restore(host);
                host.ocr(image, target);
                return Ok(Flow::Close);
            }
            Edit::Move => self.selection.moving = !self.selection.moving,
            Edit::Adjust => self.adjust_selection(host)?,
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
            Edit::Share => doc.share(host)?,
            _ => {}
        }
        Ok(Flow::Keep)
    }
    fn set_snap_preference(&self, prefs: &mut Prefs) {
        prefs.set(
            "captureSnapMode",
            match self.selection.mode {
                Mode::Window => 0,
                Mode::Element => 1,
                Mode::Off => 2,
            },
        );
    }
    fn preselect(&mut self, ctx: &egui::Context, screen: Rect, prefs: &mut Prefs) -> bool {
        let bounds = Region::new(0, 0, self.desktop.w, self.desktop.h);
        let old = self.selection.mode;
        let mut close = false;
        egui::Area::new(egui::Id::new("capture options"))
            .movable(false)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(screen.center_bottom() - vec2(0., 24.))
            .show(ctx, |ui| {
                style::surface().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        for (mode, icon, label) in [
                            (Mode::Window, "app", "Window"),
                            (Mode::Element, "rectangle.dashed", "UI Element"),
                            (Mode::Off, "scope", "Freeform"),
                        ] {
                            if icon_button(ui, icon, label, self.selection.mode == mode).clicked() {
                                self.selection.mode = mode;
                                self.selection.hover = None;
                            }
                        }
                        ui.separator();
                        self.selection.resolution(ui, bounds);
                        ui.separator();
                        close = icon_button(ui, "xmark", "Cancel", false).clicked();
                    });
                });
            });
        if self.selection.mode != old {
            self.set_snap_preference(prefs);
        }
        self.selection.save_presets(prefs);
        close
    }
    fn controls(
        &mut self,
        ctx: &egui::Context,
        area: Rect,
        screen: Rect,
        host: &mut Host,
    ) -> Result<Option<Edit>> {
        let bounds = Region::new(0, 0, self.desktop.w, self.desktop.h);
        let mut action = None;
        let mut resized = false;
        let hidden = host.prefs.flag("hideBottomToolbar", false);
        let size = self
            .doc
            .as_ref()
            .map(|d| d.canvas.toolbar_size())
            .unwrap_or_default();
        let (tools, above) = toolbar_layout(area, screen, size);
        let upper = if above && !hidden {
            tools.y
        } else {
            area.top()
        };
        let y = if upper >= screen.top() + 54. {
            upper - 54.
        } else {
            area.top() + 12.
        };
        let pos = bounded(pos2(area.left(), y), vec2(218., 42.), screen);
        egui::Area::new(egui::Id::new(("resolution", ctx.viewport_id())))
            .movable(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                style::surface().show(ui, |ui| {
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
        let pos = tools;
        let previous = doc.canvas.tool();
        doc.canvas.config.options_above = above;
        let toolbar = if hidden {
            Rect::from_min_size(pos, vec2(size.x, 0.))
        } else {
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
                })
                .response
                .rect
        };
        if doc.canvas.tool() != previous
            || (!hidden
                && ctx.input(|i| {
                    i.pointer.primary_clicked()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|p| toolbar.contains(p))
                }))
        {
            self.selection.moving = false;
        }
        let width = 42.;
        let height = 394_f32.min(screen.height());
        let x = if area.right() + 12. + width <= screen.right() {
            area.right() + 12.
        } else if area.left() - 12. - width >= screen.left() {
            area.left() - 12. - width
        } else {
            screen.right() - width
        };
        let pos = bounded(
            pos2(x, area.center().y - height / 2.),
            vec2(width, height),
            screen,
        );
        egui::Area::new(egui::Id::new(("outputs", ctx.viewport_id())))
            .movable(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let colors = doc.canvas.config.theme;
                ui.visuals_mut().override_text_color = Some(colors.icon.into());
                ui.visuals_mut().selection.bg_fill = colors.accent.into();
                style::surface()
                    .fill(colors.background.into())
                    .show(ui, |ui| {
                        ui.set_max_width(30.);
                        ui.spacing_mut().item_spacing.y = 2.;
                        egui::ScrollArea::vertical()
                            .max_height((screen.height() - 12.).max(30.))
                            .show(ui, |ui| {
                                if let Some(a) =
                                    doc.outputs(ui, true, self.selection.moving, &host.prefs)
                                {
                                    action = Some(a);
                                }
                            });
                    });
            });
        doc.popover(ctx, &host.prefs, toolbar)?;
        doc.update(ctx, host)?;
        Ok(action.or_else(|| doc.keys(ctx, true, &host.prefs)))
    }
}

impl View for Overlay {
    fn layout(&self) -> Layout {
        Layout::float(
            Role::Overlay,
            format!("Winshot · {}", tr("Capture")),
            self.desktop,
            true,
        )
        .excluded()
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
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
                    self.adjust_selection(host)?;
                } else {
                    host.notice(tr("No edges found"), false);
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
                if let Some(window) = self
                    .windows
                    .iter()
                    .find(|w| w.bounds.clip(self.desktop) == Some(area))
                    .copied()
                {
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
        let pointer = if host.isolated {
            self.desktop.center()
        } else {
            desktop::cursor()
        };
        let m = desktop::monitor(pointer);
        self.selection.pixel_scale = if host.isolated { 1. } else { m.scale };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| -> Result<()> {
                let bounds = ui.max_rect();
                let surface = Surface {
                    bounds,
                    desktop: self.desktop,
                    windows: &self.windows,
                    edges: if snap { self.edges.as_ref() } else { None },
                    crop: false,
                };
                if !host.isolated
                    && let Some(r) = m.bounds.clip(self.desktop)
                {
                    active_screen = surface.map(r.local(self.desktop));
                }
                self.background
                    .get_or_insert_with(|| Tiles::new(ctx, &self.image))
                    .paint(ui.painter(), bounds);
                let blocked = self
                    .doc
                    .as_ref()
                    .is_some_and(|d| d.canvas.is_editing_text() || d.busy());
                let old = self.selection.mode;
                change = self.selection.interact(ui, &surface, blocked);
                if old != self.selection.mode {
                    self.set_snap_preference(&mut host.prefs);
                }
                if let Some(region) = self.selection.rect {
                    let area = surface.map(region);
                    let monitor = desktop::monitor(region.global(self.desktop).center());
                    if !host.isolated {
                        self.selection.pixel_scale = monitor.scale;
                    }
                    let screen = if host.isolated {
                        bounds
                    } else {
                        monitor
                            .bounds
                            .clip(self.desktop)
                            .map(|r| surface.map(r.local(self.desktop)))
                            .unwrap_or(bounds)
                    };
                    mapped = Some((area, screen.shrink(8.)));
                    if change == Change::Idle
                        && self.recording.is_none()
                        && let Some(doc) = &mut self.doc
                    {
                        // Cover the original desktop if the image contains transparent pixels.
                        ui.painter().rect_filled(area, 0, style::CANVAS);
                        let previous = doc.canvas.tool();
                        if ui.input(|i| i.pointer.primary_pressed()) {
                            self.copy_clicks.pressed = (!doc.canvas.is_editing_text()
                                && !doc.busy())
                            .then(|| doc.canvas.revision());
                        }
                        let response = doc.show(ui, area, true)?;
                        if doc.canvas.tool() != previous {
                            self.selection.moving = false;
                        }
                        if ui.input(|i| i.pointer.primary_released())
                            && host.prefs.flag("doubleClickToCopy", true)
                        {
                            let point = response
                                .interact_pointer_pos()
                                .filter(|_| response.clicked_by(egui::PointerButton::Primary));
                            double = self.copy_clicks.release(
                                &mut doc.canvas,
                                point,
                                ui.input(|i| i.time),
                            );
                        }
                    }
                }
                self.selection.paint(
                    ui,
                    &surface,
                    !host.prefs.flag("disableSelectionOutsideShadow", false),
                    !host.prefs.flag("hideCaptureInstructions", false),
                );
                Ok(())
            })
            .inner?;
        if change == Change::Committed {
            command = self.select(host)?;
            ctx.request_repaint();
        }
        if let Some(action) = command {
            return self.perform(action, host);
        }
        if let Some((area, screen)) = mapped
            && change == Change::Idle
        {
            if let Some(rec) = &mut self.recording {
                let region = self.selection.rect.unwrap().global(self.desktop);
                match rec.show(ctx, host, area, screen, region, self.selection.pixel_scale) {
                    RecordAction::Start(gif) => {
                        let options = rec.options;
                        if let Err(e) = host.check_recording(region) {
                            host.show_error(e);
                            return Ok(Flow::Keep);
                        }
                        self.remember(host);
                        self.restore(host);
                        platform::desktop_sync();
                        if let Err(error) =
                            host.start_recording(region, gif, options, &self.start.source)
                        {
                            host.show_error(error);
                        }
                        return Ok(Flow::Close);
                    }
                    RecordAction::Back => {
                        self.recording = None;
                        ctx.request_repaint();
                    }
                    RecordAction::Cancel => return self.perform(Edit::Close, host),
                    RecordAction::Wait => {}
                }
            } else {
                let cmd = self.controls(ctx, area, screen, host)?;
                if let Some(action) = cmd.or(double.then_some(Edit::Output(Output::Copy))) {
                    return self.perform(action, host);
                }
            }
        } else if (change == Change::Idle
            && self.selection.rect.is_none()
            && self.preselect(ctx, active_screen, &mut host.prefs))
            || (!egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(Key::Escape)))
        {
            return self.perform(Edit::Close, host);
        }
        Ok(Flow::Keep)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
    #[test]
    fn tools_stay_on_monitor_and_avoid_the_selection_when_possible() {
        let m = Rect::from_min_size(pos2(1280., 10.), vec2(1920., 1080.));
        let size = vec2(780., 78.);
        for x in [1280., 1588., 2950.] {
            for y in [10., 300., 780.] {
                let rect = Rect::from_min_size(pos2(x, y), vec2(250., 300.));
                let (p, above) = toolbar_layout(rect, m, size);
                assert!(m.contains_rect(Rect::from_min_size(p, size)));
                assert!(if above {
                    p.y + size.y < rect.top()
                } else {
                    p.y > rect.bottom()
                });
            }
        }
    }
}
