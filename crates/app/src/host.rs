//! A Win32 tray thread owns the hotkeys. The UI thread waits on a channel
//! while idle. A rendering device exists only while there are actual views.
use crate::{
    action::Request,
    platform::{
        self,
        desktop::Region,
        tray::{MenuState, Tray},
    },
    preferences::{Paths, Prefs},
    style,
};
use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{self, ViewportBuilder};
mod administrator;
pub(crate) mod device;
pub(crate) mod raster;
mod windows;
use windows::Wake;
use winit::event_loop::{EventLoop, EventLoopProxy};

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use winshot_resources::select_language;
use winshot_storage::History;
use winshot_upload::{FileSecretStore, Uploader};

pub const VERSION: &str = env!("WINSHOT_VERSION");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Overlay,
    Countdown,
    Editor,
    Studio,
    History,
    Settings,
    Recording,
    Scroll,
    ScrollPreview,
    Pin,
    Preview,
    Progress,
    UploadToast,
    OcrResult,
    Result,
    Update,
    Notice,
}

#[derive(Clone)]
pub struct Layout {
    pub role: Role,
    pub title: String,
    pub builder: ViewportBuilder,
    pub placement: Option<Region>,
    pub active: bool,
    pub exclude: bool,
}
impl Layout {
    pub fn window(role: Role, title: impl Into<String>, w: f32, h: f32) -> Self {
        let title = title.into();
        let builder = ViewportBuilder::default()
            .with_title(&title)
            .with_icon(style::app_icon())
            .with_inner_size([w, h])
            .with_min_inner_size([w.min(540.), h.min(360.)])
            .with_active(true);
        Self {
            role,
            title,
            builder,
            placement: None,
            active: true,
            exclude: false,
        }
    }
    pub fn float(role: Role, title: impl Into<String>, bounds: Region, active: bool) -> Self {
        let mut view = Self::window(role, title, bounds.w as f32, bounds.h as f32);
        let scale = platform::desktop::monitor(bounds.center()).scale;
        view.builder = view
            .builder
            .with_inner_size([bounds.w as f32 / scale, bounds.h as f32 / scale])
            .with_min_inner_size([1., 1.])
            .with_position([bounds.x as f32 / scale, bounds.y as f32 / scale])
            .with_always_on_top()
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_active(active);
        view.placement = Some(bounds);
        view.active = active;
        view
    }
    pub fn excluded(mut self) -> Self {
        self.exclude = true;
        self
    }
}

#[derive(PartialEq, Eq, Debug, Copy, Clone)]
pub enum Flow {
    Keep,
    Close,
}
pub trait View {
    fn layout(&self) -> Layout;
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow>;
    fn close(&mut self, _host: &mut Host) -> bool {
        true
    }
    fn can_quit(&self) -> bool {
        true
    }
    fn pending_writes(&self) -> bool {
        false
    }
    fn poll_write(&mut self, _host: &mut Host) -> Result<Flow> {
        Ok(Flow::Keep)
    }
    fn accepts_drop(&mut self, _path: &Path) -> bool {
        true
    }
    fn needs_shutdown_wait(&self) -> bool {
        !self.can_quit()
    }
    fn restored_after_capture(&mut self) {}
    fn first_presented(&mut self) {}
    fn preferences_changed(&mut self, _prefs: &Prefs) {}
    fn edits(&self, _file: Option<&Path>, _history: Option<&str>) -> bool {
        false
    }
    fn finish(&mut self, _host: &mut Host) {}
}

struct Panel {
    uid: u64,
    spec: Layout,
    view: Option<Box<dyn View>>,
    hwnd: HWND,

    closing: bool,
    hidden: bool,
}

