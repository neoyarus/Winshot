//! The history panel: a strip of recent captures that slides in at the top of
//! the screen. It closes when anything else is clicked.
use super::{
    Flat, Turn, centered,
    motion::{Curve, Motion, Pose},
    native::{self, Item},
    picture, pin, pointer, scratch_entry, symbol, template, turn_entry, white,
};
use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    platform::{
        self, clipboard,
        desktop::{self, Region},
        share::Share,
    },
    style,
};
use anyhow::Result;
use egui::{
    Color32, ColorImage, Context, Event, Key, Mesh, PointerButton, Rect, Sense, StrokeKind,
    TextureHandle, TextureOptions, Vec2, pos2, vec2,
};
use std::{
    cell::Cell,
    collections::HashMap,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{Graphics::Dwm::DWMWCP_ROUND, UI::WindowsAndMessaging::WS_EX_TOOLWINDOW};
use winshot_resources::{tr, tr_format};
use winshot_storage::Entry;

const HEIGHT: f32 = 240.;
const WIDTH: f32 = 1200.;
const CARD: Vec2 = vec2(200., 160.);
const STRIDE: f32 = CARD.x + 14.;
const SIDE: f32 = 24.;
const TOP: f32 = 50.;
const CAPTION: f32 = 28.;
const FILL: Color32 = Color32::from_gray(26);
const PREVIEWS: usize = 150;
const LOOKAHEAD: usize = 12;
const LOADERS: usize = 3;

thread_local! {
    /// The panel is hidden and only still there to own a share sheet.
    static SHARING: Cell<bool> = const { Cell::new(false) };
}

pub fn toggle(host: &mut Host) {
    let shown = host.has(Role::History) && !SHARING.get();
    host.dismiss(Role::History);
    if shown {
        return;
    }
    let monitor = desktop::monitor(desktop::cursor());
    let area = panel_area(monitor.bounds, monitor.work, monitor.scale);
    SHARING.set(false);
    let mut panel = Panel::new(area);
    panel.backdrop_area = Some(monitor.bounds);
    host.open(panel);
}

fn panel_area(bounds: Region, work: Region, scale: f32) -> Region {
    let width = (WIDTH * scale).min(bounds.w as f32 - 40. * scale).max(1.) as u32;
    let x = bounds.x + (bounds.w.saturating_sub(width) / 2) as i32;
    Region::new(x, work.y, width, (HEIGHT * scale).round() as u32)
}

fn above(area: Region) -> Region {
    Region {
        y: area.y - area.h as i32,
        ..area
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    All,
    Screenshots,
    Gifs,
}

impl Filter {
    const ALL: [(Self, &str); 3] = [
        (Self::All, "All"),
        (Self::Screenshots, "Screenshots"),
        (Self::Gifs, "GIFs"),
    ];

    fn accepts(self, extension: &str) -> bool {
        let gif = extension.eq_ignore_ascii_case("gif");
        match self {
            Self::All => true,
            Self::Screenshots => !gif,
            Self::Gifs => gif,
        }
    }

    fn next(self, back: bool) -> Self {
        let step = if back { 2 } else { 1 };
        Self::ALL[(self as usize + step) % 3].0
    }
}

/// The strip's geometry in points.
#[derive(Clone, Copy)]
struct Strip {
    width: f32,
    count: usize,
}

impl Strip {
    fn max_scroll(self) -> f32 {
        let gap = STRIDE - CARD.x;
        (SIDE * 2. + self.count as f32 * STRIDE - gap - self.width).max(0.)
    }

    fn card(self, index: usize, scroll: f32) -> Rect {
        let left = SIDE + index as f32 * STRIDE - scroll;
        Rect::from_min_size(pos2(left, TOP + 8.), CARD)
    }

    fn visible(self, scroll: f32) -> Range<usize> {
        let first = ((scroll - SIDE - CARD.x) / STRIDE).floor() + 1.;
        let end = ((scroll + self.width - SIDE) / STRIDE).ceil();
        let end = (end.max(0.) as usize).min(self.count);
        (first.max(0.) as usize).min(end)..end
    }

    /// The nearest scroll position that shows a whole card.
    fn reveal(self, index: usize, scroll: f32) -> f32 {
        let card = self.card(index, scroll);
        let right = self.width - SIDE;
        let shift = if card.left() < SIDE {
            card.left() - SIDE
        } else {
            (card.right() - right).max(0.)
        };
        (scroll + shift).clamp(0., self.max_scroll())
    }
}

pub(crate) fn time_ago(entry: &Entry) -> String {
    let elapsed = SystemTime::now().duration_since(SystemTime::from(entry.timestamp));
    match elapsed.unwrap_or_default().as_secs() {
        ..5 => tr("just now"),
        n @ 5..60 => tr_format("%ds ago", &[(n as i32).into()]),
        n @ 60..3600 => tr_format("%dm ago", &[((n / 60) as i32).into()]),
        n @ 3600..86400 => tr_format("%dh ago", &[((n / 3600) as i32).into()]),
        _ => entry.time_ago(),
    }
}

fn is_gif(entry: &Entry) -> bool {
    entry.file_extension.eq_ignore_ascii_case("gif")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    Copy,
    Save,
    Edit,
    Pin,
    Upload,
    Look,
    Ocr,
    Turn(Turn),
    OpenWith,
    Share,
    Delete,
}

fn menu_items() -> Vec<Item<Command>> {
    let mut items = vec![
        Item::new("Copy", "doc.on.doc", Command::Copy).key("Ctrl+C"),
        Item::new("Save As...", "square.and.arrow.down", Command::Save).key("Ctrl+S"),
        Item::separator(),
        Item::new("Open in Editor", "pencil", Command::Edit).key("Ctrl+E"),
        Item::new("Pin to Screen", "pin.fill", Command::Pin),
        Item::new("Upload", "icloud.and.arrow.up", Command::Upload),
        Item::new("Quick Look", "eye", Command::Look).key("Space"),
        Item::new("Run OCR & QR", "text.viewfinder", Command::Ocr),
        Item::separator(),
    ];
    items.extend(Turn::items(Command::Turn));
    items.extend([
        Item::separator(),
        Item::new("Open With", "arrow.up.right.square", Command::OpenWith),
        Item::new("Share", "square.and.arrow.up", Command::Share),
        Item::separator(),
        Item::new("Delete", "trash", Command::Delete).key("Delete"),
    ]);
    items
}

/// Previews by entry revision, loaded a few at a time and dropped when they
/// were not shown for the longest.
#[derive(Default)]
struct Previews {
    ready: HashMap<String, (Option<TextureHandle>, u64)>,
    loading: HashMap<String, Task<ColorImage>>,
    clock: u64,
}

fn preview_key(entry: &Entry) -> String {
    format!(
        "{}/{}",
        entry.id,
        entry.revision.as_deref().unwrap_or_default()
    )
}

impl Previews {
    fn receive(&mut self, ctx: &Context) {
        let ready = &mut self.ready;
        let clock = self.clock;
        self.loading.retain(|key, task| match task.poll() {
            None => true,
            Some(result) => {
                // Remember a damaged image too, or it would load forever.
                let texture = result
                    .ok()
                    .map(|image| ctx.load_texture("preview", image, TextureOptions::LINEAR));
                ready.insert(key.clone(), (texture, clock));
                false
            }
        });
        while self.ready.len() > PREVIEWS {
            let oldest = self.ready.iter().min_by_key(|(_, (_, used))| *used);
            let Some(key) = oldest.map(|(key, _)| key.clone()) else {
                break;
            };
            self.ready.remove(&key);
        }
        self.clock += 1;
    }

    fn want(&mut self, host: &Host, entry: &Entry, pixels: (u32, u32)) {
        let key = preview_key(entry);
        if let Some((_, used)) = self.ready.get_mut(&key) {
            *used = self.clock;
        } else if self.loading.len() < LOADERS && !self.loading.contains_key(&key) {
            let (history, id) = (host.history.clone(), entry.id.clone());
            let task =
                Task::start(move || Ok(picture::card(&history.preview(&id)?, pixels, false, true)));
            self.loading.insert(key, task);
        }
    }

    fn get(&self, entry: &Entry) -> Option<&TextureHandle> {
        self.ready.get(&preview_key(entry))?.0.as_ref()
    }
}

struct Panel {
    area: Region,
    backdrop_area: Option<Region>,
    backdrop: Option<native::Backdrop>,
    window: native::Window,
    pose: Pose,
    motion: Option<Motion>,
    leaving: bool,
    entries: Vec<Entry>,
    /// Indices into `entries` that pass the filter.
    shown: Vec<usize>,
    seen: Option<u64>,
    filter: Filter,
    selected: Option<usize>,
    scroll: f32,
    previews: Previews,
    was_active: bool,
    saving: Option<(Task<Flat>, String)>,
    /// The sheet, when it opened, and whether it has taken the focus.
    share: Option<(Share, Instant, bool)>,
}

impl Panel {
    fn new(area: Region) -> Self {
        Self {
            area,
            backdrop_area: None,
            backdrop: None,
            window: native::Window::new(WS_EX_TOOLWINDOW),
            pose: Pose {
                frame: above(area),
                alpha: 0.,
            },
            motion: None,
            leaving: false,
            entries: vec![],
            shown: vec![],
            seen: None,
            filter: Filter::All,
            selected: None,
            scroll: 0.,
            previews: Previews::default(),
            was_active: false,
            saving: None,
            share: None,
        }
    }

    fn reload(&mut self, host: &Host) -> Result<()> {
        if self.seen == Some(host.history_revision) {
            return Ok(());
        }
        self.seen = Some(host.history_revision);
        let selected = self
            .selected
            .and_then(|at| Some(self.entries[*self.shown.get(at)?].id.clone()));
        let at = self.selected;
        self.entries = host.history.list(host.prefs.by_edit())?;
        self.apply_filter();
        let same = self
            .shown
            .iter()
            .position(|&index| Some(&self.entries[index].id) == selected.as_ref());
        // After a deletion, the next entry takes the place of the last one.
        self.selected = same.or(at).map(|at| at.min(self.shown.len().max(1) - 1));
        if self.shown.is_empty() {
            self.selected = None;
        } else if self.selected.is_none() {
            self.selected = Some(0);
        }
        Ok(())
    }

    fn apply_filter(&mut self) {
        let accepts = |index: &usize| self.filter.accepts(&self.entries[*index].file_extension);
        self.shown = (0..self.entries.len()).filter(accepts).collect();
        self.selected = (!self.shown.is_empty()).then_some(0);
    }

    fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.scroll = 0.;
        self.apply_filter();
    }

    fn entry(&self) -> Option<Entry> {
        let index = *self.shown.get(self.selected?)?;
        self.entries.get(index).cloned()
    }

    fn leave(&mut self) {
        if !self.leaving {
            self.backdrop = None;
            self.leaving = true;
            let to = Pose {
                frame: above(self.area),
                alpha: 0.,
            };
            self.motion = Some(Motion::new(self.pose, to, 0.12, Curve::In));
        }
    }

    /// Runs a command on the selected entry. The pixels load in the background
    /// after the panel is gone.
    fn run(&mut self, command: Command, host: &mut Host) -> Result<Flow> {
        let Some(entry) = self.entry() else {
            return Ok(Flow::Keep);
        };
        let id = entry.id.clone();
        let history = host.history.clone();
        let load = move || Flat::load(&history, &id);
        let id = entry.id.clone();
        match command {
            Command::Copy if is_gif(&entry) => {
                // File consumers can open or move the delivered file after
                // retention has removed the original. Never expose the index's copy.
                if !host.isolated {
                    let path = scratch_entry(&host.history, &entry, &template(&host.prefs))?;
                    clipboard::copy_file(&path)?;
                    host.capture_sound();
                }
                self.leave();
                return Ok(Flow::Keep);
            }
            Command::Copy => {
                host.job(load, |host, flat| host.copy_image(&flat.image, flat.scale));
                self.leave();
                return Ok(Flow::Keep);
            }
            Command::Save => {
                let stem = winshot_storage::NameContext {
                    date: entry.timestamp.into(),
                    ..Default::default()
                }
                .filename(&template(&host.prefs));
                self.saving = Some((Task::start(load), stem));
                return Ok(Flow::Keep);
            }
            Command::Edit => host.post(crate::action::Request::Edit(id)),
            Command::Pin => {
                host.job(load, |host, flat| {
                    pin::open(host, Arc::new(flat.image), Some(flat.scale), None);
                    Ok(())
                });
            }
            // History uploads the displayed bitmap, including for GIFs. The
            // rest of an animation may contain frames the user never saw.
            Command::Upload => host.job(load, |host, flat| {
                host.try_upload_image(&flat.image, false).map(|_| ())
            }),
            Command::Look if is_gif(&entry) => {
                super::lightbox::open_gif(host, host.history.path(&id)?);
            }
            Command::Look => host.job(load, |host, flat| {
                super::lightbox::open(host, Arc::new(flat.image), flat.scale);
                Ok(())
            }),
            Command::Ocr => host.job(load, |host, flat| {
                host.ocr(flat.image, None);
                Ok(())
            }),
            Command::Turn(turn) => {
                turn_entry(host, id, turn);
                return Ok(Flow::Keep);
            }
            Command::OpenWith => {
                let (history, template) = (host.history.clone(), template(&host.prefs));
                host.job(
                    move || scratch_entry(&history, &entry, &template),
                    |_, path| native::open_with(std::ptr::null_mut(), &path),
                );
            }
            Command::Share => {
                let path = scratch_entry(&host.history, &entry, &template(&host.prefs))?;
                let share = platform::share::file(&path, host.current_hwnd)?;
                self.share = Some((share, Instant::now(), false));
                self.backdrop = None;
                self.window.click_through();
                self.pose.alpha = 0.;
                SHARING.set(true);
                return Ok(Flow::Keep);
            }
            Command::Delete => {
                host.remove_history_entry(&id)?;
                return Ok(Flow::Keep);
            }
        }
        Ok(Flow::Close)
    }

    fn keyboard(&mut self, ctx: &Context, strip: Strip) -> Option<Command> {
        let keys = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        ..
                    } => Some((*key, *modifiers)),
                    Event::Copy => Some((Key::C, i.modifiers)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        let mut command = None;
        for (key, modifiers) in keys {
            let ctrl = modifiers.matches_exact(egui::Modifiers::COMMAND);
            let last = self.shown.len().saturating_sub(1);
            let current = self.selected.unwrap_or(0);
            let mut select = None;
            match key {
                Key::C if ctrl => command = Some(Command::Copy),
                Key::S if ctrl => command = Some(Command::Save),
                Key::E if ctrl => command = Some(Command::Edit),
                Key::Enter => command = Some(Command::Copy),
                Key::Space if !ctrl => command = Some(Command::Look),
                Key::Delete | Key::Backspace => command = Some(Command::Delete),
                Key::Escape => self.leave(),
                Key::Tab => self.set_filter(self.filter.next(modifiers.shift)),
                Key::ArrowLeft => select = Some(current.saturating_sub(1)),
                Key::ArrowRight => select = Some(current + 1),
                Key::Home => select = Some(0),
                Key::End => select = Some(last),
                _ => {}
            }
            if let Some(index) = select
                && !self.shown.is_empty()
            {
                let index = index.min(last);
                self.selected = Some(index);
                self.scroll = strip.reveal(index, self.scroll);
            }
        }
        command
    }

    fn header(&mut self, ui: &mut egui::Ui, host: &mut Host) -> Flow {
        let bounds = ui.max_rect();
        let titles = Filter::ALL.map(|(filter, title)| (filter, tr(title)));
        let widths = titles.each_ref().map(|(_, title)| {
            let font = egui::FontId::proportional(13.);
            let galley = ui
                .painter()
                .layout_no_wrap(title.clone(), font, Color32::WHITE);
            galley.size().x + 32.
        });
        let total = widths.iter().sum::<f32>() + 12.;
        let mut left = bounds.center().x - total / 2.;
        for ((filter, title), width) in titles.into_iter().zip(widths) {
            let area = Rect::from_min_size(pos2(left, bounds.top() + 13.), vec2(width, 26.));
            left += width + 6.;
            let response = ui.interact(area, ui.id().with(filter as u8), Sense::CLICK);
            let active = self.filter == filter;
            let fill = if active {
                style::ACCENT
            } else {
                white(if response.hovered() { 0.16 } else { 0.1 })
            };
            ui.painter().rect_filled(area, 13, fill);
            let text = white(if active { 1. } else { 0.55 });
            centered(ui.painter(), &title, area, 13., text);
            if response.clicked() {
                self.set_filter(filter);
            }
        }
        let area = Rect::from_min_size(
            pos2(bounds.right() - SIDE - 26., bounds.top() + 11.),
            vec2(30., 30.),
        );
        let response = ui.interact(area, ui.id().with("clear"), Sense::CLICK);
        let tint = white(if response.hovered() { 0.85 } else { 0.45 });
        let glyph = Rect::from_center_size(area.center(), Vec2::splat(12.));
        symbol(ui, "trash", glyph, tint);
        if response.on_hover_text(tr("Clear History")).clicked() {
            self.backdrop = None;
            platform::hide(host.current_hwnd);
            host.later(clear_history);
            return Flow::Close;
        }
        Flow::Keep
    }

    fn paint_card(&self, ui: &egui::Ui, entry: &Entry, card: Rect, hovered: bool, selected: bool) {
        let painter = ui.painter();
        let lifted = hovered || selected;
        painter.rect_filled(card, 10, white(if lifted { 0.12 } else { 0.05 }));
        if lifted {
            let accent = style::ACCENT.gamma_multiply(0.7);
            painter.rect_stroke(card.shrink(1.), 9, (1.5, accent), StrokeKind::Middle);
        }
        let room = Rect::from_min_max(
            card.min + Vec2::splat(8.),
            pos2(card.right() - 8., card.bottom() - CAPTION),
        );
        if let Some(texture) = self.previews.get(entry) {
            let [w, h] = texture.size();
            let area = style::fit(room, (w as u32, h as u32));
            let radius = 6_f32.min(area.width() / 2.).min(area.height() / 2.);
            egui::Image::new((texture.id(), area.size()))
                .corner_radius(radius)
                .paint_at(ui, area);
            if hovered {
                painter.rect_filled(area, radius, super::black(0.35));
                let hint = tr("Click to copy · Drag to app");
                centered(painter, &hint, room, 10., white(0.9));
            }
        } else {
            painter.rect_filled(room, 6, white(0.03));
        }
        let text = format!("{} x {}  ·  {}", entry.width, entry.height, time_ago(entry));
        let caption = Rect::from_min_max(pos2(card.left(), card.bottom() - CAPTION), card.max);
        let tint = white(if lifted { 0.85 } else { 0.45 });
        centered(painter, &text, caption.shrink2(vec2(6., 0.)), 11., tint);
    }

    /// The cards. Returns a command for the selected one, or a card that is
    /// being dragged out.
    fn cards(&mut self, ui: &mut egui::Ui, host: &Host, strip: Strip) -> (Option<Command>, bool) {
        let ctx = ui.ctx().clone();
        let bounds = ui.max_rect();
        let clip = Rect::from_min_max(pos2(bounds.left(), bounds.top() + TOP), bounds.max);
        ui.set_clip_rect(clip);
        // Only the mouse selects by hovering. Cards that the arrow keys scroll
        // under a resting pointer don't.
        let (pointer_at, moved) = ctx.input(|i| {
            let moved = i.events.iter().any(|event| {
                matches!(
                    event,
                    Event::PointerMoved(_) | Event::PointerButton { .. } | Event::MouseWheel { .. }
                )
            });
            (i.pointer.hover_pos().filter(|at| clip.contains(*at)), moved)
        });
        let visible = strip.visible(self.scroll);
        let (mut command, mut drag) = (None, false);
        for at in visible.clone() {
            let card = strip.card(at, self.scroll).translate(bounds.min.to_vec2());
            let entry = &self.entries[self.shown[at]];
            let response = ui
                .interact(card, ui.id().with(&entry.id), pointer())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hovered = pointer_at.is_some_and(|pointer| card.contains(pointer));
            if hovered && moved {
                self.selected = Some(at);
            }
            if response.clicked() {
                self.selected = Some(at);
                command = Some(Command::Copy);
            } else if response.dragged_by(PointerButton::Primary)
                && response
                    .total_drag_delta()
                    .is_some_and(|by| by.length() >= 4.)
            {
                self.selected = Some(at);
                drag = true;
            } else if response.secondary_clicked() {
                self.selected = Some(at);
                command = native::menu(host.current_hwnd, &menu_items());
            }
            self.paint_card(ui, entry, card, hovered, self.selected == Some(at));
        }
        // The visible previews first, then those a little further along.
        let ppp = ctx.pixels_per_point();
        let pixels = (
            ((CARD.x - 16.) * ppp).round() as u32,
            ((CARD.y - 8. - CAPTION) * ppp).round() as u32,
        );
        let after = visible.end..(visible.end + LOOKAHEAD).min(strip.count);
        let before = visible.start.saturating_sub(LOOKAHEAD)..visible.start;
        for at in visible.chain(after).chain(before) {
            let entry = &self.entries[self.shown[at]];
            self.previews.want(host, entry, pixels);
        }
        if !self.previews.loading.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }

        if self.scroll > 0. {
            let area = Rect::from_min_size(clip.min, vec2(30., clip.height()));
            fade(ui.painter(), area, FILL, Color32::TRANSPARENT);
        }
        if self.scroll < strip.max_scroll() {
            let min = pos2(clip.right() - 30., clip.top());
            let area = Rect::from_min_size(min, vec2(30., clip.height()));
            fade(ui.painter(), area, Color32::TRANSPARENT, FILL);
        }
        (command, drag)
    }

    /// Whether the panel can go after the share sheet has asked for its file.
    fn sharing(&mut self, active: bool) -> Option<Flow> {
        let (_, since, left) = self.share.as_mut()?;
        *left |= !active;
        let done = (*left && active) || since.elapsed() >= Duration::from_secs(30);
        Some(if done { Flow::Close } else { Flow::Keep })
    }
}

