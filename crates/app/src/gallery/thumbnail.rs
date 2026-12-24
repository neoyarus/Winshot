//! The thumbnail that slides in after a capture. Drag it out to another
//! program, or toward the edge of the screen to dismiss it.
use super::{
    Turn, add_to_history, black, centered, lightbox,
    motion::{Curve, Motion, Pose},
    native::{self, Item},
    picture, pin, pointer, rendered, scratch_image, store, symbol, template, white,
};
use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    platform::{
        self,
        desktop::{self, Region},
        share::Share,
    },
    preferences::Prefs,
    style,
};
use anyhow::Result;
use crossbeam_channel::{Receiver, TryRecvError};
use egui::{
    Color32, ColorImage, Context, Event, PointerButton, Rect, StrokeKind, TextureHandle,
    TextureOptions, Vec2, vec2,
};
use image::RgbaImage;
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::DWMWCP_ROUND,
    UI::WindowsAndMessaging::{WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW},
};
use winshot_resources::{tr, tr_format};
use winshot_storage::{NameContext, Project};

const PADDING: f32 = 16.;
const GAP: f32 = 8.;

/// What the thumbnails must know about each other.
struct Card {
    uid: u64,
    id: Option<String>,
    project: Arc<Project>,
    /// Goes up when the picture changes.
    version: u32,
    /// The project was just set, and matches the entry's current revision.
    fresh: bool,
    work: Region,
    monitor_scale: f32,
    /// Physical pixels.
    size: (u32, u32),
    /// Hidden until its editor closes.
    suspended: bool,
    closing: bool,
    leaving: bool,
}

type Shared = Rc<RefCell<Card>>;

thread_local! {
    /// Every open thumbnail, oldest first. All views live on the UI thread.
    static STACK: RefCell<Vec<Shared>> = const { RefCell::new(vec![]) };
}

pub fn open(host: &mut Host, project: Arc<Project>, id: Option<String>) -> Result<()> {
    if host.prefs.flag("showFloatingThumbnail", true)
        && let Some(view) = create(host, project, id)?
    {
        host.open(view);
    }
    Ok(())
}

pub(crate) fn show_pending_thumbnail(
    host: &mut Host,
    project: Arc<Project>,
    pending: Receiver<Option<String>>,
) -> Result<()> {
    if let Some(mut view) = create(host, project, None)? {
        view.pending_id = Some(pending);
        host.open(view);
    }
    Ok(())
}

/// Refresh an existing card after editing. A save alone never opens a new card.
pub(crate) fn refresh_thumbnail(id: &str, project: Arc<Project>) {
    if rendered(&project).is_err() {
        return;
    }
    STACK.with_borrow(|stack| {
        for card in stack {
            let mut card = card.borrow_mut();
            if !card.closing && !card.leaving && card.id.as_deref() == Some(id) {
                card.project = project;
                card.version += 1;
                break;
            }
        }
    });
}

/// A new thumbnail, unless one already shows this entry and was updated.
fn create(host: &Host, project: Arc<Project>, id: Option<String>) -> Result<Option<Thumbnail>> {
    rendered(&project)?;
    let cards = STACK.with_borrow(|stack| stack.clone());
    let existing = id.as_ref().and_then(|id| {
        cards.iter().find(|card| {
            let card = card.borrow();
            !card.closing && !card.leaving && card.id.as_ref() == Some(id)
        })
    });
    if !host.prefs.flag("thumbnailStacking", true) {
        for card in cards
            .iter()
            .filter(|card| existing.is_none_or(|same| !Rc::ptr_eq(card, same)))
        {
            card.borrow_mut().closing = true;
        }
    }
    if let Some(existing) = existing {
        let mut card = existing.borrow_mut();
        card.project = project;
        card.version += 1;
        card.fresh = true;
        return Ok(None);
    }

    let monitor = desktop::monitor(desktop::cursor());
    let (w, h) = card_size(&host.prefs);
    let size = [w, h].map(|side| (side * monitor.scale).round() as u32);
    let uid = cards
        .iter()
        .map(|card| card.borrow().uid)
        .max()
        .unwrap_or(0)
        + 1;
    let card = Rc::new(RefCell::new(Card {
        uid,
        id,
        project,
        version: 0,
        fresh: true,
        work: monitor.work,
        monitor_scale: monitor.scale,
        size: (size[0], size[1]),
        suspended: false,
        closing: false,
        leaving: false,
    }));
    STACK.with_borrow_mut(|stack| stack.push(card.clone()));
    let corner = Corner::current(&host.prefs);
    let frame = corner.offscreen(slot(&card, corner), monitor.work, monitor.scale);
    Ok(Some(Thumbnail {
        card,
        window: native::Window::new(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW),
        pose: Pose { frame, alpha: 1. },
        motion: None,
        arrived: false,
        leaving: false,
        press: None,
        wheel: None,
        editing: Vec::new(),
        export: None,
        share: None,
        reload: None,
        revision: None,
        history: None,
        pending_id: None,
        generation: host.history_queue.generation,
        dirty: false,
        saving: Arc::default(),
        art: None,
        work: None,
        version: 0,
        idle: Instant::now(),
    }))
}