type Completion = Box<dyn FnOnce(&mut Host) -> Result<()> + Send>;
#[derive(Clone)]
struct Bus {
    tx: Sender<Completion>,
    ui_thread: u32,
    current: Arc<Mutex<Option<EventLoopProxy<Wake>>>>,
}
impl Bus {
    fn send(&self, work: impl FnOnce(&mut Host) -> Result<()> + Send + 'static) {
        if self.tx.send(Box::new(work)).is_ok() {
            let ctx = self.current.lock().unwrap().clone();
            if let Some(proxy) = ctx {
                let _ = proxy.send_event(Wake::Inbox);
            } else {
                platform::wake(self.ui_thread);
            }
        }
    }
}

pub struct Host {
    pub admin: administrator::Admin,
    pub paths: Paths,
    pub prefs: Prefs,
    saved: Prefs,
    save_at: Option<Instant>,
    pub history: History,
    pub(crate) history_queue: crate::history_queue::HistoryQueue,
    pub history_revision: u64,
    pub uploader: Uploader,
    pub suspended: bool,
    pub stop_requested: bool,
    pub(crate) recording_start: Option<winshot_recording::StartCancellation>,
    pub(crate) device_timing: Option<winshot_vision::DeviceTiming>,
    pub update_busy: bool,
    pub pending_update: Option<winshot_update::PreparedUpdate>,
    pub(crate) restart_requested: bool,
    pub(crate) settings_session: crate::settings::Session,
    pub current_hwnd: HWND,
    pub isolated: bool,
    tray: Option<Tray>,
    bus: Bus,
    inbox: Receiver<Completion>,
    panels: Vec<Panel>,
    event_loop: Option<EventLoop<Wake>>,
    pub gpu: device::Shared,
    next_id: u64,
    jobs: usize,
    quitting: bool,
    quit_after_writes: bool,
    armed: bool,
    pub(crate) update_schedule: crate::operations::Schedule,
}

