//! The output strip uses the same commands, icons and context menus in both editors.
use super::*;
use egui::{Color32, Pos2, Response, Sense, Vec2, vec2};
use winshot_canvas::Theme;

type Button = (Edit, &'static str, &'static str);

fn buttons(overlay: bool, prefs: &Prefs) -> impl Iterator<Item = Button> + use<> {
    let mut buttons = Vec::with_capacity(12);
    for (cmd, icon, text) in [
        (Edit::Close, "xmark", "Cancel"),
        (
            Edit::Move,
            "arrow.up.and.down.and.arrow.left.and.right",
            "Move Selection",
        ),
        (
            Edit::Detach,
            "arrow.up.forward.app",
            "Open in Editor Window",
        ),
        (Edit::Output(Output::Copy), "doc.on.doc", "Copy"),
        (
            Edit::Output(Output::Save),
            "square.and.arrow.down.fill",
            "Save",
        ),
        (Edit::Share, "square.and.arrow.up", "Share"),
        (
            Edit::Output(Output::Upload),
            "icloud.and.arrow.up",
            "Upload",
        ),
        (Edit::Output(Output::Pin), "pin.fill", "Pin"),
        (Edit::Ocr, "doc.text.viewfinder", "OCR & QR"),
        (Edit::Translate, "translate", "Translate"),
        (Edit::Scroll, "scroll", "Scroll Capture"),
        (Edit::Record, "video.fill", "Record screen"),
    ] {
        if !overlay
            && matches!(
                cmd,
                Edit::Move | Edit::Detach | Edit::Close | Edit::Scroll | Edit::Record
            )
        {
            continue;
        }
        let tag = match cmd {
            Edit::Share => Some(ToolbarAction::Share),
            Edit::Output(Output::Pin) => Some(ToolbarAction::Pin),
            Edit::Output(Output::Upload) => Some(ToolbarAction::Upload),
            Edit::Ocr => Some(ToolbarAction::Ocr),
            Edit::Translate => Some(ToolbarAction::Translate),
            Edit::Scroll => Some(ToolbarAction::ScrollCapture),
            Edit::Record => Some(ToolbarAction::Record),
            _ => None,
        };
        if tag.is_none_or(|tag| tag.enabled(prefs)) {
            buttons.push((cmd, icon, text));
        }
    }
    buttons.into_iter()
}

pub fn size(overlay: bool, prefs: &Prefs) -> Vec2 {
    vec2(40., buttons(overlay, prefs).count() as f32 * 34. + 6.)
}

fn hint(cmd: Edit, label: &str, host: &Host) -> String {
    let prefs = &host.prefs;
    let mut label = if cmd == Edit::Output(Output::Save) {
        if prefs.int("saveAction", 0) == 1 {
            tr("Ask where to save")
        } else {
            let dir = host.paths.save_dir(prefs);
            let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
            format!("{} {name}", tr("Save to"))
        }
    } else {
        tr(label)
    };
    if prefs.flag("showToolShortcutsInTooltips", false) {
        let tool = match cmd {
            Edit::Detach => ToolAction::OpenInEditor,
            Edit::Output(Output::Copy) => ToolAction::Copy,
            Edit::Output(Output::Save) => ToolAction::Save,
            Edit::Output(Output::Upload) => ToolAction::Upload,
            Edit::Output(Output::Pin) => ToolAction::Pin,
            Edit::Ocr => ToolAction::Ocr,
            Edit::Translate => ToolAction::Translate,
            Edit::Scroll => ToolAction::ScrollCapture,
            _ => return label,
        };
        let key = tool.key(prefs);
        if !key.is_empty() {
            label.push_str(&format!(" ({})", key.to_uppercase()));
        }
    }
    label
}

pub fn symbol(
    ui: &mut Ui,
    theme: Theme,
    icon: &'static str,
    label: &str,
    size: Vec2,
    on: bool,
) -> Response {
    button(ui, theme, icon, label, size, on, Sense::click())
}

fn button(
    ui: &mut Ui,
    theme: Theme,
    icon: &'static str,
    label: &str,
    size: Vec2,
    on: bool,
    sense: Sense,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let tint = Color32::from(theme.icon);
    let fill = if response.is_pointer_button_down_on() {
        Color32::from(theme.accent).gamma_multiply(0.6)
    } else if on {
        theme.accent.into()
    } else if response.hovered() || response.has_focus() {
        tint.gamma_multiply(0.12)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 5, fill);
    let glyph = Rect::from_center_size(
        rect.center(),
        Vec2::splat(if size.y < 24. { 13. } else { 15. }),
    );
    crate::gallery::symbol(ui, icon, glyph, if on { Color32::WHITE } else { tint });
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), on, label)
    });
    response.on_hover_text(label)
}

