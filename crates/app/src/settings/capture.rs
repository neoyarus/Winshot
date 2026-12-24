use super::{Purpose, Settings, widgets::*};
use crate::{action::Action, host::Host, operations::Task, preferences::Prefs};
use anyhow::Result;
use egui::*;
use winshot_resources::{tr, tr_format};
use winshot_storage::{DEFAULT_RECORDING_TEMPLATE, DEFAULT_TEMPLATE, Format, NameContext};

const TOKENS: [(&str, &str); 11] = [
    ("{date}", "2026-04-17"),
    ("{time}", "14-22-05"),
    ("{timestamp}", "2026-04-17_14-22-05"),
    ("{unix}", "1745592125"),
    (
        "{window}",
        "Captured window title (screenshots only, blank otherwise)",
    ),
    ("{index}", "Counter for multi-screen captures"),
    ("{random}", "8-character random string (e.g. k3j7x9q2)"),
    ("{app}", "Safari"),
    ("{yyyy}/{MM}/{dd}", "2026/04/17"),
    ("{HH}.{mm}.{ss}", "14.22.05"),
    ("{ms}", "042"),
];

/// HEIC and AVIF depend on installed codecs, which are tried in the background.
#[derive(Default)]
pub struct Formats {
    probe: Option<Task<Vec<Format>>>,
    found: Vec<Format>,
}

impl Formats {
    fn list(&mut self) -> &[Format] {
        if self.found.is_empty() {
            let probe = self.probe.get_or_insert_with(|| {
                Task::start(|| Ok(Format::ALL.into_iter().filter(|f| f.available()).collect()))
            });
            match probe.poll() {
                Some(Ok(found)) => self.found = found,
                Some(Err(_)) => self.found = vec![Format::Png, Format::Jpeg, Format::Webp],
                None => return &[Format::Png, Format::Jpeg, Format::Webp],
            }
            self.probe = None;
        }
        &self.found
    }
}

fn percent(value: f64) -> String {
    tr_format("%d%%", &[(value.round() as i32).into()])
}

/// Swaps an entry of the tray menu with the one before or after it.
fn move_action(prefs: &mut Prefs, index: usize, down: bool) {
    let mut order = prefs.menu_order();
    let other = if down {
        index + 1
    } else {
        index.wrapping_sub(1)
    };
    if index < order.len() && other < order.len() {
        order.swap(index, other);
        prefs.set(
            "captureMenuItemOrder",
            order.iter().map(|a| a.menu_key()).collect::<Vec<_>>(),
        );
    }
}