impl Host {
    pub fn create(paths: Paths, prefs: Prefs, isolated: bool) -> Result<Self> {
        let mut prefs = prefs;
        let saved = prefs.clone();
        crate::settings::migrate(&mut prefs);
        select_language(prefs.language());
        let history = History::open(paths.data.join("History"))?;
        let (tx, inbox) = unbounded();
        let bus = Bus {
            tx,
            ui_thread: platform::thread_id(),
            current: Default::default(),
        };
        let uploader = Uploader::new(Arc::new(FileSecretStore::new(
            paths.settings.with_file_name("credentials.json"),
        )));
        let mut host = Self {
            admin: administrator::Admin::new(&prefs, isolated),
            paths,
            saved,
            prefs,
            history,
            history_queue: Default::default(),
            history_revision: 0,
            uploader,
            isolated,
            suspended: false,
            stop_requested: false,
            recording_start: None,
            device_timing: None,
            update_busy: false,
            pending_update: None,
            restart_requested: false,
            settings_session: Default::default(),
            current_hwnd: std::ptr::null_mut(),
            tray: None,
            bus,
            inbox,
            panels: vec![],
            event_loop: None,
            gpu: Default::default(),
            next_id: 1,
            jobs: 0,
            quitting: false,
            quit_after_writes: false,
            armed: false,
            save_at: None,
            update_schedule: Default::default(),
        };
        // A changed retention setting can also arrive from a backup or an
        // older build. Enforce it before the next capture, in queue order.
        let limit = host.prefs.limit();
        let by_edit = host.prefs.by_edit();
        if limit != usize::MAX
            && host
                .history
                .list(by_edit)
                .is_ok_and(|rows| rows.len() > limit)
        {
            host.prune_history(limit, by_edit);
        }
        Ok(host)
    }
    fn menu(&self) -> MenuState {
        MenuState {
            prefs: self.prefs.clone(),
            recording: self.has(Role::Recording),
            history: Some(self.history.clone()),
            suspended: self.suspended,
        }
    }
    pub fn refresh(&self) {
        if let Some(tray) = &self.tray {
            tray.refresh(self.menu());
        }
    }
    pub fn history_changed(&mut self) {
        self.history_revision += 1;
        self.refresh();
    }
    pub fn suspend(&mut self, value: bool) {
        if self.suspended != value {
            self.suspended = value;
            self.refresh();
        }
    }
    pub fn has(&self, role: Role) -> bool {
        self.panels
            .iter()
            .any(|w| w.spec.role == role && !w.closing)
    }
    pub fn focus_editor(&self, file: Option<&Path>, history: Option<&str>) -> bool {
        if file.is_none() && history.is_none() {
            return false;
        }
        // During View::show the caller is detached from this collection.
        // Only another editor can match a Save As destination.
        for panel in &self.panels {
            if !panel.closing && panel.view.as_ref().is_some_and(|v| v.edits(file, history)) {
                if !self.isolated {
                    platform::focus(panel.hwnd);
                }
                return true;
            }
        }
        false
    }
    /// The editor just opened for an entry, or the newest detached editor
    /// when opening an unsaved or recovered capture.
    pub(crate) fn editor_uid(&self, history: Option<&str>) -> Option<u64> {
        let mut editors = self
            .panels
            .iter()
            .rev()
            .filter(|w| w.spec.role == Role::Editor && !w.closing);
        if let Some(id) = history
            && let Some(panel) = editors
                .clone()
                .find(|w| w.view.as_ref().is_some_and(|v| v.edits(None, Some(id))))
        {
            return Some(panel.uid);
        }
        editors.next().map(|w| w.uid)
    }
    pub(crate) fn editor_is_open(&self, uid: u64) -> bool {
        self.panels
            .iter()
            .any(|w| w.uid == uid && w.spec.role == Role::Editor && !w.closing)
    }
    pub fn dismiss(&mut self, role: Role) {
        for w in &mut self.panels {
            if w.spec.role == role {
                w.closing = true;
            }
        }
    }
    pub fn open(&mut self, view: impl View + 'static) {
        let spec = view.layout();
        if matches!(
            spec.role,
            Role::Settings
                | Role::History
                | Role::Update
                | Role::Recording
                | Role::Scroll
                | Role::Overlay
                | Role::Countdown
        ) && let Some(w) = self
            .panels
            .iter()
            .find(|w| w.spec.role == spec.role && !w.closing)
        {
            platform::focus(w.hwnd);
            return;
        }
        if spec.role == Role::Preview && !self.prefs.flag("thumbnailStacking", true) {
            self.dismiss(Role::Preview);
        }
        self.next_id += 1;
        self.panels.push(Panel {
            uid: self.next_id,
            spec,
            view: Some(Box::new(view)),
            hwnd: std::ptr::null_mut(),
            closing: false,
            hidden: false,
        });
    }
    pub fn post(&self, request: Request) {
        self.bus.send(move |app| app.request(request));
    }
    pub fn later(&self, f: impl FnOnce(&mut Host) -> Result<()> + Send + 'static) {
        self.bus.send(f);
    }
    pub fn job<T: Send + 'static>(
        &mut self,
        task: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Host, T) -> Result<()> + Send + 'static,
    ) {
        std::thread::spawn(self.prepare_job(task, done));
    }
    pub(crate) fn prepare_job<T: Send + 'static>(
        &mut self,
        task: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Host, T) -> Result<()> + Send + 'static,
    ) -> impl FnOnce() + Send + 'static {
        let bus = self.bus.clone();
        self.jobs += 1;
        move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
                .unwrap_or_else(|_| Err(anyhow!("A background operation stopped unexpectedly.")));
            bus.send(move |app| {
                app.jobs -= 1;
                done(app, result?)
            });
        }
    }
    pub(crate) fn stash_capture_windows(&mut self, previous: HWND, layer: bool) {
        let external = !platform::owned_window(previous);
        for window in self.panels.iter_mut().rev() {
            let stash = if layer {
                window.hwnd == self.current_hwnd
            } else {
                window.spec.role == Role::Preview
                    || (external
                        && window.spec.placement.is_none()
                        && !matches!(window.spec.role, Role::OcrResult | Role::Result)
                        && window.spec.builder.taskbar != Some(false))
            };
            if stash && !window.closing && !window.hidden {
                window.hidden = platform::hide_for_capture(window.hwnd);
            }
        }
    }

    pub(crate) fn restore_capture_windows(&mut self) {
        for window in &mut self.panels {
            if window.hidden {
                if !window.closing {
                    platform::set_capture_visibility(window.hwnd, true);
                    if let Some(view) = window.view.as_mut() {
                        view.restored_after_capture();
                    }
                }
                window.hidden = false;
            }
        }
    }
    #[track_caller]
    pub fn show_error(&mut self, err: anyhow::Error) {
        if self.isolated {
            eprintln!("{err:#}");
            return;
        }
        crate::diagnostics::error("An operation failed", &err);
        if self.quitting {
            platform::error(&format!("{err:#}"));
        } else {
            self.place_notice(format!("{err:#}"), true);
        }
    }
    #[track_caller]
    pub fn notice(&mut self, text: String, is_error: bool) {
        if is_error && !self.isolated {
            let at = std::panic::Location::caller();
            log::error!(target: "winshot_diagnostics", "Error shown at {}:{}", at.file(), at.line());
        }
        self.place_notice(text, is_error);
    }
    fn place_notice(&mut self, text: String, is_error: bool) {
        self.dismiss(Role::Notice);
        self.open(Notice {
            text,
            is_error,
            since: Instant::now(),
        });
    }
    pub fn preferences_changed(&mut self) {
        if self.save_at.is_none() && self.prefs != self.saved {
            self.save_at = Some(Instant::now() + Duration::from_millis(180));
        }
    }
    fn flush(&mut self) -> Result<()> {
        self.save_at = None;
        if self.saved == self.prefs {
            return Ok(());
        }
        self.prefs.save(&self.paths.settings)?;
        if !self.isolated
            && self.saved.as_json().get("hardwareVideoEncoderBlocklist")
                != self.prefs.as_json().get("hardwareVideoEncoderBlocklist")
        {
            crate::encoder_crashes::apply(&self.prefs);
        }
        if self.saved.language() != self.prefs.language() {
            select_language(self.prefs.language());
        }
        for panel in &mut self.panels {
            if let Some(view) = panel.view.as_mut() {
                view.preferences_changed(&self.prefs);
            }
        }
        if let Some(proxy) = self.bus.current.lock().unwrap().as_ref() {
            let _ = proxy.send_event(Wake::Inbox);
        }
        self.saved = self.prefs.clone();
        self.refresh();
        Ok(())
    }
    fn writing(&self) -> bool {
        self.panels
            .iter()
            .any(|p| !p.closing && p.view.as_ref().is_some_and(|v| v.pending_writes()))
    }

    fn cancel_quit(&mut self) {
        self.quit_after_writes = false;
        self.pending_update = None;
        self.restart_requested = false;
    }

    // Save acknowledgements must also reach minimized editors and editors
    // hidden by a capture. Neither can rely on a redraw to finish the save.
    fn poll_writes(&mut self) {
        for i in 0..self.panels.len() {
            if self.panels[i].closing
                || !self.panels[i]
                    .view
                    .as_ref()
                    .is_some_and(|v| v.pending_writes())
            {
                continue;
            }
            let mut view = self.panels[i].view.take().unwrap();
            let owner = std::mem::replace(&mut self.current_hwnd, self.panels[i].hwnd);
            let result = view.poll_write(self);
            self.current_hwnd = owner;
            self.panels[i].view = Some(view);
            match result {
                Ok(Flow::Close) => self.panels[i].closing = true,
                Ok(Flow::Keep) => {}
                Err(err) => {
                    if self.quit_after_writes {
                        self.cancel_quit();
                    }
                    self.show_error(err);
                }
            }
        }
        if self.quit_after_writes && !self.writing() {
            self.quit_after_writes = false;
            self.quit();
        }
    }

    pub fn quit(&mut self) {
        if self.quitting {
            return;
        }
        if self.writing() {
            self.quit_after_writes = true;
            return;
        }
        // Run each editor's usual save flow. A cancelled save or a failed
        // Studio sidecar write leaves every open window available for retry.
        if !self.isolated {
            for i in 0..self.panels.len() {
                if self.panels[i].closing
                    || self.panels[i].view.as_ref().is_none_or(|v| v.can_quit())
                {
                    continue;
                }
                let mut view = self.panels[i].view.take().unwrap();
                let owner = std::mem::replace(&mut self.current_hwnd, self.panels[i].hwnd);
                platform::focus(self.current_hwnd);
                let close = view.close(self);
                self.current_hwnd = owner;
                self.panels[i].view = Some(view);
                if !close {
                    if self.writing() {
                        self.quit_after_writes = true;
                    } else {
                        self.cancel_quit();
                    }
                    return;
                }
            }
        }
        self.quitting = true;
        self.stop_recording();
        for p in &mut self.panels {
            if !matches!(p.spec.role, Role::Recording | Role::Progress) {
                p.closing = true;
            }
        }
    }
    fn closed(&self) -> bool {
        self.quitting && self.jobs == 0 && self.panels.is_empty()
    }
    fn receive(&mut self, f: Completion) {
        if let Err(e) = f(self) {
            self.show_error(e);
        }
    }
    fn cleanup(&mut self) {
        let mut pos = 0;
        while pos < self.panels.len() {
            if self.panels[pos].closing {
                let mut panel = self.panels.remove(pos);
                if let Some(mut view) = panel.view.take() {
                    view.finish(self);
                }
                if matches!(
                    panel.spec.role,
                    Role::Overlay | Role::Countdown | Role::Scroll
                ) && ![
                    Role::Overlay,
                    Role::Countdown,
                    Role::Scroll,
                    Role::Recording,
                ]
                .into_iter()
                .any(|role| self.has(role))
                {
                    self.restore_capture_windows();
                }
                if panel.spec.role == Role::Recording {
                    self.stop_requested = false;
                    self.recording_start = None;
                    self.refresh();
                    self.restore_capture_windows();
                }
            } else {
                pos += 1;
            }
        }
        if self.quitting {
            self.panels
                .retain(|p| matches!(p.spec.role, Role::Progress | Role::Recording));
        }
    }
    pub fn capture_busy(&self) -> bool {
        self.quitting
            || [
                Role::Overlay,
                Role::Countdown,
                Role::Recording,
                Role::Scroll,
            ]
            .into_iter()
            .any(|r| self.has(r))
    }
    pub fn is_quitting(&self) -> bool {
        self.quitting
    }
    pub fn installed(&self) -> bool {
        self.armed
    }

    fn needs_shutdown_wait(&self) -> bool {
        self.history_queue.has_pending_saves()
            || self
                .panels
                .iter()
                .any(|p| !p.closing && p.view.as_ref().is_some_and(|v| v.needs_shutdown_wait()))
    }

    pub(crate) fn tick(&mut self) {
        for _ in 0..32 {
            let Ok(next) = self.inbox.try_recv() else {
                break;
            };
            self.receive(next);
        }
        self.poll_writes();
        self.cleanup();
        if let Some(timing) = &self.device_timing {
            timing
                .set_busy(self.capture_busy() || self.recording_start.is_some() || self.jobs != 0);
        }
        if let Some(tray) = &self.tray {
            tray.protect_pending_work(self.needs_shutdown_wait());
        }
        self.preferences_changed();
        if (self.panels.is_empty() || self.save_at.is_some_and(|t| Instant::now() >= t))
            && let Err(e) = self.flush()
        {
            self.save_at = Some(Instant::now() + Duration::from_secs(10));
            self.show_error(e);
        }
        if self.armed && !self.quitting && !self.isolated {
            self.schedule_updates();
        }
    }
    fn run(&mut self) -> Result<()> {
        self.gpu.prepare();
        if !self.isolated {
            self.device_timing = Some(winshot_vision::DeviceTiming::start(&self.paths.data));
        }
        let mut rest: Option<Instant> = None;
        loop {
            self.tick();
            if self.closed() {
                break;
            }
            if self.panels.is_empty() {
                let now = Instant::now();
                let wait = rest.map_or(Duration::from_secs(60), |at| at - now);
                match platform::wait_for(wait, || self.inbox.try_recv().ok()) {
                    Some(next) => self.receive(next),
                    None if rest.take().is_some() => self.gpu.renew(),
                    None => {}
                }
            } else {
                self.session()?;
                rest = Some(Instant::now() + Duration::from_secs(10));
            }
        }
        self.flush()?;
        self.admin.stop();
        if let Some(update) = self.pending_update.take() {
            update.launch()?;
        } else if self.restart_requested && !self.isolated {
            // The replacement reads its preferences before waiting for our
            // instance mutex. Launch only after pending work and flush().
            std::process::Command::new(std::env::current_exe()?)
                .arg("--relaunch-handoff")
                .spawn()?;
        }
        Ok(())
    }
    pub fn foreground(&self) -> HWND {
        if let Some(tray) = &self.tray {
            let prev = tray.take_previous_window();
            if !prev.is_null() {
                return prev;
            }
        }
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
    }
}

