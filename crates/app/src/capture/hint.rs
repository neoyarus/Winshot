use super::{Action, Goal, Mode, Overlay, Prefs, Region, bounded, buttons, tr};
use egui::{self, Color32, Context, FontId, Rect, pos2, vec2};
use std::time::Duration;

#[derive(Clone)]
struct Status {
    message: &'static str,
    error: bool,
    until: f64,
}

impl Overlay {
    fn hint_colors(&self) -> (Color32, Color32) {
        let bg = Color32::from(self.theme.background);
        if bg.r() > 150 && bg.g() > 150 && bg.b() > 150 {
            (self.theme.icon.into(), bg.gamma_multiply(0.92))
        } else {
            (Color32::WHITE, Color32::from_black_alpha(166))
        }
    }

    // Only the preset button intercepts the mouse. The rest of the hint
    // belongs to the window/element or custom rectangle underneath it.
    pub(super) fn preselect(
        &mut self,
        ctx: &Context,
        screen: Rect,
        monitor: Region,
        prefs: &mut Prefs,
    ) {
        let (primary, fill) = self.hint_colors();
        let muted = primary.gamma_multiply(0.7);
        let (mode, tint) = match self.selection.mode {
            Mode::Window => ("WINDOW", Color32::from_rgb(48, 209, 88)),
            Mode::Element => ("ELEMENT", Color32::from_rgb(48, 209, 88)),
            Mode::Off => ("OFF", Color32::from_rgb(255, 159, 10)),
        };
        let paint = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("hint"),
        ));
        let title = paint.layout(
            tr(self.selection.mode.hint()),
            FontId::proportional(13.),
            primary,
            (screen.width() - 28.).max(80.),
        );
        let subtitle = [
            ("Snap mode: ", muted),
            (mode, tint),
            ("  (Tab to switch)", muted),
        ]
        .map(|(label, color)| paint.layout_no_wrap(tr(label), FontId::proportional(12.), color));
        let line: f32 = subtitle.iter().map(|s| s.size().x).sum();
        let preset = matches!(self.start.goal, Goal::Capture(Action::Area | Action::Last));
        let width = title.size().x.max(line) + 28.;
        let height = title.size().y + subtitle[0].size().y + 34. + if preset { 38. } else { 0. };
        let frame = Rect::from_center_size(screen.center(), vec2(width, height));
        paint.rect_filled(frame, 8, fill);
        let x = frame.center().x - title.size().x / 2.;
        let y = frame.top() + 14.;
        let mut at = pos2(frame.center().x - line / 2., y + title.size().y + 6.);
        paint.galley(pos2(x, y), title, primary);
        for part in subtitle {
            let width = part.size().x;
            paint.galley(at, part, muted);
            at.x += width;
        }
        if !preset {
            return;
        }
        let bounds = monitor
            .clip(self.desktop)
            .unwrap_or(self.desktop)
            .local(self.desktop);
        egui::Area::new(egui::Id::new("capture options"))
            .movable(false)
            .fixed_pos(frame.center_bottom() - vec2(17., 42.))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let shape = vec2(34., 28.);
                ui.painter().rect_filled(
                    Rect::from_min_size(ui.cursor().min, shape),
                    6,
                    Color32::from(self.theme.background),
                );
                let button = buttons::symbol(
                    ui,
                    self.theme,
                    "aspectratio",
                    &tr("Aspect ratio & resolution presets"),
                    shape,
                    self.selection.preset != crate::selection::Preset::Free,
                );
                egui::Popup::menu(&button)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        egui::ScrollArea::vertical()
                            .max_height((screen.height() * 0.5 - 60.).max(100.))
                            .show(ui, |ui| self.selection.preset_menu(ui, bounds));
                    });
            });
        self.selection.save_presets(prefs);
    }

    pub(super) fn selecting_hint(&self, ctx: &Context, area: Rect, screen: Rect) {
        let (primary, fill) = self.hint_colors();
        let label = if matches!(self.start.goal, Goal::Capture(Action::Quick)) {
            "Hold Space to move. Release to finish"
        } else {
            "Hold Space to move. Release to annotate and edit"
        };
        let paint = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("hint"),
        ));
        let text = paint.layout_no_wrap(tr(label), FontId::proportional(12.), primary);
        let size = text.size() + vec2(20., 10.);
        let y = if area.bottom() + 8. + size.y <= screen.bottom() - 4. {
            area.bottom() + 8.
        } else {
            area.top() - size.y - 8.
        };
        let min = bounded(
            pos2(area.center().x - size.x / 2., y),
            size,
            screen.shrink(4.),
        );
        paint.rect_filled(Rect::from_min_size(min, size), 6, fill);
        paint.galley(min + vec2(10., 5.), text, primary);
    }

    pub(super) fn set_status(&self, ctx: &Context, message: &'static str, error: bool) {
        let until = ctx.input(|i| i.time) + 2.;
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::new("capture status"),
                Status {
                    message,
                    error,
                    until,
                },
            )
        });
        ctx.request_repaint();
    }

    pub(super) fn draw_status(&self, ctx: &Context, screen: Rect) {
        let status = ctx.data(|data| data.get_temp::<Status>(egui::Id::new("capture status")));
        let now = ctx.input(|i| i.time);
        let Some(status) = status.filter(|status| status.until > now) else {
            return;
        };
        ctx.request_repaint_after(Duration::from_secs_f64(status.until - now));
        let (mut primary, mut fill) = self.hint_colors();
        if status.error {
            primary = Color32::WHITE;
            fill = Color32::from_rgba_unmultiplied(204, 51, 51, 230);
        }
        let paint = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("capture status"),
        ));
        let text = paint.layout_no_wrap(tr(status.message), FontId::proportional(13.), primary);
        let size = text.size() + vec2(24., 12.);
        let min = pos2(screen.center().x - size.x / 2., screen.top() + 40.);
        paint.rect_filled(Rect::from_min_size(min, size), 8, fill);
        paint.galley(min + vec2(12., 6.), text, primary);
    }
}