fn fade(painter: &egui::Painter, area: Rect, left: Color32, right: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(area.left_top(), left);
    mesh.colored_vertex(area.right_top(), right);
    mesh.colored_vertex(area.left_bottom(), left);
    mesh.colored_vertex(area.right_bottom(), right);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 1, 3);
    painter.add(mesh);
}

fn clear_history(host: &mut Host) -> Result<()> {
    if platform::confirm_clear_history(host.current_hwnd) {
        host.clear_history();
    }
    Ok(())
}

impl View for Panel {
    fn layout(&self) -> Layout {
        let title = tr("Show History Panel");
        let mut layout = Layout::float(Role::History, title, self.pose.frame, true).excluded();
        layout.builder = layout.builder.with_drag_and_drop(false);
        layout
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        let hwnd = host.current_hwnd;
        if !host.isolated
            && !hwnd.is_null()
            && let Some(area) = self.backdrop_area.take()
        {
            self.backdrop = Some(native::Backdrop::new(hwnd, area)?);
        }
        let active = native::focused(hwnd);
        if let Some(flow) = self.sharing(active) {
            self.window
                .sync(hwnd, self.pose.frame, self.pose.alpha, DWMWCP_ROUND);
            return Ok(flow);
        }
        // Text input is off here, so Space and Tab belong to the panel.
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        if self.motion.is_none() && !self.was_active && !self.leaving {
            let to = Pose {
                frame: self.area,
                alpha: 1.,
            };
            if self.pose != to {
                self.motion = Some(Motion::new(self.pose, to, 0.12, Curve::Out));
            }
        }
        if active {
            self.was_active = true;
        } else if self.was_active && self.saving.is_none() {
            self.leave();
        }
        if let Err(error) = self.reload(host) {
            host.show_error(error);
        }

        let ready = self.saving.as_ref().and_then(|(task, _)| task.poll());
        if let Some(result) = ready {
            let (_, stem) = self.saving.take().unwrap();
            if let Some(backdrop) = &self.backdrop {
                backdrop.set_visible(false);
            }
            let saved = result.and_then(|flat| {
                native::below_dialog(hwnd, || {
                    host.save_image_named(&flat.image, flat.scale, true, Some(&stem))
                })
            });
            if let Some(backdrop) = &self.backdrop {
                backdrop.set_visible(true);
            }
            // The dialog had the focus. Coming back must not close the panel.
            platform::focus(hwnd);
            self.was_active = false;
            saved?;
        } else if self.saving.is_some() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }

        self.previews.receive(ctx);
        let strip = Strip {
            width: ctx.content_rect().width(),
            count: self.shown.len(),
        };
        let wheel = ctx.input(|i| {
            let steps = i.events.iter().filter_map(|event| match event {
                Event::MouseWheel { unit, delta, .. } => Some(pin::notches(*unit, *delta)),
                _ => None,
            });
            steps.map(|step| step.x + step.y).sum::<f32>()
        });
        self.scroll = (self.scroll - wheel * 80.).clamp(0., strip.max_scroll());
        let mut command = None;
        if !self.leaving {
            command = self.keyboard(ctx, strip);
        }
        // The keys may have changed the filter.
        let strip = Strip {
            count: self.shown.len(),
            ..strip
        };

        let shown = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(FILL))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                let empty = ui.interact(bounds, ui.id().with("panel"), Sense::CLICK);
                let radius = if self.window.rounded { 8 } else { 0 };
                let mut flow = self.header(ui, host);
                let strip = Strip {
                    count: self.shown.len(),
                    ..strip
                };
                self.scroll = self.scroll.min(strip.max_scroll());
                let painter = ui.painter().clone();
                if self.shown.is_empty() {
                    let area =
                        Rect::from_min_max(pos2(bounds.left(), bounds.top() + TOP), bounds.max);
                    centered(ui.painter(), &tr("No captures yet"), area, 14., white(0.3));
                }
                let (chosen, drag) = self.cards(ui, host, strip);
                painter.rect_stroke(bounds, radius, (1., white(0.08)), StrokeKind::Inside);
                if empty.clicked() {
                    self.leave();
                }
                if self.leaving {
                    return Ok((None, flow));
                }
                if drag && let Some(entry) = self.entry() {
                    let path = scratch_entry(&host.history, &entry, &template(&host.prefs))?;
                    // The panel would cover the place to drop it.
                    platform::hide(hwnd);
                    self.backdrop = None;
                    flow = Flow::Close;
                    if let Err(error) = native::drag_file(hwnd, &path) {
                        host.show_error(error);
                    }
                }
                anyhow::Ok((chosen, flow))
            });
        let (chosen, flow) = shown.inner?;
        if flow == Flow::Close {
            return Ok(flow);
        }
        if let Some(command) = chosen.or(command)
            && self.run(command, host)? == Flow::Close
        {
            return Ok(Flow::Close);
        }

        if let Some(motion) = &self.motion {
            let (pose, done) = motion.at(Instant::now());
            self.pose = pose;
            if done {
                self.motion = None;
                if self.leaving {
                    return Ok(Flow::Close);
                }
            } else {
                ctx.request_repaint();
            }
        }
        self.window
            .sync(hwnd, self.pose.frame, self.pose.alpha, DWMWCP_ROUND);
        Ok(Flow::Keep)
    }

    fn finish(&mut self, _: &mut Host) {
        if self.share.is_some() {
            SHARING.set(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing;
    use super::*;

    #[test]
    fn panel_is_centered_below_the_top() {
        let bounds = Region::new(-1920, -200, 1920, 1080);
        let work = Region::new(-1920, -160, 1920, 1040);
        let area = panel_area(bounds, work, 1.);
        assert_eq!(area, Region::new(-1560, -160, 1200, 240));
        let area = panel_area(bounds, work, 2.);
        assert_eq!(area, Region::new(-1880, -160, 1840, 480));
        assert_eq!(above(area).bottom(), area.y);
    }

    #[test]
    fn filters() {
        assert!(Filter::All.accepts("gif") && Filter::All.accepts("png"));
        assert!(Filter::Screenshots.accepts("webp") && !Filter::Screenshots.accepts("GIF"));
        assert!(Filter::Gifs.accepts("GIF") && !Filter::Gifs.accepts("png"));
        assert_eq!(Filter::Gifs.next(false), Filter::All);
        assert_eq!(Filter::All.next(true), Filter::Gifs);
    }

    #[test]
    fn strip_scrolls_to_its_ends() {
        let strip = Strip {
            width: 1000.,
            count: 10,
        };
        let end = strip.max_scroll();
        assert_eq!(strip.card(9, end).right(), 1000. - SIDE);
        assert_eq!(Strip { count: 2, ..strip }.max_scroll(), 0.);
        assert_eq!(Strip { count: 0, ..strip }.max_scroll(), 0.);
        assert_eq!(strip.reveal(9, 0.), end);
        assert_eq!(strip.reveal(0, end), 0.);
        assert_eq!(strip.reveal(1, 0.), 0.);
    }

    #[test]
    fn only_cards_on_screen_are_visible() {
        let strip = Strip {
            width: 1000.,
            count: 10,
        };
        for scroll in [0., 23., 24., 224., 225., 700., strip.max_scroll()] {
            let visible = strip.visible(scroll);
            for index in 0..strip.count {
                let card = strip.card(index, scroll);
                let on_screen = card.right() > 0. && card.left() < strip.width;
                assert_eq!(visible.contains(&index), on_screen, "{index} at {scroll}");
            }
        }
        assert_eq!(Strip { count: 0, ..strip }.visible(0.), 0..0);
    }

    /// Three captures, the oldest 10 pixels wide.
    fn panel() -> (tempfile::TempDir, Host, Panel) {
        let (folder, host) = testing::host();
        for width in [10, 20, 30] {
            testing::save(&host, width);
        }
        (folder, host, Panel::new(Region::new(0, 0, 1000, 240)))
    }

    fn widths(panel: &Panel) -> Vec<u32> {
        let shown = panel.shown.iter();
        shown.map(|&index| panel.entries[index].width).collect()
    }

    #[test]
    fn history_copy_save_and_edit_require_exact_control_modifiers() {
        let ctx = Context::default();
        let mut panel = Panel::new(Region::new(0, 0, 1000, 240));
        let ctrl = egui::Modifiers::COMMAND | egui::Modifiers::CTRL;
        let run = |panel: &mut Panel, input| {
            let mut command = None;
            let _ = ctx.run(input, |ctx| {
                command = panel.keyboard(
                    ctx,
                    Strip {
                        width: 1000.,
                        count: 0,
                    },
                );
            });
            command
        };
        for extra in [
            egui::Modifiers::NONE,
            egui::Modifiers::SHIFT,
            egui::Modifiers::ALT,
        ] {
            let modifiers = ctrl | extra;
            let expected = |command| extra.is_none().then_some(command);
            assert_eq!(
                run(
                    &mut panel,
                    egui::RawInput {
                        modifiers,
                        events: vec![Event::Copy],
                        ..Default::default()
                    }
                ),
                expected(Command::Copy)
            );
            for (key, command) in [
                (Key::C, Command::Copy),
                (Key::S, Command::Save),
                (Key::E, Command::Edit),
            ] {
                let event = Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                };
                assert_eq!(
                    run(
                        &mut panel,
                        egui::RawInput {
                            events: vec![event],
                            ..Default::default()
                        }
                    ),
                    expected(command)
                );
            }
        }
        for (key, modifiers, expected) in [
            (Key::Insert, ctrl, None),
            (Key::Insert, egui::Modifiers::SHIFT, None),
            (Key::Delete, egui::Modifiers::SHIFT, Some(Command::Delete)),
            (Key::V, ctrl | egui::Modifiers::ALT, None),
        ] {
            let input = egui::RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: Some(key),
                    modifiers,
                    pressed: true,
                    repeat: false,
                }],
                ..Default::default()
            };
            assert_eq!(run(&mut panel, input), expected);
        }
    }

    #[test]
    fn history_upload_loads_one_rendered_bitmap_even_for_a_multiframe_gif() {
        let (_folder, host) = testing::host();
        let root = host.paths.data.join("History");
        let id = "d82e1431-0b7d-490c-8422-2ea8e70f178d";
        let path = root.join(format!("{id}.gif"));
        let mut gif =
            image::codecs::gif::GifEncoder::new(std::fs::File::create_new(&path).unwrap());
        for pixel in [[240, 10, 10, 255], [10, 10, 240, 255]] {
            gif.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                4,
                4,
                image::Rgba(pixel),
            )))
            .unwrap();
        }
        drop(gif);
        let index =
            serde_json::json!([{"id":id,"fileExtension":"gif","pixelWidth":4,"pixelHeight":4}]);
        std::fs::write(root.join("index.json"), index.to_string()).unwrap();
        let entry = host.history.list(true).unwrap().remove(0);
        assert!(is_gif(&entry));
        let flat = Flat::load(&host.history, &entry.id).unwrap();
        assert_eq!(flat.image.dimensions(), (4, 4));
        assert!(
            flat.image
                .pixels()
                .all(|pixel| pixel.0 == [240, 10, 10, 255])
        );
    }

    #[test]
    fn keys_select_and_delete() {
        let (_folder, mut host, mut panel) = panel();
        let mut ui = testing::Ui::new(1000., 240.);
        assert_eq!(ui.frame(&mut panel, &mut host), Flow::Keep);
        assert_eq!(
            (widths(&panel), panel.selected),
            (vec![30, 20, 10], Some(0))
        );
        ui.key(&mut panel, &mut host, Key::ArrowRight);
        assert_eq!(panel.selected, Some(1));
        ui.key(&mut panel, &mut host, Key::Delete);
        ui.frame(&mut panel, &mut host);
        assert_eq!((widths(&panel), panel.selected), (vec![30, 10], Some(1)));
        // The selection stays on its capture when a new one arrives.
        testing::save(&host, 40);
        host.history_revision += 1;
        ui.frame(&mut panel, &mut host);
        assert_eq!(
            (widths(&panel), panel.selected),
            (vec![40, 30, 10], Some(2))
        );
        ui.key(&mut panel, &mut host, Key::Tab);
        ui.key(&mut panel, &mut host, Key::Tab);
        assert_eq!((panel.filter, panel.selected), (Filter::Gifs, None));
        assert_eq!(ui.key(&mut panel, &mut host, Key::Delete), Flow::Keep);
        assert_eq!(host.history.list(true).unwrap().len(), 3);
    }

    #[test]
    fn hovering_selects_until_a_key_does() {
        let (_folder, mut host, mut panel) = panel();
        let mut ui = testing::Ui::new(1000., 240.);
        let pointer = pos2(SIDE + STRIDE + 50., 130.);
        ui.run(&mut panel, &mut host, vec![Event::PointerMoved(pointer)]);
        assert_eq!(panel.selected, Some(1));
        ui.key(&mut panel, &mut host, Key::ArrowRight);
        ui.frame(&mut panel, &mut host);
        assert_eq!(panel.selected, Some(2));
        ui.run(&mut panel, &mut host, vec![Event::PointerMoved(pointer)]);
        assert_eq!(panel.selected, Some(1));
    }

    #[test]
    fn a_click_copies_and_closes() {
        let (_folder, mut host, mut panel) = panel();
        let mut ui = testing::Ui::new(1000., 240.);
        ui.frame(&mut panel, &mut host);
        ui.click(&mut panel, &mut host, pos2(SIDE + STRIDE + 50., 130.));
        assert_eq!(panel.selected, Some(1));
        assert!(panel.leaving);
        std::thread::sleep(Duration::from_millis(130));
        assert_eq!(ui.frame(&mut panel, &mut host), Flow::Close);
    }

    #[test]
    fn empty_space_only_closes() {
        let (_folder, mut host, mut panel) = panel();
        let mut ui = testing::Ui::new(1000., 240.);
        ui.frame(&mut panel, &mut host);
        ui.click(&mut panel, &mut host, pos2(900., 200.));
        assert!(panel.leaving && panel.selected == Some(0));
    }

    #[test]
    fn menu_symbols_exist() {
        for item in menu_items().iter().filter(|item| item.command.is_some()) {
            assert!(winshot_resources::has_icon(item.symbol), "{}", item.symbol);
        }
    }
}