impl Settings {
    pub(super) fn capture(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        let prefs = &mut host.prefs;
        section(ui, "Capture");
        let path = format!("{} + {}", tr("Save"), tr("Copy Path"));
        let modes = [
            (0, "Save to file"),
            (1, "Copy to clipboard"),
            (2, "Save + copy to clipboard"),
            (4, &path),
            (3, "Do nothing"),
        ];
        choice_number(
            ui,
            prefs,
            "Enter / Quick Capture:",
            "quickCaptureMode",
            &modes,
            1,
        );
        indented_toggle(
            ui,
            prefs,
            "Also open in Editor",
            "quickCaptureOpenEditor",
            false,
        );
        indented_toggle(
            ui,
            prefs,
            "Close editor after copying",
            "closeEditorAfterCopy",
            false,
        );
        let pins = [(0, "Center of screen"), (1, "Original capture position")];
        choice_number(ui, prefs, "Pin position:", "pinPlacement", &pins, 0);
        let ocr = [
            (0, "Show window + copy to clipboard"),
            (1, "Show window only"),
            (2, "Copy to clipboard only"),
        ];
        choice_number(ui, prefs, "OCR & QR Capture:", "ocrAction", &ocr, 0);
        ui.add_space(4.);

        indented_toggle(
            ui,
            prefs,
            "Open in Editor right after selection",
            "openEditorAfterSelection",
            false,
        );
        indented_toggle(ui, prefs, "Play sound on capture", "playCopySound", true);
        indented_toggle(
            ui,
            prefs,
            "Start captures in move mode",
            "startCapturesInMoveMode",
            false,
        );
        if indented_toggle(
            ui,
            prefs,
            "Remember last selected tool",
            "rememberLastTool",
            true,
        ) && !prefs.flag("rememberLastTool", true)
        {
            prefs.remove("lastUsedTool");
        }
        indented_toggle(
            ui,
            prefs,
            "Show floating thumbnail after capture",
            "showFloatingThumbnail",
            true,
        );
        indented(ui, |ui| thumbnail(ui, prefs));
        indented_toggle(
            ui,
            prefs,
            "Fit image in preview (letterbox)",
            "thumbnailLetterbox",
            false,
        );
        indented_toggle(
            ui,
            prefs,
            "Show snap alignment guides",
            "snapGuidesEnabled",
            true,
        );
        indented_toggle(
            ui,
            prefs,
            "Snap selection edges to image boundaries",
            "boundarySnapEnabled",
            true,
        );
        indented_toggle(
            ui,
            prefs,
            "Enhance browser and Electron element snapping",
            "browserElementSnapEnabled",
            true,
        );
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "Builds the target app's accessibility tree in Element mode. Disable this if a browser or Electron app becomes slow or has input issues.",
                ),
            )
        });
        indented_toggle(
            ui,
            prefs,
            "Capture mouse cursor in screenshot",
            "captureCursor",
            false,
        );
        indented_toggle(
            ui,
            prefs,
            "Double-click selection to copy",
            "doubleClickToCopy",
            true,
        );
        indented_toggle(
            ui,
            prefs,
            "Hide capture instructions",
            "hideCaptureInstructions",
            false,
        );
        indented_toggle(
            ui,
            prefs,
            "Disable shadow outside selection",
            "disableSelectionOutsideShadow",
            false,
        );

        section(ui, "Output");
        let actions = [(0, "Save to default folder"), (1, "Ask where to save")];
        choice_number(ui, prefs, "Save action:", "saveAction", &actions, 0);
        self.save_folder(ui, host, false);
        indented_toggle(ui, &mut host.prefs, "Copy Path", "copyPathAfterSave", false);
        self.filename(ui, host, false);
        self.image_format(ui, &mut host.prefs);

        history(ui, host);

        section(ui, "Menu Bar Order");
        indented(ui, |ui| {
            hint(
                ui,
                tr("Choose the order of capture actions in the macshot menu bar menu."),
            );
            menu_order(ui, &mut host.prefs);
        });
        Ok(())
    }

    fn image_format(&mut self, ui: &mut Ui, prefs: &mut Prefs) {
        if self.formats.found.is_empty() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        let available = self.formats.list();
        let formats: Vec<_> = available
            .iter()
            .map(|f| (*f, f.display_name().to_owned()))
            .collect();
        let saved = prefs.get::<Format>("imageFormat").unwrap_or_default();
        let mut format = if available.contains(&saved) {
            saved
        } else {
            Format::Png
        };
        if row(ui, "Image format:", |ui| {
            choose(ui, "imageFormat", &mut format, &formats)
        }) {
            prefs.set("imageFormat", format);
        }
        ui.add_enabled_ui(format != Format::Png, |ui| {
            let key = "clipboardIncludesImageFormat";
            indented_toggle(
                ui,
                prefs,
                "Also copy to the clipboard in this format",
                key,
                false,
            );
            indented(ui, |ui| {
                hint(ui, tr("PNG is always included so every app can paste"))
            });
            let mut quality = (prefs.num("imageQuality", 0.85) * 100.)
                .round()
                .clamp(10., 100.);
            row(ui, "Quality:", |ui| {
                if ui
                    .add(
                        Slider::new(&mut quality, 10. ..=100.)
                            .step_by(1.)
                            .show_value(false),
                    )
                    .changed()
                {
                    prefs.set("imageQuality", quality / 100.);
                }
                ui.label(percent(quality));
            });
        });
        indented_toggle(
            ui,
            prefs,
            "Save at standard resolution (1x)",
            "downscaleRetina",
            false,
        );
        indented(ui, |ui| {
            hint(
                ui,
                tr("Halves dimensions on Retina displays, ~4x smaller files"),
            )
        });
    }

    pub(super) fn save_folder(&mut self, ui: &mut Ui, host: &mut Host, recording: bool) {
        let chosen = host.prefs.path("recordingSaveDirectory").is_some();
        let folder = if recording {
            host.paths.recordings(&host.prefs)
        } else {
            host.paths.save_dir(&host.prefs)
        };
        let full = if recording && !chosen {
            tr("Same as screenshots")
        } else {
            folder.display().to_string()
        };
        row(ui, "Save folder:", |ui| {
            Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .corner_radius(5)
                .inner_margin(Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    let width = if recording { 176. } else { 224. };
                    ui.set_width(width);
                    let shown = shorten(ui, &full, width, 13.);
                    ui.add(Label::new(RichText::new(shown).size(13.)).truncate())
                        .on_hover_text(full);
                });
            if ui
                .add_enabled(self.picker.is_none(), Button::new(tr("Browse…")))
                .clicked()
            {
                self.pick(
                    if recording {
                        Purpose::RecordingFolder
                    } else {
                        Purpose::SaveFolder
                    },
                    host,
                );
            }
            if recording && ui.button(tr("Clear")).clicked() {
                host.prefs.remove("recordingSaveDirectory");
            }
        });
    }

    pub(super) fn filename(&mut self, ui: &mut Ui, host: &mut Host, recording: bool) {
        let (key, fallback) = if recording {
            ("recordingFilenameTemplate", DEFAULT_RECORDING_TEMPLATE)
        } else {
            ("filenameTemplate", DEFAULT_TEMPLATE)
        };
        let mut template = host.prefs.string(key, fallback);
        row(ui, "Filename:", |ui| {
            let field = text_field(ui, &mut template, fallback, 260.);
            if field.changed() {
                host.prefs.set(key, &template);
            }
            info(
                ui,
                "Show available filename tokens",
                "Filename Template Tokens",
                "The file extension is appended automatically. Slashes and colons in {window} become dashes.",
                &TOKENS,
            );
            let reset = ui.button(tr("Reset")).clicked();
            if reset || (field.lost_focus() && template.trim().is_empty()) {
                host.prefs.set(key, fallback);
                template = fallback.into();
            }
        });
        let extension = if recording {
            "mp4"
        } else {
            host.prefs
                .get::<Format>("imageFormat")
                .unwrap_or_default()
                .extension()
        };
        let input = format!("{template}.{extension}");
        let (made_from, preview) = self.previews.entry(key).or_default();
        if *made_from != input || preview.is_empty() {
            let names = NameContext::preview(recording);
            let output = names
                .relative_path(&template)
                .to_string_lossy()
                .replace('\\', "/");
            *preview = format!("{output}.{extension}");
            *made_from = input;
        }
        ui.add_space(-4.);
        indented(ui, |ui| {
            let full = format!("{} {preview}", tr("Preview:"));
            let shown = shorten(ui, &full, ui.available_width() - 12., 10.);
            hint(ui, shown).on_hover_text(full)
        });
    }
}