pub fn menu_mark(ui: &Ui, rect: Rect, theme: Theme) {
    let p = rect.right_bottom() - vec2(3., 3.);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![p, p - vec2(4., 0.), p - vec2(0., 4.)],
        Color32::from(theme.icon).gamma_multiply(0.45),
        egui::Stroke::NONE,
    ));
}

pub fn strip<R>(
    ctx: &egui::Context,
    pos: Pos2,
    height: f32,
    theme: Theme,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    egui::Area::new(egui::Id::new(("outputs", ctx.viewport_id())))
        .movable(false)
        .default_size(vec2(40., height))
        .fixed_pos(pos)
        .show(ctx, |ui| {
            ui.set_max_size(vec2(40., height));
            egui::Frame::new()
                .fill(theme.background.into())
                .corner_radius(6)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.set_width(32.);
                    ui.spacing_mut().item_spacing.y = 2.;
                    egui::ScrollArea::vertical()
                        .max_height((height - 8.).max(32.))
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, draw)
                        .inner
                })
                .inner
        })
        .inner
}

impl Document {
    pub fn outputs(
        &mut self,
        ctx: &egui::Context,
        bounds: Rect,
        overlay: bool,
        moving: bool,
        host: &mut Host,
    ) -> Option<Edit> {
        let theme = self.canvas.config.theme;
        strip(ctx, bounds.min, bounds.height(), theme, |ui| {
            let mut action = None;
            for (cmd, icon, text) in buttons(overlay, &host.prefs) {
                let active = cmd == Edit::Move && moving
                    || cmd == Edit::Translate && self.canvas.has_translation();
                let is_move = cmd == Edit::Move;
                let b = button(
                    ui,
                    theme,
                    icon,
                    &hint(cmd, text, host),
                    Vec2::splat(32.),
                    active,
                    if is_move {
                        Sense::drag()
                    } else {
                        Sense::click()
                    },
                );
                if cmd == Edit::Move {
                    let id = copy_guard_id(ctx);
                    let rect = b.rect.intersect(ui.clip_rect());
                    ctx.data_mut(|data| {
                        data.get_temp_mut_or_default::<CopyGuard>(id).move_button = Some(rect);
                    });
                }
                if matches!(
                    cmd,
                    Edit::Translate | Edit::Output(Output::Upload | Output::Save)
                ) {
                    menu_mark(ui, b.rect, theme);
                }
                let prefs = &mut host.prefs;
                let move_pressed = is_move
                    && b.is_pointer_button_down_on()
                    && ui.input(|i| i.pointer.primary_pressed());
                if move_pressed || b.clicked() {
                    action = Some(cmd);
                }
                if cmd == Edit::Translate {
                    b.context_menu(|ui| {
                        egui::ScrollArea::vertical()
                            .max_height(342.)
                            .show(ui, |ui| {
                                for &(code, name) in vision::LANGUAGES {
                                    let current = prefs.text("translateTargetLang", "en") == code;
                                    if ui.selectable_label(current, tr(name)).clicked() {
                                        prefs.set("translateTargetLang", code);
                                        if self.canvas.has_translation() {
                                            action = Some(Edit::Retranslate);
                                        }
                                        ui.close();
                                    }
                                }
                            });
                    });
                } else if cmd == Edit::Output(Output::Upload) {
                    b.context_menu(|ui| {
                        let mut confirm = prefs.flag("uploadConfirmEnabled", false);
                        if ui
                            .checkbox(&mut confirm, tr("Confirm before upload"))
                            .changed()
                        {
                            prefs.set("uploadConfirmEnabled", confirm);
                        }
                    });
                } else if cmd == Edit::Output(Output::Save) {
                    b.context_menu(|ui| {
                        let ask = prefs.int("saveAction", 0) == 1;
                        let label = if ask {
                            tr("Save to default folder")
                        } else {
                            tr("Save As...")
                        };
                        if ui.button(label).clicked() {
                            action = Some(Edit::Output(if ask {
                                Output::SaveToFolder
                            } else {
                                Output::SaveAs
                            }));
                            ui.close();
                        }
                        if ui.button(tr("Save Project As...")).clicked() {
                            action = Some(Edit::ProjectAs);
                            ui.close();
                        }
                    });
                }
            }
            action
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_match_the_original_buttons_and_respect_disabled_actions() {
        let mut prefs = Prefs::default();
        assert_eq!(size(true, &prefs), vec2(40., 414.));
        assert_eq!(size(false, &prefs), vec2(40., 244.));
        assert!(buttons(true, &prefs).all(|(_, icon, _)| winshot_resources::has_icon(icon)));
        prefs.set("enabledActions", [ToolbarAction::Pin as i64]);
        assert_eq!(size(false, &prefs), vec2(40., 108.));
        assert_eq!(
            buttons(false, &prefs).last().unwrap().0,
            Edit::Output(Output::Pin)
        );
    }
}
