//! Keep each upload tied to its own notification. Another upload or dismissal
//! can hide this one without losing an ImgBB deletion link or overwriting a
//! newer clipboard selection when the earlier transfer finishes.
use super::{CancelToken, Flow, Host, Layout, Prefs, Role, Task, View, clipboard, platform, style};
use crate::platform::desktop::{self, Monitor, Region};
use anyhow::Result;
use crossbeam_channel::bounded;
use egui::{
    Align2, Color32, Context, FontId, Rect, Sense, Stroke, StrokeKind, TextureHandle, pos2, vec2,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use winshot_resources::{tr, tr_format};
use winshot_upload::Uploaded;

const WIDTH: f32 = 380.;
const LINK_WIDTH: f32 = WIDTH - 140.;
const ERROR_WIDTH: f32 = WIDTH - 66.;

pub(super) fn start(
    host: &mut Host,
    work: impl FnOnce(&CancelToken, &mut dyn FnMut(f64)) -> Result<Uploaded> + Send + 'static,
) {
    let (tx, rx) = bounded(1);
    let cancel = CancelToken::new();
    let fraction = Arc::new(AtomicU32::new(0));
    let progress = Progress {
        done: Task(rx),
        fraction: fraction.clone(),
        cancel: cancel.clone(),
    };
    let monitor = desktop::monitor(desktop::cursor());
    host.dismiss(Role::UploadToast);
    host.open(Toast {
        monitor,
        state: State::Progress(progress),
        icon: None,
        height: 56.,
        end: None,
    });
    host.job(
        move || {
            Ok(work(&cancel, &mut |v| {
                fraction.store((v.clamp(0., 1.) * 100.) as u32, Ordering::Relaxed);
            }))
        },
        move |host, result| {
            if let Ok(upload) = &result {
                remember(&mut host.prefs, upload);
            }
            // Only the visible toast may publish a result to the clipboard.
            let _ = tx.send(result);
            Ok(())
        },
    );
}

fn remember(prefs: &mut Prefs, upload: &Uploaded) {
    if let Some(url) = &upload.delete_link {
        let mut list: Vec<serde_json::Value> = prefs.get("imgbbUploads").unwrap_or_default();
        list.push(serde_json::json!({"link": upload.link, "deleteURL": url}));
        prefs.set("imgbbUploads", list);
    }
}

struct Progress {
    done: Task<Uploaded>,
    fraction: Arc<AtomicU32>,
    cancel: CancelToken,
}

enum State {
    Progress(Progress),
    Success { link: String, copied: bool },
    Failure(String),
}

impl State {
    fn lifetime(&self) -> Option<Duration> {
        match self {
            Self::Progress(_) | Self::Success { copied: false, .. } => None,
            Self::Success { .. } => Some(Duration::from_secs(8)),
            Self::Failure(_) => Some(Duration::from_secs(6)),
        }
    }

    fn height(&self, ctx: &Context) -> f32 {
        let text_height = |text: &str, size, width| {
            ctx.fonts_mut(|f| {
                f.layout(
                    text.to_owned(),
                    FontId::proportional(size),
                    Color32::WHITE,
                    width,
                )
            })
            .size()
            .y
            .ceil()
            .clamp(16., 200.)
        };
        match self {
            Self::Progress(_) => 56.,
            Self::Success { link, .. } => (42. + text_height(link, 11., LINK_WIDTH)).max(64.),
            Self::Failure(text) => (28. + text_height(text, 13., ERROR_WIDTH)).max(56.),
        }
    }

    fn completed(result: Result<Uploaded>, copy: impl FnOnce(&str) -> bool) -> Self {
        match result {
            Ok(upload) => Self::Success {
                copied: copy(&upload.link),
                link: upload.link,
            },
            Err(error) => {
                Self::Failure(tr_format("Upload failed: %@", &[error.to_string().into()]))
            }
        }
    }
}

struct Toast {
    monitor: Monitor,
    state: State,
    height: f32,
    end: Option<Instant>,
    icon: Option<TextureHandle>,
}

fn bounds(monitor: Monitor, height: f32) -> Region {
    let px = |v: f32| (v * monitor.scale).round() as u32;
    let width = px(WIDTH);
    Region::new(
        monitor.bounds.x + (monitor.bounds.w as i32 - width as i32) / 2,
        monitor.work.y + px(12.) as i32,
        width,
        px(height),
    )
}

impl View for Toast {
    fn layout(&self) -> Layout {
        let mut layout = Layout::float(
            Role::UploadToast,
            tr("Upload"),
            bounds(self.monitor, self.height),
            false,
        );
        layout.builder = layout.builder.with_transparent(true);
        layout
    }

    fn finish(&mut self, host: &mut Host) {
        if host.is_quitting()
            && let State::Progress(p) = &self.state
        {
            p.cancel.cancel();
        }
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        platform::non_activating_tool(host.current_hwnd);
        let now = Instant::now();
        if let State::Progress(p) = &self.state
            && !host.is_quitting()
            && let Some(result) = p.done.poll()
        {
            let state = State::completed(result, |url| clipboard::copy_text(url).is_ok());
            let height = state.height(ctx);
            let end = state.lifetime().map(|d| now + d);
            host.open(Toast {
                monitor: self.monitor,
                state,
                height,
                end,
                icon: None,
            });
            return Ok(Flow::Close);
        }
        if let Some(end) = self.end {
            if now >= end {
                return Ok(Flow::Close);
            }
            ctx.request_repaint_after(end - now);
        }
        if matches!(self.state, State::Progress(_)) {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        let dark = ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark;
        match self.paint(ctx, dark) {
            Action::None => Ok(Flow::Keep),
            Action::Dismiss => Ok(Flow::Close),
            Action::Cancel => {
                if let State::Progress(p) = &self.state {
                    p.cancel.cancel();
                }
                Ok(Flow::Close)
            }
            Action::Copy => {
                if let State::Success { link, copied } = &mut self.state {
                    match clipboard::copy_text(link) {
                        Ok(()) => {
                            *copied = true;
                            self.end = Some(now + Duration::from_secs(8));
                            ctx.request_repaint();
                        }
                        Err(e) => host.show_error(e),
                    }
                }
                Ok(Flow::Keep)
            }
            Action::Open => {
                if let State::Success { link, .. } = &self.state {
                    platform::open_web(link)?;
                }
                Ok(Flow::Close)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    None,
    Dismiss,
    Cancel,
    Open,
    Copy,
}

impl Toast {
    fn paint(&mut self, ctx: &Context, dark: bool) -> Action {
        if !ctx.data(|d| {
            d.get_temp::<bool>(egui::Id::new("upload fonts"))
                .unwrap_or(false)
        }) {
            crate::settings::install_weights(ctx);
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("upload fonts"), true));
        }
        let mut action = Action::None;
        let label = Color32::from_gray(if dark { 255 } else { 31 });
        let fill = if dark {
            Color32::from_rgba_unmultiplied(46, 46, 46, 235)
        } else {
            Color32::from_rgba_unmultiplied(250, 250, 250, 242)
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let center = rect.center().y;
                let p = ui.painter().clone();
                p.rect(
                    rect,
                    14.,
                    fill,
                    Stroke::new(0.5_f32, label.gamma_multiply(0.15)),
                    StrokeKind::Inside,
                );
                if ui
                    .interact(rect, ui.id().with("dismiss"), Sense::click())
                    .clicked()
                {
                    action = Action::Dismiss;
                }
                if let State::Progress(progress) = &self.state {
                    let value = progress.fraction.load(Ordering::Relaxed);
                    let status = if value == 0 {
                        tr("Uploading...")
                    } else {
                        tr_format("Uploading... %d%%", &[(value as i32).into()])
                    };
                    let tick = (ctx.input(|input| input.time) * 12.) as usize;
                    for i in 0..12 {
                        let dir =
                            egui::Vec2::angled((i + tick) as f32 * std::f32::consts::TAU / 12.);
                        let at = pos2(24., center);
                        p.line_segment(
                            [at + dir * 5., at + dir * 9.],
                            Stroke::new(1.7_f32, label.gamma_multiply(0.16 + i as f32 * 0.052)),
                        );
                    }
                    p.text(
                        pos2(50., center),
                        Align2::LEFT_CENTER,
                        status,
                        crate::settings::emphasis(ui, 13.),
                        label,
                    );
                    let cancel = Rect::from_center_size(pos2(WIDTH - 25., center), vec2(28., 28.));
                    let click = ui
                        .interact(cancel, ui.id().with("cancel"), Sense::click())
                        .on_hover_text(tr("Cancel"));
                    p.text(
                        cancel.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        FontId::proportional(18.),
                        label.gamma_multiply(if click.hovered() { 1. } else { 0.63 }),
                    );
                    if click.clicked() {
                        action = Action::Cancel;
                    }
                    return;
                }

                let icon = self.icon.get_or_insert_with(|| {
                    let data = style::app_icon();
                    ctx.load_texture(
                        "upload icon",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [data.width as usize, data.height as usize],
                            &data.rgba,
                        ),
                        egui::TextureOptions::LINEAR,
                    )
                });
                p.image(
                    icon.id(),
                    Rect::from_center_size(pos2(28., center), vec2(28., 28.)),
                    style::UV,
                    Color32::WHITE,
                );
                match &self.state {
                    State::Success { link, copied } => {
                        let status = tr(if *copied {
                            "URL copied to the clipboard"
                        } else {
                            "Upload complete"
                        });
                        let text_area = Rect::from_min_max(
                            pos2(50., 7.),
                            pos2(50. + LINK_WIDTH, rect.bottom() - 8.),
                        );
                        let tp = p.with_clip_rect(text_area);
                        tp.text(
                            pos2(50., 18.),
                            Align2::LEFT_CENTER,
                            status,
                            crate::settings::emphasis(ui, 13.),
                            label,
                        );
                        let link_color = label.gamma_multiply(0.63);
                        let layout = p.layout(
                            link.clone(),
                            FontId::proportional(11.),
                            link_color,
                            LINK_WIDTH,
                        );
                        let origin =
                            pos2(50., rect.bottom() - 10. - layout.size().y.clamp(16., 200.));
                        tp.galley(origin, layout, link_color);
                        let link_rect = Rect::from_min_max(origin, text_area.max);
                        let copy = ui
                            .interact(link_rect, ui.id().with("copy link"), Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tr("Copy"));
                        if copy.clicked() {
                            action = Action::Copy;
                        }
                        let button =
                            Rect::from_center_size(pos2(WIDTH - 45., center), vec2(62., 28.));
                        let response = ui.interact(button, ui.id().with("Open"), Sense::click());
                        let bg = if dark {
                            Color32::from_white_alpha(if response.hovered() { 51 } else { 31 })
                        } else {
                            Color32::from_gray(if response.hovered() { 237 } else { 255 })
                        };
                        p.rect_filled(button, 6., bg);
                        p.text(
                            button.center(),
                            Align2::CENTER_CENTER,
                            tr(if *copied { "Open" } else { "Copy" }),
                            FontId::proportional(12.),
                            label,
                        );
                        if response.clicked() {
                            action = if *copied { Action::Open } else { Action::Copy };
                        }
                    }
                    State::Failure(text) => {
                        let red = Color32::from_rgb(255, 59, 48);
                        let layout =
                            p.layout(text.clone(), FontId::proportional(13.), red, ERROR_WIDTH);
                        p.galley(
                            pos2(50., center - layout.size().y.min(200.) * 0.5),
                            layout,
                            red,
                        );
                    }
                    State::Progress(_) => unreachable!(),
                }
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return if matches!(self.state, State::Progress(_)) {
                Action::Cancel
            } else {
                Action::Dismiss
            };
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::raster::Raster;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    fn monitor() -> Monitor {
        Monitor {
            bounds: Region::new(-1920, -120, 1920, 1080),
            work: Region::new(-1920, -80, 1920, 1040),
            scale: 2.,
        }
    }

    fn upload() -> Uploaded {
        Uploaded {
            link: "https://example.com/capture".into(),
            delete_link: Some("https://example.com/remove/demo".into()),
        }
    }
    fn success(copied: bool) -> State {
        State::completed(Ok(upload()), |_| copied)
    }
    fn progress() -> State {
        State::Progress(Progress {
            done: Task(bounded(1).1),
            fraction: Arc::new(AtomicU32::new(42)),
            cancel: CancelToken::new(),
        })
    }
    fn toast(state: State) -> Toast {
        Toast {
            monitor: monitor(),
            height: 56.,
            state,
            end: None,
            icon: None,
        }
    }
    #[test]
    fn a_superseded_transfer_keeps_its_imgbb_deletion_record() {
        let mut prefs = Prefs::default();
        let (tx, rx) = bounded(1);
        drop(Task::<Uploaded>(rx));
        let file = upload();
        remember(&mut prefs, &file);
        assert!(tx.send(Ok(file)).is_err());
        let mut drive = upload();
        drive.delete_link = None;
        remember(&mut prefs, &drive);
        assert_eq!(
            prefs.as_json()["imgbbUploads"],
            serde_json::json!([{
                "link":"https://example.com/capture", "deleteURL":"https://example.com/remove/demo"
            }])
        );
    }
    #[test]
    fn high_dpi_negative_display_uses_the_work_area_and_the_original_timeouts() {
        assert_eq!(bounds(monitor(), 56.), Region::new(-1340, -56, 760, 112));
        assert_eq!(progress().lifetime(), None);
        assert_eq!(success(false).lifetime(), None);
        assert_eq!(success(true).lifetime(), Some(Duration::from_secs(8)));
        assert_eq!(
            State::Failure("oops".into()).lifetime(),
            Some(Duration::from_secs(6))
        );
    }
    #[test]
    fn long_links_wrap_and_error_height_stays_bounded() {
        let ctx = Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            let long = State::Success {
                link: "https://example.com/".repeat(15),
                copied: true,
            };
            assert!(long.height(ctx) > success(true).height(ctx));
            assert!(State::Failure("error ".repeat(500)).height(ctx) <= 228.);
        });
    }
    #[test]
    fn status_toasts_render_and_only_explicit_clicks_request_open_cancel_or_copy() {
        for (name, state, point, expected, height) in [
            ("progress", progress(), pos2(355., 28.), Action::Cancel, 56.),
            ("success", success(true), pos2(335., 32.), Action::Open, 64.),
            ("copy", success(false), pos2(335., 32.), Action::Copy, 64.),
            ("retry", success(true), pos2(100., 46.), Action::Copy, 64.),
            (
                "error",
                State::Failure("Upload failed: Network error".into()),
                pos2(220., 28.),
                Action::Dismiss,
                56.,
            ),
        ] {
            let ctx = Context::default();
            style::apply(&ctx);
            ctx.set_pixels_per_point(2.);
            let mut raster = Raster::transparent();
            let mut view = toast(state);
            let mut action = Action::None;
            for press in [None, None, Some(true), Some(false)] {
                let mut events = vec![];
                if let Some(pressed) = press {
                    events.push(Event::PointerMoved(point));
                    events.push(Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::default(),
                    });
                }
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, height))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        assert_eq!(view.state.height(ctx), height);
                        action = view.paint(ctx, true);
                    },
                );
                let image = raster
                    .frame(&ctx, output, [760, (height * 2.) as u32], true)
                    .unwrap()
                    .unwrap();
                if press.is_none() {
                    assert_eq!(action, Action::None);
                    assert_eq!(image.get_pixel(0, 0)[3], 0);
                    assert!(image.get_pixel(20, 56)[3] > 220);
                    if let Some(folder) = std::env::var_os("WINSHOT_OPERATIONS_SNAPSHOTS") {
                        image
                            .save(std::path::Path::new(&folder).join(format!("upload-{name}.png")))
                            .unwrap();
                    }
                }
            }
            assert_eq!(action, expected, "{name}");
        }
    }
}