fn thumbnail(ui: &mut Ui, prefs: &mut Prefs) {
    ui.spacing_mut().item_spacing.y = 8.;
    let mut seconds = prefs.int("thumbnailAutoDismiss", 5).clamp(0, 60);
    row(ui, "  Dismiss after:", |ui| {
        if number(ui, &mut seconds, 0..=60, 1, true) {
            prefs.set("thumbnailAutoDismiss", seconds);
        }
        ui.label(RichText::new(tr("sec (0 = never)")).size(11.).weak());
    });
    let mut stack = prefs.flag("thumbnailStacking", true);
    let stacking = [
        (true, tr("Stack (keep all)")),
        (false, tr("Replace (show only latest)")),
    ];
    if row(ui, "  Multiple previews:", |ui| {
        choose(ui, "thumbnailStacking", &mut stack, &stacking)
    }) {
        prefs.set("thumbnailStacking", stack);
    }
    let click = [
        ("dismiss", "Dismiss"),
        ("openEditor", "Open in Editor"),
        ("copy", "Copy & dismiss"),
        ("nothing", "Do nothing"),
    ];
    choice(
        ui,
        prefs,
        "  Click on preview:",
        "thumbnailClickAction",
        &click,
    );
    let edit = [
        ("dismiss", "Close preview"),
        ("keep", "Keep in stack"),
        ("returnAfterClose", "Return to stack when editor closes"),
    ];
    choice(
        ui,
        prefs,
        "  When opened in Editor:",
        "thumbnailEditBehavior",
        &edit,
    );
    choice(ui, prefs, "  Position:", "thumbnailCorner", &CORNERS);
    let mut scale = prefs.num("thumbnailScale", 1.).clamp(0.5, 2.);
    row(ui, "  Preview size:", |ui| {
        if ui
            .add(Slider::new(&mut scale, 0.5..=2.).show_value(false))
            .changed()
        {
            prefs.set("thumbnailScale", scale);
        }
        ui.label(
            RichText::new(percent(scale * 100.))
                .monospace()
                .size(11.)
                .weak(),
        );
    });
}