struct Notice {
    text: String,
    is_error: bool,
    since: Instant,
}
impl View for Notice {
    fn layout(&self) -> Layout {
        let m = platform::desktop::monitor(platform::desktop::cursor());
        if self.is_error {
            let w = (380. * m.scale).round() as u32;
            let h = (102. * m.scale).round() as u32;
            let rect = Region::new(
                m.bounds.x + (m.bounds.w as i32 - w as i32) / 2,
                m.work.y + (12. * m.scale).round() as i32,
                w,
                h,
            )
            .inside(m.work);
            return Layout::float(Role::Notice, "Winshot", rect, false);
        }
        let w = (388. * m.scale) as u32;
        let h = (102. * m.scale) as u32;
        let rect = Region::new(
            m.work.right() - w as i32 - 20,
            m.work.bottom() - h as i32 - 20,
            w,
            h,
        )
        .inside(m.work);
        Layout::float(Role::Notice, "Winshot", rect, false).excluded()
    }
    fn show(&mut self, ctx: &egui::Context, host: &mut Host) -> Result<Flow> {
        if self.is_error {
            platform::non_activating_tool(host.current_hwnd);
        }
        let mut close = false;
        egui::CentralPanel::default()
            .frame(style::surface().inner_margin(12))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        if self.is_error {
                            style::RECORD
                        } else {
                            style::TEXT
                        },
                        egui::RichText::new("Winshot").strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close =
                            winshot_resources::icon_button(ui, "xmark", "Close", false).clicked();
                    });
                });
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add(egui::Label::new(&self.text).selectable(true).wrap());
                });
            });
        if !self.is_error && ctx.input(|i| i.pointer.hover_pos().is_some()) {
            self.since = Instant::now();
        }
        let duration = if self.is_error { 6 } else { 4 };
        ctx.request_repaint_after(
            Duration::from_secs(duration).saturating_sub(self.since.elapsed()),
        );
        Ok(
            if close || self.since.elapsed() >= Duration::from_secs(duration) {
                Flow::Close
            } else {
                Flow::Keep
            },
        )
    }
}

