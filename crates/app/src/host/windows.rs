//! Each visible window owns its own input and widget state. All windows share
//! the Direct3D device, which outlives them so that a capture opens at once.
use super::{Flow, Host, Panel, device::Device};
use crate::{
    action::Request,
    host::raster::Raster,
    platform::{self, desktop::Region, motion::Motion},
    style,
};
use anyhow::{Context as _, Result, anyhow, ensure};
use egui::{self, Event, TextureId, ViewportId};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::run_on_demand::EventLoopExtRunOnDemand,
    window::{Window, WindowId},
};

mod keys;

pub(super) enum Wake {
    Inbox,
    Repaint(u64, Instant),
}

impl Host {
    pub(crate) fn session(&mut self) -> Result<()> {
        let mut event_loop = match self.event_loop.take() {
            Some(events) => events,
            None => EventLoop::with_user_event().build()?,
        };
        let proxy = event_loop.create_proxy();
        *self.bus.current.lock().unwrap() = Some(proxy.clone());
        let device = Device::new(self.gpu.clone());
        let mut session = Session {
            host: self,
            proxy,
            windows: HashMap::new(),
            device,
            error: None,
            refresh: true,
            focused_document: None,
        };
        let result = event_loop.run_app_on_demand(&mut session);
        let error = session.error.take();
        let Session {
            mut device,
            windows,
            ..
        } = session;
        for surface in windows.values() {
            surface.free(&mut device);
        }
        drop(windows);
        device.keep(&Default::default());
        if let Some(tray) = &self.tray {
            tray.document_focused(false);
        }
        winshot_canvas::release_thread_resources();
        *self.bus.current.lock().unwrap() = None;
        self.event_loop = Some(event_loop);
        result?;
        if let Some(error) = error {
            return Err(error);
        }
        Ok(())
    }
}

struct Session<'a> {
    host: &'a mut Host,
    proxy: EventLoopProxy<Wake>,
    windows: HashMap<WindowId, Surface>,
    device: Device,
    error: Option<anyhow::Error>,
    refresh: bool,
    focused_document: Option<u64>,
}

struct Surface {
    uid: u64,
    window: Arc<Window>,
    ctx: egui::Context,
    input: egui_winit::State,
    textures: HashSet<TextureId>,
    software: Option<Raster>,
    layered: Option<platform::layered::Dib>,
    repaint: Option<Instant>,
    drawn: Option<Instant>,
    interval: Duration,
    first: bool,
    /// Set while something is dragged.
    motion: Option<Motion>,
}
/// Whether things are dragged and drawn in a window, which should stay at the pointer.
fn follows_pointer(role: super::Role) -> bool {
    matches!(role, super::Role::Overlay | super::Role::Editor)
}
// Small transient windows don't justify retaining a full Direct3D device.
fn prefer_software(role: super::Role) -> bool {
    matches!(
        role,
        super::Role::Preview | super::Role::Notice | super::Role::Progress
    )
}