/// The card in points.
fn card_size(prefs: &Prefs) -> (f32, f32) {
    let scale = prefs.num("thumbnailScale", 1.).clamp(0.55, 2.) as f32;
    ((240. * scale).round(), (160. * scale).round())
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Corner {
    top: bool,
    left: bool,
}

impl Corner {
    fn current(prefs: &Prefs) -> Self {
        let name = prefs.text("thumbnailCorner", "").to_ascii_lowercase();
        Self {
            top: name.starts_with("top"),
            left: name.ends_with("left"),
        }
    }

    fn direction(self) -> f32 {
        if self.left { -1. } else { 1. }
    }

    /// The place next to the edge after `used` pixels of older thumbnails.
    fn place(self, work: Region, scale: f32, (w, h): (u32, u32), used: i32) -> Region {
        let padding = (PADDING * scale).round() as i32;
        let x = if self.left {
            work.x + padding
        } else {
            work.right() - padding - w as i32
        };
        let y = if self.top {
            work.y + padding + used
        } else {
            work.bottom() - padding - used - h as i32
        };
        // A full stack overlaps at its end instead of leaving the screen.
        let inner = Region::new(
            work.x + padding,
            work.y + padding,
            (work.w as i32 - 2 * padding).max(1) as u32,
            (work.h as i32 - 2 * padding).max(1) as u32,
        );
        Region {
            w,
            h,
            ..Region::new(x, y, w, h).inside(inner)
        }
    }

    fn offscreen(self, frame: Region, work: Region, scale: f32) -> Region {
        let gap = (10. * scale).round() as i32;
        let x = if self.left {
            work.x - frame.w as i32 - gap
        } else {
            work.right() + gap
        };
        Region { x, ..frame }
    }
}

/// Where a thumbnail belongs, after the older ones on its display.
fn slot(card: &Shared, corner: Corner) -> Region {
    let me = card.borrow();
    let used = STACK.with_borrow(|stack| {
        stack
            .iter()
            .take_while(|other| !Rc::ptr_eq(other, card))
            .map(|other| other.borrow())
            .filter(|other| !other.suspended && !other.closing && other.work == me.work)
            .map(|other| other.size.1 as i32 + (GAP * me.monitor_scale).round() as i32)
            .sum()
    });
    corner.place(me.work, me.monitor_scale, me.size, used)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Click {
    Dismiss,
    Edit,
    Copy,
    Nothing,
}

impl Click {
    fn parse(value: &str) -> Self {
        match value {
            "openEditor" => Self::Edit,
            "copy" => Self::Copy,
            "nothing" => Self::Nothing,
            _ => Self::Dismiss,
        }
    }
}

/// What happens to the thumbnail while its capture is edited.
#[derive(Clone, Copy, Debug, PartialEq)]
enum EditBehavior {
    Dismiss,
    Keep,
    Return,
}

impl EditBehavior {
    fn parse(value: &str) -> Self {
        match value {
            "keep" => Self::Keep,
            "returnAfterClose" => Self::Return,
            _ => Self::Dismiss,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    Click,
    Swipe,
    Export,
}

/// A mostly horizontal move to the edge dismisses, any other one drags out.
fn gesture((dx, dy): (f32, f32), scale: f32, direction: f32) -> Gesture {
    let slop = 6. * scale;
    if dx * direction > slop && dx.abs() >= (dy.abs() * 0.35).max(slop) {
        Gesture::Swipe
    } else if dx.hypot(dy) > 8. * scale {
        Gesture::Export
    } else {
        Gesture::Click
    }
}

/// How far a swipe must go to dismiss.
fn threshold(width: u32, scale: f32) -> f32 {
    (width as f32 * 0.05).clamp(8. * scale, 16. * scale)
}

fn dismiss_after(prefs: &Prefs) -> Option<Duration> {
    let older = prefs.int("thumbnailAutoDismiss", 5);
    let seconds = prefs.int("thumbnailAutoDismissSeconds", older);
    (seconds > 0).then(|| Duration::from_secs(seconds as u64))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    Close,
    Copy,
    Save,
    SaveAs,
    Edit,
    Pin,
    Upload,
    Look,
    Ocr,
    Turn(Turn),
    OpenWith,
    Share,
    Delete,
    CloseAll,
    SaveAll,
}

fn menu_items() -> Vec<Item<Command>> {
    let mut items = vec![
        Item::new("Copy", "doc.on.doc", Command::Copy),
        Item::new("Save", "square.and.arrow.down", Command::Save),
        Item::new(
            "Save As...",
            "square.and.arrow.down.on.square",
            Command::SaveAs,
        ),
        Item::separator(),
        Item::new("Open in Editor", "pencil", Command::Edit),
        Item::new("Pin to Screen", "pin.fill", Command::Pin),
        Item::new("Upload", "icloud.and.arrow.up", Command::Upload),
        Item::new("Quick Look", "eye", Command::Look),
        Item::new("Run OCR & QR", "text.viewfinder", Command::Ocr),
        Item::separator(),
    ];
    items.extend(Turn::items(Command::Turn));
    items.extend([
        Item::separator(),
        Item::new("Open With", "arrow.up.right.square", Command::OpenWith),
        Item::new("Share", "square.and.arrow.up", Command::Share),
        Item::separator(),
        Item::new("Delete", "trash", Command::Delete),
        Item::separator(),
        Item::new("Close All", "xmark.circle", Command::CloseAll),
        Item::new("Save All to Folder…", "folder", Command::SaveAll),
    ]);
    items
}

struct Press {
    cursor: (i32, i32),
    swiping: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct ArtKey {
    version: u32,
    size: (u32, u32),
    fill: bool,
    gray: bool,
}

/// Why a file is being written.
#[derive(Clone, Copy, PartialEq)]
enum Export {
    Drag,
    OpenWith,
}

struct Thumbnail {
    card: Shared,
    window: native::Window,
    pose: Pose,
    motion: Option<Motion>,
    arrived: bool,
    leaving: bool,
    press: Option<Press>,
    /// Distance and time of the last step of a touchpad swipe.
    wheel: Option<(f32, Instant)>,
    /// Editor windows opened from this thumbnail. Unrelated editors may open
    /// or close without changing its suspension or auto-dismiss timer.
    editing: Vec<u64>,
    export: Option<(Export, Task<PathBuf>)>,
    share: Option<(Share, Instant)>,
    reload: Option<Task<(Project, bool)>>,
    revision: Option<String>,
    /// The history revision this thumbnail last looked at.
    history: Option<u64>,
    pending_id: Option<Receiver<Option<String>>>,
    /// A clear can close this view while a local turn still awaits its save.
    generation: u64,
    /// Turned, but not saved to its entry yet.
    dirty: bool,
    saving: Arc<AtomicBool>,
    art: Option<(ArtKey, TextureHandle)>,
    work: Option<(ArtKey, Task<ColorImage>)>,
    version: u32,
    idle: Instant,
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        let _ = STACK.try_with(|stack| {
            if let Ok(mut stack) = stack.try_borrow_mut() {
                stack.retain(|card| !Rc::ptr_eq(card, &self.card));
            }
        });
    }
}

impl Thumbnail {
    fn settle_initial_save(&mut self, host: &Host, wait: bool) {
        let Some(pending) = &self.pending_id else {
            return;
        };
        if self.generation == host.history_queue.generation {
            let result = if wait {
                pending.recv().ok().flatten()
            } else {
                match pending.try_recv() {
                    Ok(id) => id,
                    Err(TryRecvError::Disconnected) => None,
                    Err(TryRecvError::Empty) => return,
                }
            };
            self.card.borrow_mut().id = result;
        }
        self.pending_id = None;
    }

    fn project(&self) -> Arc<Project> {
        self.card.borrow().project.clone()
    }

    fn pixels(&self) -> Result<Arc<RgbaImage>> {
        Ok(Arc::new(rendered(&self.project())?.clone()))
    }

    fn set_project(&mut self, project: Project) {
        let mut card = self.card.borrow_mut();
        card.project = Arc::new(project);
        card.version += 1;
    }

    fn rest(&self) -> f32 {
        if self.editing.is_empty() { 1. } else { 0.5 }
    }

    fn animate(&mut self, to: Pose, seconds: f32, curve: Curve) {
        self.motion = Some(Motion::new(self.pose, to, seconds, curve));
    }

    fn leave(&mut self, corner: Corner, seconds: f32) {
        let (work, scale) = {
            let card = self.card.borrow();
            (card.work, card.monitor_scale)
        };
        let frame = corner.offscreen(self.pose.frame, work, scale);
        self.leaving = true;
        self.card.borrow_mut().leaving = true;
        self.press = None;
        self.wheel = None;
        self.animate(Pose { frame, alpha: 0. }, seconds, Curve::In);
    }

    /// Writes a turned picture to its history entry, one at a time.
    fn save_turned(&mut self, host: &mut Host) {
        if !self.dirty
            || self.pending_id.is_some()
            || self.saving.load(Ordering::Relaxed)
            || self.generation != host.history_queue.generation
        {
            return;
        }
        self.dirty = false;
        let Some(id) = self.card.borrow().id.clone() else {
            return;
        };
        self.card.borrow_mut().fresh = true;
        self.saving.store(true, Ordering::Relaxed);
        let (project, saving) = (self.project(), self.saving.clone());
        let (history, limit, by_edit) = store(host);
        host.queue_history_save(
            crate::history_queue::project_bytes(&project),
            move || history.save(&project, Some(&id), limit, by_edit),
            move |host, result| {
                saving.store(false, Ordering::Relaxed);
                result?;
                host.history_changed();
                Ok(())
            },
        );
    }

    /// Follows edits and removal of the history entry.
    fn follow_history(&mut self, host: &mut Host) {
        self.settle_initial_save(host, false);
        self.save_turned(host);
        let busy = self.dirty || self.saving.load(Ordering::Relaxed);
        if let Some(task) = &self.reload
            && let Some(result) = task.poll()
        {
            self.reload = None;
            // A turn made while it was loading is newer.
            if let Ok((project, recovered)) = result
                && !busy
                && !self.card.borrow().fresh
            {
                if recovered {
                    self.card.borrow_mut().id = None;
                    host.recovery_notice();
                }
                self.set_project(project);
            }
        }
        let id = self.card.borrow().id.clone();
        let Some(id) = id.filter(|_| !busy) else {
            return;
        };
        let fresh = self.card.borrow().fresh;
        if !fresh && self.history == Some(host.history_revision) {
            return;
        }
        let Ok(entries) = host.history.list(host.prefs.by_edit()) else {
            return;
        };
        self.history = Some(host.history_revision);
        let mut card = self.card.borrow_mut();
        card.fresh = false;
        let Some(entry) = entries
            .into_iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(&id))
        else {
            card.id = None;
            return;
        };
        let known = if fresh {
            // Callers may only have the rendered image of an edited capture.
            entry.has_annotations == card.project.has_edits()
        } else {
            entry.revision == self.revision
        };
        self.revision = entry.revision;
        if !known {
            let history = host.history.clone();
            self.reload = Some(Task::start(move || history.load_with_recovery(&id)));
        }
    }

    fn edit(&mut self, host: &mut Host) -> Result<Flow> {
        let id = self.card.borrow().id.clone();
        host.edit_project((*self.project()).clone(), id.clone(), None)?;
        let behavior = EditBehavior::parse(host.prefs.text("thumbnailEditBehavior", ""));
        if behavior == EditBehavior::Dismiss {
            return Ok(Flow::Close);
        }
        if let Some(uid) = host.editor_uid(id.as_deref())
            && !self.editing.contains(&uid)
        {
            self.editing.push(uid);
        }
        if behavior == EditBehavior::Return && !self.editing.is_empty() {
            self.card.borrow_mut().suspended = true;
        }
        Ok(Flow::Keep)
    }

    /// Returns to the end of the stack once the editor is closed.
    fn editing_done(&mut self, corner: Corner) {
        self.editing.clear();
        self.idle = Instant::now();
        if !self.card.borrow().suspended {
            return;
        }
        STACK.with_borrow_mut(|stack| {
            stack.retain(|card| !Rc::ptr_eq(card, &self.card));
            stack.push(self.card.clone());
        });
        self.card.borrow_mut().suspended = false;
        let frame = slot(&self.card, corner);
        let card = self.card.borrow();
        self.pose = Pose {
            frame: corner.offscreen(frame, card.work, card.monitor_scale),
            alpha: 1.,
        };
        self.motion = None;
        self.arrived = false;
    }

    fn write_file(&mut self, host: &Host, purpose: Export) {
        let project = self.project();
        let options = host.prefs.export_options(project.scale);
        let template = template(&host.prefs);
        let task = Task::start(move || scratch_image(rendered(&project)?, &options, &template));
        self.export = Some((purpose, task));
    }

    fn run(&mut self, command: Command, host: &mut Host) -> Result<Flow> {
        if matches!(command, Command::Edit | Command::Delete) {
            self.settle_initial_save(host, true);
        }
        let project = self.project();
        let scale = project.scale;
        match command {
            Command::Close => {}
            Command::Copy => host.copy_image_silently(rendered(&project)?, scale)?,
            Command::Save | Command::SaveAs => {
                let ask = command == Command::SaveAs;
                let image = rendered(&project)?;
                let saved =
                    native::below_dialog(host.current_hwnd, || host.save_image(image, scale, ask))?;
                if !saved {
                    return Ok(Flow::Keep);
                }
            }
            Command::Edit => return self.edit(host),
            Command::Pin => {
                // Only a direct capture pin is tied to a live selection.
                let id = self.card.borrow().id.clone();
                pin::open(host, self.pixels()?, Some(scale), None);
                if self.pending_id.is_none() {
                    add_to_history(host, &project, id.as_deref());
                }
            }
            Command::Upload => {
                if !host.try_upload_image(rendered(&project)?, false)? {
                    return Ok(Flow::Keep);
                }
                let id = self.card.borrow().id.clone();
                if self.pending_id.is_none() {
                    add_to_history(host, &project, id.as_deref());
                }
            }
            Command::Look => {
                lightbox::open(host, self.pixels()?, scale);
                return Ok(Flow::Keep);
            }
            Command::Ocr => {
                host.ocr(rendered(&project)?.clone(), None);
                return Ok(Flow::Keep);
            }
            Command::Turn(turn) => {
                self.set_project(Project {
                    scale,
                    ..Project::new(turn.apply(rendered(&project)?))
                });
                self.dirty = true;
                return Ok(Flow::Keep);
            }
            Command::OpenWith => {
                self.write_file(host, Export::OpenWith);
                return Ok(Flow::Keep);
            }
            Command::Share => {
                let share = platform::share::image(
                    rendered(&project)?,
                    host.prefs.export_options(scale),
                    &template(&host.prefs),
                    host.current_hwnd,
                )?;
                self.share = Some((share, Instant::now()));
                return Ok(Flow::Keep);
            }
            Command::Delete => {
                let id = self.card.borrow_mut().id.take();
                self.dirty = false;
                if let Some(id) = id {
                    host.remove_history_entry(&id)?;
                }
            }
            Command::CloseAll => STACK.with_borrow(|stack| {
                for card in stack {
                    let mut card = card.borrow_mut();
                    card.closing |= !card.suspended;
                }
            }),
            Command::SaveAll => {
                save_all(host);
                return Ok(Flow::Keep);
            }
        }
        Ok(Flow::Close)
    }

    /// Moves the window for a press, a touchpad swipe or an animation.
    fn advance(&mut self, ctx: &Context, corner: Corner, hovered_action: bool) -> Flow {
        let now = Instant::now();
        let (scale, width) = {
            let card = self.card.borrow();
            (card.monitor_scale, card.size.0)
        };
        let direction = corner.direction();
        let target = Pose {
            frame: slot(&self.card, corner),
            alpha: self.rest(),
        };
        let limit = threshold(width, scale);
        let swiped = |offset: f32| Pose {
            frame: Region {
                x: target.frame.x + (offset.max(0.) * direction).round() as i32,
                ..target.frame
            },
            alpha: target.alpha * (1. - (offset / (limit * 1.4)).clamp(0., 1.) * 0.45),
        };

        let (steps, down) = ctx.input(|i| {
            let mut x = 0.;
            for event in &i.events {
                if let Event::MouseWheel { unit, delta, .. } = event {
                    // winit reports a tilt to the right as negative.
                    x -= pin::notches(*unit, *delta).x * 20. * scale;
                }
            }
            (x * direction, i.pointer.primary_down())
        });
        if steps != 0. && !self.leaving && self.press.is_none() && self.export.is_none() {
            match &mut self.wheel {
                Some((offset, last)) => {
                    *offset = (*offset + steps).max(0.);
                    *last = now;
                }
                None if steps > 0. && !hovered_action => self.wheel = Some((steps, now)),
                None => {}
            }
        }

        if let Some(press) = &mut self.press {
            let (x, _) = desktop::cursor();
            let offset = (x - press.cursor.0) as f32 * direction;
            if press.swiping {
                self.pose = swiped(offset);
                self.motion = None;
                ctx.request_repaint();
                if !down {
                    self.press = None;
                    if offset >= limit {
                        self.leave(corner, 0.4);
                    } else {
                        self.animate(target, 0.18, Curve::Out);
                    }
                }
                return Flow::Keep;
            }
        }
        if let Some((offset, last)) = self.wheel {
            self.pose = swiped(offset);
            self.motion = None;
            if now.duration_since(last) >= Duration::from_millis(120) {
                self.wheel = None;
                if offset >= limit {
                    self.leave(corner, 0.22);
                } else {
                    self.animate(target, 0.18, Curve::Out);
                }
            }
            ctx.request_repaint();
            return Flow::Keep;
        }

        if !self.leaving {
            if !self.arrived {
                self.arrived = true;
                self.animate(target, 0.3, Curve::Out);
            } else if self.motion.map_or(self.pose, |motion| motion.to) != target {
                self.animate(target, 0.25, Curve::Smooth);
            }
        }
        if let Some(motion) = &self.motion {
            let (pose, done) = motion.at(now);
            self.pose = pose;
            if done {
                self.motion = None;
                if self.leaving {
                    return Flow::Close;
                }
            } else {
                ctx.request_repaint();
            }
        }
        Flow::Keep
    }

    fn paint_picture(&mut self, ctx: &Context, ui: &egui::Ui, letterbox: bool) {
        let key = {
            let card = self.card.borrow();
            ArtKey {
                version: card.version,
                size: card.size,
                fill: !letterbox,
                gray: !self.editing.is_empty(),
            }
        };
        if let Some((at, task)) = &self.work
            && let Some(result) = task.poll()
        {
            if let Ok(image) = result {
                let texture = ctx.load_texture("thumbnail", image, TextureOptions::LINEAR);
                self.art = Some((*at, texture));
            }
            self.work = None;
        }
        let shown = matches!(&self.art, Some((at, _)) if *at == key);
        if !shown && self.work.is_none() {
            let project = self.project();
            let task = Task::start(move || {
                let mut image = picture::card(rendered(&project)?, key.size, key.fill, true);
                if key.gray {
                    picture::gray(&mut image);
                }
                Ok(image)
            });
            self.work = Some((key, task));
        }
        if self.work.is_some() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        if let Some((at, texture)) = &self.art {
            let bounds = ui.max_rect();
            let rect = if at.fill {
                bounds
            } else {
                let [w, h] = texture.size();
                style::fit(bounds, (w as u32, h as u32))
            };
            ui.painter()
                .image(texture.id(), rect, style::UV, Color32::WHITE);
        }
    }

    /// The buttons over the picture. Returns the one clicked, and whether the
    /// pointer is on any.
    fn controls(&self, ui: &mut egui::Ui) -> (Option<Command>, bool) {
        let bounds = ui.max_rect();
        ui.painter().rect_filled(bounds, 0, black(0.45));
        let factor = (bounds.width() / 240.)
            .min(bounds.height() / 160.)
            .clamp(0.55, 2.);
        let scaled = |value: f32, least: f32| (value * factor).round().max(least);
        let (mut choice, mut over) = (None, false);
        let mut button = |ui: &mut egui::Ui, title: &str, area: Rect, command: Command| {
            let response = ui
                .interact(area, ui.id().with(title), egui::Sense::CLICK)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            over |= response.contains_pointer();
            if response.clicked() {
                choice = Some(command);
            }
            response.hovered()
        };

        let margin = scaled(10., 5.);
        let side = scaled(28., 18.);
        let inner = bounds.shrink(margin + side / 2.);
        for (name, title, center, command) in [
            ("xmark", "Close", inner.left_top(), Command::Close),
            ("pin.fill", "Pin to Screen", inner.right_top(), Command::Pin),
            (
                "pencil",
                "Open in Editor",
                inner.left_bottom(),
                Command::Edit,
            ),
            (
                "icloud.and.arrow.up",
                "Upload",
                inner.right_bottom(),
                Command::Upload,
            ),
        ] {
            let area = Rect::from_center_size(center, Vec2::splat(side));
            let hovered = button(ui, title, area, command);
            let fill = white(if hovered { 0.35 } else { 0.18 });
            ui.painter()
                .circle(center, side / 2., fill, (1., white(0.5)));
            let glyph = Rect::from_center_size(center, Vec2::splat(scaled(13., 9.)));
            symbol(ui, name, glyph, Color32::WHITE);
        }

        let font = scaled(13., 9.);
        let labels = [tr("Copy"), tr("Save")];
        let longest = labels
            .iter()
            .map(|label| {
                let font = egui::FontId::proportional(font);
                let galley = ui
                    .painter()
                    .layout_no_wrap(label.clone(), font, Color32::BLACK);
                galley.size().x
            })
            .fold(0., f32::max);
        let room = bounds.width() - margin * 2.;
        let width = (longest + scaled(32., 18.))
            .ceil()
            .max(scaled(110., 64.))
            .min(room);
        let height = scaled(32., 18.);
        let offset = (height + scaled(8., 4.)) / 2.;
        for (label, y, command) in [
            (&labels[0], -offset, Command::Copy),
            (&labels[1], offset, Command::Save),
        ] {
            let center = bounds.center() + vec2(0., y);
            let area = Rect::from_center_size(center, vec2(width, height));
            let hovered = button(ui, label, area, command);
            let fill = white(if hovered { 0.95 } else { 0.85 });
            ui.painter().rect_filled(area, height / 2., fill);
            centered(ui.painter(), label, area, font, Color32::from_gray(26));
        }
        (choice, over)
    }

    /// Follows the primary button on the picture itself.
    fn track(
        &mut self,
        ctx: &Context,
        body: &egui::Response,
        corner: Corner,
        host: &mut Host,
    ) -> Result<Flow> {
        let (down, pressed) =
            ctx.input(|i| (i.pointer.primary_down(), i.pointer.primary_pressed()));
        let cursor = desktop::cursor();
        let idle = !self.leaving && self.export.is_none() && self.wheel.is_none();
        if pressed && idle && body.is_pointer_button_down_on() {
            self.press = Some(Press {
                cursor,
                swiping: false,
            });
        }
        let Some(press) = &mut self.press else {
            return Ok(Flow::Keep);
        };
        if press.swiping {
            return Ok(Flow::Keep);
        }
        let scale = self.card.borrow().monitor_scale;
        let delta = (
            (cursor.0 - press.cursor.0) as f32,
            (cursor.1 - press.cursor.1) as f32,
        );
        match gesture(delta, scale, corner.direction()) {
            Gesture::Swipe => {
                press.swiping = true;
                ctx.request_repaint();
            }
            Gesture::Export if down => {
                self.press = None;
                self.write_file(host, Export::Drag);
            }
            _ if down => {}
            _ => {
                self.press = None;
                if body.contains_pointer() {
                    return match Click::parse(host.prefs.text("thumbnailClickAction", "")) {
                        Click::Dismiss => Ok(Flow::Close),
                        Click::Edit => self.run(Command::Edit, host),
                        Click::Copy => self.run(Command::Copy, host),
                        Click::Nothing => Ok(Flow::Keep),
                    };
                }
            }
        }
        Ok(Flow::Keep)
    }

    /// Hands a finished file to a drag or the Open With dialog.
    fn finish_export(&mut self, ctx: &Context, hwnd: HWND) -> Result<Flow> {
        let Some((purpose, task)) = &self.export else {
            return Ok(Flow::Keep);
        };
        let Some(result) = task.poll() else {
            ctx.request_repaint_after(Duration::from_millis(10));
            return Ok(Flow::Keep);
        };
        let purpose = *purpose;
        self.export = None;
        self.idle = Instant::now();
        let path = result?;
        match purpose {
            Export::OpenWith => native::open_with(hwnd, &path)?,
            Export::Drag if ctx.input(|i| i.pointer.primary_down()) => {
                native::drag_file(hwnd, &path)?;
                return Ok(Flow::Close);
            }
            Export::Drag => {}
        }
        self.idle = Instant::now();
        Ok(Flow::Keep)
    }
}

impl View for Thumbnail {
    fn restored_after_capture(&mut self) {
        // A hidden preview gets its full timeout back. A visible one can
        // legitimately go several seconds without a repaint while idle.
        self.idle = Instant::now();
    }

    fn layout(&self) -> Layout {
        let mut layout = Layout::float(Role::Preview, "Winshot", self.pose.frame, false).excluded();
        // It must not take its own file back.
        layout.builder = layout.builder.with_drag_and_drop(false);
        layout
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        let hwnd = host.current_hwnd;
        let now = Instant::now();
        self.follow_history(host);
        if self.reload.is_some() {
            ctx.request_repaint_after(Duration::from_millis(25));
        }
        if self.card.borrow().closing {
            return Ok(Flow::Close);
        }
        let version = self.card.borrow().version;
        if version != self.version {
            self.version = version;
            self.idle = now;
        }

        let corner = Corner::current(&host.prefs);
        if !self.editing.is_empty() {
            self.editing.retain(|uid| host.editor_is_open(*uid));
            if self.editing.is_empty() {
                self.editing_done(corner);
            }
        }
        if self.card.borrow().suspended {
            if native::visible(hwnd) {
                platform::hide(hwnd);
            }
            return Ok(Flow::Keep);
        }

        let letterbox = host.prefs.flag("thumbnailLetterbox", false);
        let shown = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_gray(31)))
            .show(ctx, |ui| -> Result<(Option<Command>, bool, Flow)> {
                let bounds = ui.max_rect();
                let body = ui.interact(bounds, ui.id().with("thumbnail"), pointer());
                self.paint_picture(ctx, ui, letterbox);
                let hovered = ui.rect_contains_pointer(bounds);
                let swiping = self.press.as_ref().is_some_and(|press| press.swiping);
                let (mut command, mut over) = (None, false);
                if hovered && !swiping && !self.leaving {
                    (command, over) = self.controls(ui);
                }
                let radius = if self.window.rounded { 8 } else { 0 };
                ui.painter()
                    .rect_stroke(bounds, radius, (1.5, white(0.4)), StrokeKind::Inside);
                let mut flow = Flow::Keep;
                if command.is_none() {
                    flow = self.track(ctx, &body, corner, host)?;
                }
                if hovered || !self.editing.is_empty() {
                    self.idle = now;
                }
                if hovered && ctx.input(|i| i.pointer.button_clicked(PointerButton::Secondary)) {
                    command = native::menu(hwnd, &menu_items());
                    self.idle = Instant::now();
                }
                Ok((command, over, flow))
            });
        let (command, over, flow) = shown.inner?;
        if flow == Flow::Close {
            return Ok(flow);
        }
        if let Some(command) = command
            && self.run(command, host)? == Flow::Close
        {
            return Ok(Flow::Close);
        }
        if self.finish_export(ctx, hwnd)? == Flow::Close {
            return Ok(Flow::Close);
        }

        // The share sheet asks this window for the file after it opens.
        let sharing = matches!(&self.share, Some((_, at)) if at.elapsed().as_secs() < 30);
        let busy = self.press.is_some() || self.wheel.is_some() || self.export.is_some();
        if busy || sharing {
            self.idle = Instant::now();
        }
        if !self.leaving
            && let Some(after) = dismiss_after(&host.prefs)
        {
            ctx.request_repaint_after(after.saturating_sub(self.idle.elapsed()));
        }
        if !self.leaving
            && dismiss_after(&host.prefs).is_some_and(|after| self.idle.elapsed() >= after)
        {
            self.leave(corner, 0.4);
        }
        if self.card.borrow().suspended {
            // The next frame hides it.
            ctx.request_repaint();
            return Ok(Flow::Keep);
        }
        if self.advance(ctx, corner, over) == Flow::Close {
            return Ok(Flow::Close);
        }
        self.window
            .sync(hwnd, self.pose.frame, self.pose.alpha, DWMWCP_ROUND);
        if !hwnd.is_null() && !native::visible(hwnd) {
            platform::show_inactive(hwnd);
        }
        Ok(Flow::Keep)
    }

    fn finish(&mut self, host: &mut Host) {
        // An unfinished save already has an older turn of the same picture.
        if self.dirty {
            self.settle_initial_save(host, true);
            self.saving = Arc::default();
            self.save_turned(host);
        }
    }
}

/// Saves every visible thumbnail, and closes those that were written.
fn save_all(host: &mut Host) {
    let cards: Vec<(u64, Arc<Project>)> = STACK.with_borrow(|stack| {
        let cards = stack.iter().map(|card| card.borrow());
        cards
            .filter(|card| !card.suspended && !card.closing)
            .map(|card| (card.uid, card.project.clone()))
            .collect()
    });
    let title = if cards.len() == 1 {
        "Choose a folder to save %d screenshot"
    } else {
        "Choose a folder to save %d screenshots"
    };
    let Some(folder) = rfd::FileDialog::new()
        .set_title(tr_format(title, &[(cards.len() as i32).into()]))
        .set_directory(host.paths.save_dir(&host.prefs))
        .set_parent(&native::Owner(host.current_hwnd))
        .pick_folder()
    else {
        return;
    };
    let template = numbered(&template(&host.prefs));
    let prefs = host.prefs.clone();
    let batch = NameContext::default();
    host.job(
        move || {
            let mut saved = vec![];
            let mut failure = None;
            for (index, (uid, project)) in cards.into_iter().enumerate() {
                let name = NameContext {
                    index: Some(index as u32 + 1),
                    ..batch
                };
                let options = prefs.export_options(project.scale);
                let result = rendered(&project).and_then(|image| {
                    winshot_storage::save_unique_with(&folder, &template, &name, image, &options)
                });
                match result {
                    Ok(_) => saved.push((uid, project)),
                    Err(error) => failure = failure.or(Some(error)),
                }
            }
            Ok((saved, failure))
        },
        |host, (saved, failure)| {
            if !saved.is_empty() {
                host.capture_sound();
            }
            STACK.with_borrow(|stack| {
                for card in stack {
                    let mut card = card.borrow_mut();
                    // Keep one that was turned or edited since.
                    card.closing |= !card.suspended
                        && saved.iter().any(|(uid, project)| {
                            *uid == card.uid && Arc::ptr_eq(project, &card.project)
                        });
                }
            });
            failure.map_or(Ok(()), |error| Err(error.context(tr("Save failed"))))
        },
    );
}

/// File names for a batch, in the chosen folder itself.
fn numbered(template: &str) -> String {
    let mut name = template.replace('/', "-");
    if !name.contains("{index}") {
        name.push_str("-{index}");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;

    fn prefs(values: &[(&str, serde_json::Value)]) -> Prefs {
        let mut prefs = Prefs::default();
        for (key, value) in values {
            prefs.set(key, value);
        }
        prefs
    }

    #[test]
    fn click_and_edit_settings() {
        for (value, click) in [
            ("dismiss", Click::Dismiss),
            ("openEditor", Click::Edit),
            ("copy", Click::Copy),
            ("nothing", Click::Nothing),
            ("openInBrowser", Click::Dismiss),
            ("", Click::Dismiss),
        ] {
            assert_eq!(Click::parse(value), click, "{value}");
        }
        for (value, behavior) in [
            ("dismiss", EditBehavior::Dismiss),
            ("keep", EditBehavior::Keep),
            ("returnAfterClose", EditBehavior::Return),
            ("returnLater", EditBehavior::Dismiss),
        ] {
            assert_eq!(EditBehavior::parse(value), behavior, "{value}");
        }
    }

    #[test]
    fn sizes_and_times_from_the_settings() {
        assert_eq!(card_size(&Prefs::default()), (240., 160.));
        assert_eq!(
            card_size(&prefs(&[("thumbnailScale", 9.into())])),
            (480., 320.)
        );
        assert_eq!(
            card_size(&prefs(&[("thumbnailScale", 0.into())])),
            (132., 88.)
        );
        let seconds = |values: &[_]| dismiss_after(&prefs(values)).map(|time| time.as_secs());
        assert_eq!(seconds(&[]), Some(5));
        assert_eq!(seconds(&[("thumbnailAutoDismiss", 12.into())]), Some(12));
        let both = [
            ("thumbnailAutoDismiss", 12.into()),
            ("thumbnailAutoDismissSeconds", 0.into()),
        ];
        assert_eq!(seconds(&both), None);
    }

    #[test]
    fn stacks_from_every_corner() {
        let work = Region::new(-1920, 0, 1920, 1040);
        let place = |name: &str, used| {
            let corner = Corner::current(&prefs(&[("thumbnailCorner", name.into())]));
            corner.place(work, 1.5, (360, 240), used)
        };
        assert_eq!(place("bottomRight", 0), Region::new(-384, 776, 360, 240));
        assert_eq!(place("", 252), Region::new(-384, 524, 360, 240));
        assert_eq!(place("topLeft", 0), Region::new(-1896, 24, 360, 240));
        assert_eq!(place("topRight", 252), Region::new(-384, 276, 360, 240));
        // The end of a full stack stays on screen.
        assert_eq!(place("bottomLeft", 5000), Region::new(-1896, 24, 360, 240));
    }

    #[test]
    fn slides_past_its_own_edge() {
        let work = Region::new(0, 0, 1000, 800);
        let frame = Region::new(744, 624, 240, 160);
        let right = Corner {
            top: false,
            left: false,
        };
        assert_eq!(right.offscreen(frame, work, 2.).x, 1020);
        let left = Corner {
            top: true,
            left: true,
        };
        assert_eq!(left.offscreen(frame, work, 1.).x, -250);
    }

    #[test]
    fn gestures_depend_on_direction() {
        assert_eq!(gesture((3., 3.), 1., 1.), Gesture::Click);
        assert_eq!(gesture((9., 2.), 1., 1.), Gesture::Swipe);
        assert_eq!(gesture((-9., 2.), 1., 1.), Gesture::Export);
        assert_eq!(gesture((-9., 2.), 1., -1.), Gesture::Swipe);
        assert_eq!(gesture((9., 40.), 1., 1.), Gesture::Export);
        assert_eq!(gesture((9., 2.), 2., 1.), Gesture::Click);
        assert_eq!(threshold(240, 1.), 12.);
        assert_eq!(threshold(1000, 1.), 16.);
    }

    #[test]
    fn suspended_preview_tracks_its_editor_even_when_other_editors_are_open() {
        let (_folder, mut host) = testing::host();
        host.prefs.set("thumbnailEditBehavior", "returnAfterClose");
        let id = testing::save(&host, 10);
        let mut view = create(&host, project(10), Some(id.clone()))
            .unwrap()
            .unwrap();
        let mut ui = testing::Ui::new(240., 160.);
        view.edit(&mut host).unwrap();
        let linked = host.editor_uid(Some(&id)).unwrap();
        host.open(testing::Editor);
        assert_ne!(host.editor_uid(None), Some(linked));
        // Re-focusing the same history editor must not track the newer one.
        view.edit(&mut host).unwrap();
        ui.frame(&mut view, &mut host);
        assert_eq!(view.editing, [linked]);
        assert!(view.card.borrow().suspended);
        // Replace both with two unrelated editors before the next repaint.
        // The total count is unchanged, but the linked editor has closed.
        host.dismiss(Role::Editor);
        host.open(testing::Editor);
        host.open(testing::Editor);
        ui.frame(&mut view, &mut host);
        assert!(view.editing.is_empty() && !view.card.borrow().suspended);
    }

    #[test]
    fn batch_names_are_numbered_and_flat() {
        assert_eq!(numbered("{app}/{date}"), "{app}-{date}-{index}");
        assert_eq!(numbered("Shot {index}"), "Shot {index}");
    }

    fn project(width: u32) -> Arc<Project> {
        Arc::new(Project::new(RgbaImage::new(width, 8)))
    }

    #[test]
    fn an_entry_has_one_thumbnail() {
        let (_folder, mut host) = testing::host();
        let open = |host: &Host, id: &str| create(host, project(10), Some(id.into())).unwrap();
        let first = open(&host, "a").unwrap();
        let second = open(&host, "b").unwrap();
        assert!(open(&host, "a").is_none());
        assert_eq!(first.card.borrow().version, 1);
        assert!(!second.card.borrow().closing);
        // Without stacking, an update also closes the others.
        host.prefs.set("thumbnailStacking", false);
        assert!(open(&host, "a").is_none());
        assert!(second.card.borrow().closing && !first.card.borrow().closing);
        let third = open(&host, "c").unwrap();
        assert!(first.card.borrow().closing);
        assert_eq!(
            slot(&third.card, Corner::current(&host.prefs)),
            slot(&first.card, Corner::current(&host.prefs))
        );
        // Captures outside the history never match each other.
        assert!(create(&host, project(1), None).unwrap().is_some());
        drop((first, second, third));
        STACK.with_borrow(|stack| assert!(stack.is_empty()));
    }

    #[test]
    fn unrendered_edits_have_no_thumbnail() {
        let (_folder, host) = testing::host();
        let mut project = Project::new(RgbaImage::new(1, 1));
        project.annotations = serde_json::json!([{"tool": "censor"}]);
        assert!(create(&host, Arc::new(project), None).is_err());
        STACK.with_borrow(|stack| assert!(stack.is_empty()));
    }

    #[test]
    fn suspended_thumbnails_leave_no_gap_and_return_last() {
        let (_folder, host) = testing::host();
        let open = || create(&host, project(10), None).unwrap().unwrap();
        let (mut first, second) = (open(), open());
        let corner = Corner::current(&host.prefs);
        let (place, next) = (slot(&first.card, corner), slot(&second.card, corner));
        assert_ne!(place, next);
        first.card.borrow_mut().suspended = true;
        assert_eq!(slot(&second.card, corner), place);
        first.editing_done(corner);
        assert_eq!(slot(&first.card, corner), next);
        assert!(!first.card.borrow().suspended && !first.arrived);
    }

    #[test]
    fn follows_its_history_entry() {
        let (_folder, mut host) = testing::host();
        let id = testing::save(&host, 10);
        let mut view = create(&host, project(10), Some(id.clone()))
            .unwrap()
            .unwrap();
        let mut ui = testing::Ui::new(240., 160.);
        ui.frame(&mut view, &mut host);
        assert!(view.reload.is_none() && view.revision.is_some());

        // Another view saves an edit.
        let edited = Project::new(RgbaImage::new(33, 8));
        host.history.save(&edited, Some(&id), 10, true).unwrap();
        host.history_revision += 1;
        for _ in 0..200 {
            ui.frame(&mut view, &mut host);
            if view.project().image.width() == 33 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(view.project().image.width(), 33);

        host.history.remove(&id).unwrap();
        host.history_revision += 1;
        ui.frame(&mut view, &mut host);
        assert_eq!(view.card.borrow().id, None);
    }

    #[test]
    fn an_idle_repaint_is_not_a_restore_after_capture() {
        let (_folder, mut host) = testing::host();
        host.prefs.set("thumbnailAutoDismissSeconds", 1);
        let mut view = create(&host, project(10), None).unwrap().unwrap();
        let mut ui = testing::Ui::new(240., 160.);
        ui.frame(&mut view, &mut host);
        view.idle = Instant::now().checked_sub(Duration::from_secs(3)).unwrap();
        view.restored_after_capture();
        ui.frame(&mut view, &mut host);
        assert!(!view.leaving);
        // Reproduce the real event loop. No mouse motion or paint events
        // between the end of the entrance animation and the timer firing.
        std::thread::sleep(Duration::from_millis(1050));
        ui.frame(&mut view, &mut host);
        assert!(view.leaving);
        std::thread::sleep(Duration::from_millis(430));
        assert_eq!(ui.frame(&mut view, &mut host), Flow::Close);
    }

    #[test]
    fn dismisses_itself_unless_it_is_edited() {
        let (_folder, mut host) = testing::host();
        host.prefs.set("thumbnailAutoDismiss", 1);
        let mut view = create(&host, project(10), None).unwrap().unwrap();
        let mut ui = testing::Ui::new(240., 160.);
        let past = Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
        ui.frame(&mut view, &mut host);
        assert!(!view.leaving);
        host.open(testing::Editor);
        view.editing.push(host.editor_uid(None).unwrap());
        view.idle = past;
        ui.frame(&mut view, &mut host);
        assert!(!view.leaving && view.pose.alpha <= 1.);
        host.dismiss(Role::Editor);
        ui.frame(&mut view, &mut host);
        assert!(view.editing.is_empty());
        view.idle = past;
        ui.frame(&mut view, &mut host);
        assert!(view.leaving);
    }

    #[test]
    fn menu_symbols_exist() {
        for item in menu_items().iter().filter(|item| item.command.is_some()) {
            assert!(winshot_resources::has_icon(item.symbol), "{}", item.symbol);
        }
    }
}