struct InstallerMutex(HANDLE);
impl InstallerMutex {
    fn acquire() -> Result<Self> {
        use windows_sys::{Win32::System::Threading::CreateMutexW, core::w};
        let handle = unsafe {
            CreateMutexW(
                std::ptr::null(),
                0,
                w!("Local\\WinshotRust.SingleInstance.{FA56405A-42EC-44BE-905F-99B8759F8AB6}"),
            )
        };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(handle))
    }
}
impl Drop for InstallerMutex {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn launch(args: Vec<String>) -> Result<()> {
    let paths = Paths::for_user()?;
    if Tray::forward_existing(&args).inspect_err(|_| crate::diagnostics::init(&paths.data))? {
        return Ok(());
    }
    let loaded = Prefs::load(&paths.settings);
    let prefs = loaded.as_ref().cloned().unwrap_or_default();
    let (tx, inbox) = unbounded();
    let bus = Bus {
        tx,
        ui_thread: platform::thread_id(),
        current: Default::default(),
    };
    let send = bus.clone();
    select_language(prefs.language());
    // Do not open, sweep or migrate any user stores in a second instance.
    let state = MenuState {
        prefs: prefs.clone(),
        recording: false,
        history: None,
        suspended: false,
    };
    let Some(tray) = Tray::start(args, state, move |r| send.send(move |app| app.request(r)))
        .inspect_err(|_| crate::diagnostics::init(&paths.data))?
    else {
        return Ok(());
    };
    crate::diagnostics::init(&paths.data);
    log::info!(target: "winshot_diagnostics", "Winshot {VERSION} starting");
    let prefs = loaded.unwrap_or_else(|error| Prefs::recover(&paths.settings, &error));
    let _installer = InstallerMutex::acquire()?;
    let mut app = Host::create(paths, prefs, false)?;
    app.prefs.init_startup(platform::legacy_startup());
    tray.promote_on_first_launch(&mut app.prefs);
    app.bus = bus;
    app.inbox = inbox;
    app.tray = Some(tray);
    crate::encoder_crashes::start(&mut app);
    app.start_administrator_if_enabled();
    app.refresh();
    if !app.prefs.flag("rustUploadMigrated", false) {
        match app.uploader.import_credentials(app.prefs.as_json()) {
            Ok(_) => app.prefs.set("rustUploadMigrated", true),
            Err(error) => app.show_error(error.into()),
        }
    }
    let exe = std::env::current_exe()?;
    app.armed = exe.with_file_name(winshot_update::FILE_LIST_NAME).is_file();
    if app.armed {
        if let Err(error) = platform::startup(app.prefs.flag("rustLaunchAtLogin", true)) {
            app.show_error(error);
        }
        app.update_cleanup();
    }
    let scratch = std::env::temp_dir().join("Winshot");
    clean_scratch(&scratch);
    app.job(
        move || {
            winshot_studio::sweep_temp(&scratch);
            Ok(())
        },
        |_, ()| Ok(()),
    );
    if app.history.recovered_index() {
        log::warn!(target: "winshot_diagnostics", "The screenshot history index was damaged and backed up");
        app.notice(
            winshot_resources::tr(
                "The screenshot history index is damaged. No captures have been changed.",
            ),
            true,
        );
    }
    app.run()
}
fn clean_scratch(dir: &Path) {
    platform::share::clean_scratch(dir);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("winshot_upload_")
                && name.ends_with(".tmp")
                && entry.file_type().is_ok_and(|t| t.is_file())
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|t| t > Duration::from_secs(86400))
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[test]
fn successive_ocr_results_replace_only_the_previous_ocr_window() -> Result<()> {
    use crate::ocr::Preview;
    let dir = tempfile::tempdir()?;
    let mut host = Host::create(Paths::isolated(dir.path()), Prefs::default(), true)?;
    host.prefs.set("ocrAction", 1);
    let preview = || Preview::new(image::RgbaImage::new(2, 2), Default::default());
    host.deliver_ocr(preview(), None);
    let first = host.panels[0].uid;
    host.deliver_ocr(preview(), None);
    assert!(host.panels[0].closing);
    host.cleanup();
    assert_eq!(host.panels.len(), 1);
    assert_eq!(host.panels[0].spec.role, Role::OcrResult);
    assert_ne!(host.panels[0].uid, first);
    Ok(())
}