impl Surface {
    fn id(&self) -> ViewportId {
        ViewportId::from_hash_of(self.uid)
    }
    fn new(
        events: &ActiveEventLoop,
        proxy: EventLoopProxy<Wake>,
        panel: &mut Panel,
        device: &mut Device,
    ) -> Result<Self> {
        let uid = panel.uid;
        let ctx = egui::Context::default();
        style::apply(&ctx);
        ctx.set_request_repaint_callback(move |r| {
            if let Some(instant) = Instant::now().checked_add(r.delay) {
                let _ = proxy.send_event(Wake::Repaint(uid, instant));
            }
        });
        let spec = &panel.spec;
        let builder = spec
            .builder
            .clone()
            .with_title(&spec.title)
            .with_visible(false);
        let attributes = egui_winit::create_winit_window_attributes(&ctx, builder.clone());
        let attributes = if let Some(r) = spec.placement {
            attributes
                .with_position(winit::dpi::PhysicalPosition::new(r.x, r.y))
                .with_inner_size(winit::dpi::PhysicalSize::new(r.w, r.h))
        } else {
            // Don't start Studio or a detached editor beyond a small work area.
            let m = platform::desktop::monitor(platform::desktop::cursor());
            if let Some(s) = builder.inner_size {
                let w = (s.x * m.scale).round() as u32;
                let h = (s.y * m.scale).round() as u32;
                let size = m.work.centered(
                    w.min(m.work.w.saturating_sub(32).max(1)),
                    h.min(m.work.h.saturating_sub((64. * m.scale) as u32).max(1)),
                );
                attributes
                    .with_inner_size(winit::dpi::PhysicalSize::new(size.w, size.h))
                    .with_position(winit::dpi::PhysicalPosition::new(
                        size.x,
                        if builder.decorations == Some(false) {
                            size.y
                        } else {
                            size.y.saturating_sub((16. * m.scale) as i32)
                        },
                    ))
            } else {
                attributes
            }
        };
        let window = Arc::new(events.create_window(attributes)?);
        egui_winit::apply_viewport_builder_to_window(&ctx, &window, &builder);
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            return Err(anyhow!("Winshot requires a Windows desktop"));
        };
        let hwnd = handle.hwnd.get() as HWND;
        panel.hwnd = hwnd;
        if matches!(spec.role, super::Role::Editor | super::Role::Studio)
            && builder.decorations == Some(false)
            && !crate::editor::resize::install(hwnd)
        {
            window.set_decorations(true);
        }
        platform::dark_title(hwnd);
        if let Some(r) = spec.placement {
            platform::appear_at_once(hwnd);
            unsafe {
                if spec.exclude {
                    SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                }
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    r.x,
                    r.y,
                    r.w as i32,
                    r.h as i32,
                    SWP_NOACTIVATE,
                );
            }
        }
        // DXGI swap chains are opaque. Use the small software renderer only
        // for windows that opt in to per-pixel transparency.
        let layered = if let Some(r) = spec.placement
            && builder.transparent == Some(true)
        {
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                SetWindowLongW(hwnd, GWL_EXSTYLE, (style | WS_EX_LAYERED) as i32);
            }
            Some(platform::layered::Dib::new(r.w as usize, r.h as usize)?)
        } else {
            None
        };
        let gpu = layered.is_none()
            && !prefer_software(spec.role)
            && device.attach(
                hwnd,
                window.inner_size().into(),
                &parts(spec.role, &window),
                ViewportId::from_hash_of(uid),
            );
        let max = if gpu { 16384 } else { 8192 };
        // egui asks for several frames per mouse movement. Direct3D waits for the screen, but
        // the software renderer must not outrun the fastest one.
        let hertz = window
            .available_monitors()
            .filter_map(|m| m.refresh_rate_millihertz())
            .max()
            .unwrap_or(60_000);
        let interval = if gpu {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(1000. / f64::from(hertz.max(30_000)))
        };
        let input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            events,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max),
        );
        Ok(Self {
            uid,
            window,
            ctx,
            input,
            textures: Default::default(),
            software: if layered.is_some() {
                Some(Raster::transparent())
            } else {
                (!gpu).then(Raster::default)
            },
            layered,
            repaint: None,
            drawn: None,
            interval,
            first: true,
            motion: None,
        })
    }

    fn draw(&mut self, app: &mut Host, idx: usize, device: &mut Device) -> Result<()> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 || app.panels[idx].hidden || app.panels[idx].closing
        {
            return Ok(());
        }
        self.repaint = None;
        self.drawn = Some(Instant::now());
        let mut input = self.input.take_egui_input(&self.window);
        let mut info = input.viewports.entry(ViewportId::ROOT).or_default().clone();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &self.window, self.first);
        input.viewports.insert(ViewportId::ROOT, info.clone());
        let Some(mut view) = app.panels[idx].view.take() else {
            return Ok(());
        };
        for item in input.dropped_files.drain(..) {
            if let Some(path) = item.path
                && view.accepts_drop(&path)
            {
                app.post(Request::Open(path));
            }
        }
        let hwnd = app.panels[idx].hwnd;
        app.current_hwnd = hwnd;
        app.pointer = platform::desktop::cursor();
        let moves = |event: &Event| matches!(event, Event::PointerMoved(_) | Event::MouseMoved(_));
        let drags = self.software.is_none()
            && follows_pointer(app.panels[idx].spec.role)
            && self.ctx.input(|i| i.pointer.any_down())
            && input.events.iter().all(moves);
        let (mut guess, mut moving) = (None, false);
        if drags {
            let shown = device.shown(self.id()).unwrap_or_else(Instant::now);
            let motion = self.motion.get_or_insert_with(Motion::new);
            let [now, then] = motion.at(shown);
            moving = motion.moving();
            let places @ [now, then] = [now, device.exact(self.id()).unwrap_or(then)];
            let ppp = egui_winit::pixels_per_point(&self.ctx, &self.window);
            let [here, there] = places.map(|place| {
                let (x, y) = self.local(place);
                Event::PointerMoved(egui::pos2(x as f32, y as f32) / ppp)
            });
            input.events.push(here);
            if now != then {
                guess = Some(there.clone());
                input.events.push(there);
            }
            // The selection uses this instead of the events.
            app.pointer = then;
        } else {
            self.motion = None;
        }
        winshot_canvas::guess(&self.ctx, guess.as_ref());
        let mut flow = Ok(Flow::Keep);
        let mut output = self.ctx.run(input, |ctx| {
            if matches!(flow, Ok(Flow::Keep)) {
                flow = view.show(ctx, app);
            }
        });
        app.current_hwnd = std::ptr::null_mut();
        app.panels[idx].view = Some(view);
        match flow {
            Err(e) => app.show_error(e),
            Ok(Flow::Close) => app.panels[idx].closing = true,
            _ => {}
        }
        let Some(panel) = app.panels.get(idx) else {
            return Ok(());
        };
        if panel.closing {
            return Ok(());
        }
        self.input
            .handle_platform_output(&self.window, std::mem::take(&mut output.platform_output));
        if let Some(v) = output.viewport_output.remove(&ViewportId::ROOT) {
            egui_winit::process_viewport_commands(
                &self.ctx,
                &mut info,
                v.commands,
                &self.window,
                &mut vec![],
            );
        }
        if let Some(raster) = self.software.as_mut() {
            if let Some(image) = raster.frame(&self.ctx, output, [size.width, size.height], true)? {
                if let Some(layer) = &mut self.layered
                    && let Some(r) = panel.spec.placement
                {
                    let (w, h) = (size.width as usize, size.height as usize);
                    if (layer.width, layer.height) != (w, h) {
                        *layer = platform::layered::Dib::new(w, h)?;
                    }
                    // Recording and scroll previews can be moved during a session.
                    let mut rect = windows_sys::Win32::Foundation::RECT::default();
                    let (x, y) = if unsafe { GetWindowRect(hwnd, &mut rect) } != 0 {
                        (rect.left, rect.top)
                    } else {
                        (r.x, r.y)
                    };
                    layer.present(hwnd, x, y, |dst| {
                        dst.copy_from_slice(image.as_raw());
                        for pixel in dst.as_chunks_mut::<4>().0 {
                            pixel.swap(0, 2);
                        }
                        Ok(())
                    })?;
                } else {
                    blit(hwnd, image)?;
                }
            }
        } else {
            let ppp = output.pixels_per_point;
            let mut primitives = self.ctx.tessellate(output.shapes, ppp);
            let mut textures = output.textures_delta;
            // Independent contexts all start at font texture zero. Namespace
            // each ID by its window so concurrent images never alias.
            for (id, _) in &mut textures.set {
                *id = texture_id(self.uid, *id);
                self.textures.insert(*id);
            }
            for id in &mut textures.free {
                *id = texture_id(self.uid, *id);
                self.textures.remove(id);
            }
            for prim in &mut primitives {
                if let egui::epaint::Primitive::Mesh(mesh) = &mut prim.primitive {
                    mesh.texture_id = texture_id(self.uid, mesh.texture_id);
                }
            }
            if let Some(wait) = device.paint(self.id(), ppp, &primitives, &textures, moving)? {
                self.repaint = Some(Instant::now() + wait);
            }
            if guess.is_some() {
                // The pointer may stop right here.
                self.repaint = Some(Instant::now());
            }
        }
        if self.first {
            self.first = false;
            if let Some(r) = panel.spec.placement {
                platform::position(hwnd, r, panel.spec.active, panel.spec.exclude);
            } else if panel.spec.active {
                self.window.set_visible(true);
                platform::focus(hwnd);
            } else {
                platform::show_inactive(hwnd);
            }
            if let Some(view) = app.panels[idx].view.as_mut() {
                view.first_presented();
            }
            self.window.request_redraw();
        }
        Ok(())
    }
    /// Where a point of the desktop is in this window.
    fn local(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let origin = self.window.inner_position().unwrap_or_default();
        (x - origin.x, y - origin.y)
    }
    fn free(&self, device: &mut Device) {
        device.free(&self.textures);
    }
}
/// A capture covers all screens, and each of them has its own refresh rate. Other windows can move,
/// so they are not split.
fn parts(role: super::Role, window: &Window) -> Vec<Region> {
    if role != super::Role::Overlay {
        return vec![];
    }
    let (at, size) = (
        window.inner_position().unwrap_or_default(),
        window.inner_size(),
    );
    let area = Region::new(at.x, at.y, size.width, size.height);
    let parts = platform::desktop::parts(area).into_iter();
    parts.map(|part| part.local(area)).collect()
}
fn texture_id(uid: u64, id: TextureId) -> TextureId {
    match id {
        TextureId::Managed(n) => TextureId::Managed((uid << 32) | n),
        // The renderer numbers its own textures.
        TextureId::User(_) => id,
    }
}