fn history(ui: &mut Ui, host: &mut Host) {
    let prefs = &mut host.prefs;
    let mut size = prefs.int("historySize", 10).clamp(0, 50);
    row(ui, "History size:", |ui| {
        ui.add_enabled_ui(!prefs.flag("historyUnlimited", false), |ui| {
            if number(ui, &mut size, 0..=50, 1, true) {
                prefs.set("historySize", size);
            }
            ui.label(RichText::new(tr("(0 = off)")).size(11.).weak());
        });
        toggle(ui, prefs, "Unlimited", "historyUnlimited", false);
    });
    let reordered = indented_toggle(
        ui,
        prefs,
        "Order history by last edit",
        "historyOrderByLastEdit",
        true,
    );
    if reordered {
        host.history_changed();
    }
    indented(ui, |ui| {
        hint(
            ui,
            tr("Edited screenshots move to the top. Off keeps them in capture order."),
        )
    });
}

fn menu_order(ui: &mut Ui, prefs: &mut Prefs) {
    let order = prefs.menu_order();
    let last = order.len() - 1;
    group(ui, |ui| {
        for (index, action) in order.into_iter().enumerate() {
            ui.push_id(action.menu_key(), |ui| {
                ui.horizontal(|ui| {
                    symbol(ui, menu_symbol(action), 18.);
                    ui.label(tr(action.name()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (name, tooltip, down, enabled) in [
                            ("chevron.down", "Move down", true, index < last),
                            ("chevron.up", "Move up", false, index > 0),
                        ] {
                            ui.add_enabled_ui(enabled, |ui| {
                                if small_button(ui, name, tooltip, 24.).clicked() {
                                    move_action(prefs, index, down);
                                }
                            });
                        }
                    });
                });
            });
        }
    });
    if ui.button(tr("Reset to default")).clicked() {
        prefs.remove("captureMenuItemOrder");
    }
}

/// The symbols of the tray menu.
fn menu_symbol(action: Action) -> &'static str {
    match action {
        Action::Area => "crop",
        Action::Screen => "desktopcomputer",
        Action::Ocr => "text.viewfinder",
        Action::Quick => "square.and.arrow.down",
        Action::Last => "arrow.counterclockwise.circle",
        _ => "scroll",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_entries_move_and_stop_at_the_ends() {
        let mut p = Prefs::default();
        move_action(&mut p, 0, true);
        assert_eq!(p.menu_order()[..2], [Action::Screen, Action::Area]);
        assert_eq!(p.json()["captureMenuItemOrder"][0], "captureScreen");
        move_action(&mut p, 1, false);
        assert_eq!(p.menu_order(), Action::CAPTURES);
        for (index, down) in [(0, false), (5, true), (99, true)] {
            move_action(&mut p, index, down);
            assert_eq!(p.menu_order(), Action::CAPTURES);
        }
    }

    #[test]
    fn menu_symbols_exist() {
        for action in Action::CAPTURES {
            assert!(
                winshot_resources::has_icon(menu_symbol(action)),
                "{action:?}"
            );
        }
    }
}