/// Present an opaque top-down image. The CPU path keeps Winshot usable on
/// remote and virtual displays without creating a second application loop.
fn blit(hwnd: HWND, mut image: image::RgbaImage) -> Result<()> {
    let (w, h) = (image.width() as i32, image.height() as i32);
    for px in image.as_mut().as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = GetDC(hwnd);
        ensure!(!dc.is_null(), "Could not draw the window");
        let copied = StretchDIBits(
            dc,
            0,
            0,
            w,
            h,
            0,
            0,
            w,
            h,
            image.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        ReleaseDC(hwnd, dc);
        ensure!(copied != -1, "Could not display the frame");
    }
    Ok(())
}
impl Session<'_> {
    fn synchronize(&mut self, events: &ActiveEventLoop) -> Result<()> {
        self.host.tick();
        let panels = &mut self.host.panels;
        if self
            .focused_document
            .is_some_and(|uid| !panels.iter().any(|p| p.uid == uid && !p.hidden))
        {
            self.focused_document = None;
            if let Some(tray) = &self.host.tray {
                tray.document_focused(false);
            }
        }
        let old = self.windows.len();
        self.windows.retain(|_, s| {
            if panels.iter().any(|p| p.uid == s.uid) {
                return true;
            }
            s.free(&mut self.device);
            false
        });
        let removed = old != self.windows.len();
        if panels.is_empty() {
            if removed {
                // winit destroys a window with a message to itself. Without
                // another pass, the last one would stay on screen.
                events.set_control_flow(ControlFlow::Poll);
            } else {
                events.exit();
            }
            return Ok(());
        }
        for panel in panels {
            if !panel.hwnd.is_null() || panel.closing {
                continue;
            }
            let surface = Surface::new(events, self.proxy.clone(), panel, &mut self.device)
                .with_context(|| format!("Cannot open {}", panel.spec.title))?;
            self.windows.insert(surface.window.id(), surface);
        }
        // Open any replacement editor before dropping its shared device.
        if removed {
            let drawn = self.windows.values().filter(|s| s.software.is_none());
            self.device.keep(&drawn.map(Surface::id).collect());
        }
        // Draw a first frame before revealing the window. Some virtual
        // desktops suppress WM_PAINT for invisible windows.
        let new = self
            .windows
            .iter()
            .filter_map(|(id, s)| s.first.then_some(*id))
            .collect::<Vec<_>>();
        for id in new {
            self.render(id)?;
        }
        let now = Instant::now();
        // An idle overlay or pin can cover several monitors. Wake the host
        // for housekeeping without forcing every window to paint.
        let all = std::mem::take(&mut self.refresh) || removed || old != self.windows.len();
        let mut next = now + Duration::from_secs(60);
        let mut offscreen = Vec::new();
        for surface in self.windows.values_mut() {
            if all || surface.repaint.is_some_and(|when| when <= now) {
                surface.repaint = None;
                if self.host.isolated {
                    // Windows can suppress WM_PAINT for an offscreen HWND.
                    offscreen.push(surface.window.id());
                } else {
                    surface.window.request_redraw();
                }
            } else if let Some(when) = surface.repaint {
                next = next.min(when);
            }
        }
        for id in offscreen {
            self.render(id)?;
        }
        if let Some(deadline) = self.host.save_at {
            next = next.min(deadline);
        }
        // The first draw or an offscreen paint can close its own window
        // or request a replacement. Neither guarantees another WM_PAINT.
        // Process those transitions before starting the idle wait.
        if self
            .host
            .panels
            .iter()
            .any(|p| p.closing || p.hwnd.is_null())
        {
            events.set_control_flow(ControlFlow::Poll);
        } else {
            events.set_control_flow(ControlFlow::WaitUntil(next));
        }
        Ok(())
    }
    /// Draw a window when its screen is about to take a frame.
    fn redraw(&mut self, id: WindowId) -> Result<()> {
        let Some(surface) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        if surface.software.is_none() {
            let pointer = surface.local(platform::desktop::cursor());
            let close = (self.host.panels.iter())
                .any(|panel| panel.uid == surface.uid && follows_pointer(panel.spec.role));
            if !self.device.ready(surface.id(), pointer, close) {
                surface.window.request_redraw();
                return Ok(());
            }
        } else if let Some(next) = surface.drawn.map(|t| t + surface.interval)
            && next > Instant::now()
        {
            surface.repaint = Some(surface.repaint.map_or(next, |old| old.min(next)));
            return Ok(());
        }
        self.render(id)
    }
    fn render(&mut self, id: WindowId) -> Result<()> {
        let Some(s) = self.windows.get_mut(&id) else {
            return Ok(());
        };
        let Some(idx) = self.host.panels.iter().position(|w| w.uid == s.uid) else {
            return Ok(());
        };
        s.draw(self.host, idx, &mut self.device)
    }
    fn failure(&mut self, events: &ActiveEventLoop, error: anyhow::Error) {
        self.error = Some(error);
        events.exit();
    }
}
impl ApplicationHandler<Wake> for Session<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(error) = self.synchronize(event_loop) {
            self.failure(event_loop, error);
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(surface) = self.windows.get_mut(&id) else {
            return;
        };
        match event {
            WindowEvent::Focused(focused) => {
                if focused {
                    self.focused_document = self
                        .host
                        .panels
                        .iter()
                        .find(|p| {
                            p.uid == surface.uid
                                && matches!(
                                    p.spec.role,
                                    super::Role::Overlay
                                        | super::Role::Editor
                                        | super::Role::Studio
                                )
                        })
                        .map(|p| p.uid);
                } else if self.focused_document == Some(surface.uid) {
                    self.focused_document = None;
                }
                if let Some(tray) = &self.host.tray {
                    tray.document_focused(self.focused_document.is_some());
                }
            }
            WindowEvent::CloseRequested => {
                if let Some(i) = self.host.panels.iter().position(|p| p.uid == surface.uid)
                    && let Some(mut view) = self.host.panels[i].view.take()
                {
                    self.host.current_hwnd = self.host.panels[i].hwnd;
                    let close = view.close(self.host);
                    self.host.current_hwnd = std::ptr::null_mut();
                    self.host.panels[i].view = Some(view);
                    self.host.panels[i].closing = close;
                }
                return;
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.redraw(id) {
                    self.failure(events, error);
                }
                return;
            }
            WindowEvent::Resized(_) if surface.software.is_none() => {
                // The event can be older than the window's current size.
                let size = surface.window.inner_size();
                if !self.device.resize(surface.id(), size.width, size.height)
                    && let Some(panel) = self.host.panels.iter().find(|p| p.uid == surface.uid)
                {
                    let parts = parts(panel.spec.role, &surface.window);
                    let (size, id) = (size.into(), surface.id());
                    (self.device).attach(panel.hwnd, size, &parts, id);
                }
            }
            _ => {}
        }
        let before = surface.input.egui_input_mut().events.len();
        let response = surface.input.on_window_event(&surface.window, &event);
        if let WindowEvent::KeyboardInput { event, .. } = &event
            && event.state.is_pressed()
        {
            use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
            let key_aware = self.host.panels.iter().any(|panel| {
                panel.uid == surface.uid
                    && matches!(
                        panel.spec.role,
                        super::Role::Overlay
                            | super::Role::Editor
                            | super::Role::History
                            | super::Role::Settings
                    )
            });
            let raw = surface.input.egui_input_mut();
            keys::recover_clipboard_key(
                raw,
                before,
                event.physical_key,
                event.key_without_modifiers(),
                event.repeat,
                key_aware,
                surface.ctx.wants_keyboard_input()
                    && !crate::settings::Settings::recording_shortcut(&surface.ctx),
            );
        }
        if !response.repaint {
            return;
        }
        if surface.software.is_none() && matches!(event, WindowEvent::CursorMoved { .. }) {
            // Windows holds a redraw back while the mouse has more to report.
            if let Err(error) = self.redraw(id) {
                self.failure(events, error);
            }
        } else {
            surface.window.request_redraw();
        }
    }
    fn user_event(&mut self, _events: &ActiveEventLoop, event: Wake) {
        match event {
            Wake::Inbox => self.refresh = true,
            Wake::Repaint(uid, time) => {
                if let Some(s) = self.windows.values_mut().find(|s| s.uid == uid) {
                    s.repaint = Some(s.repaint.map_or(time, |old| old.min(time)));
                }
            }
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if !events.exiting()
            && let Err(error) = self.synchronize(events)
        {
            self.failure(events, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumbnails_and_notices_do_not_retain_the_captures_gpu_device() {
        use super::super::Role;
        assert!(prefer_software(Role::Preview) && prefer_software(Role::Notice));
        for role in [Role::Overlay, Role::Editor, Role::Studio] {
            assert!(!prefer_software(role));
        }
    }
    #[test]
    fn managed_textures_are_private_to_each_window() {
        let a = texture_id(2, TextureId::Managed(0));
        assert_ne!(a, texture_id(3, TextureId::Managed(0)));
        assert_ne!(a, texture_id(2, TextureId::Managed(1)));
        assert_ne!(a, texture_id(2, TextureId::User(0)));
    }
}
