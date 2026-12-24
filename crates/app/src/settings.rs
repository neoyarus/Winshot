//! The settings window. It edits [`Host::prefs`] directly, and the host saves them and refreshes the tray.
//!
//! [`configure_canvas`] and [`recording_config`] turn the same preferences into what the canvas and the recorder take.
mod about;
mod capture;
mod config;
mod general;
mod hook;
mod keys;
mod recording;
mod shortcuts;
mod tools;
mod uploads;
mod widgets;

pub use config::{ToolbarAction, configure_canvas, migrate, recording_config};
pub use keys::{ToolAction, tool_action};

use crate::{
    host::{Flow, Host, Layout, Role, View},
    operations::Task,
    platform, style,
};
use anyhow::Result;
use egui::*;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
use std::{collections::HashMap, num::NonZeroIsize, path::PathBuf, time::Instant};
use winshot_resources::{tr, tr_format};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Tab {
    #[default]
    General,
    Capture,
    Shortcuts,
    Tools,
    Recording,
    Uploads,
    About,
}

impl Tab {
    const ALL: [Self; 7] = [
        Self::General,
        Self::Capture,
        Self::Shortcuts,
        Self::Tools,
        Self::Recording,
        Self::Uploads,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Capture => "Capture",
            Self::Shortcuts => "Shortcuts",
            Self::Tools => "Tools",
            Self::Recording => "Recording",
            Self::Uploads => "Uploads",
            Self::About => "About",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::General => "gearshape",
            Self::Capture => "camera.viewfinder",
            Self::Shortcuts => "keyboard",
            Self::Tools => "paintbrush",
            Self::Recording => "record.circle",
            Self::Uploads => "icloud.and.arrow.up",
            Self::About => "info.circle",
        }
    }
}

/// What a file dialog was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    SaveFolder,
    RecordingFolder,
    Export,
    Import,
}

enum Dialog {
    ConfirmImport(PathBuf),
    Message { title: String, text: String },
}

#[derive(Default)]
pub struct Settings {
    tab: Tab,
    /// The history size when the window opened. A smaller one takes effect when it closes, so passing through a
    /// low number while choosing does not delete anything.
    history_limit: Option<usize>,
    recorder: Option<shortcuts::Recorder>,
    uploads: uploads::Form,
    devices: recording::Devices,
    formats: capture::Formats,
    /// Filename examples, with the input each was made from. `{random}` would change every frame otherwise.
    previews: HashMap<&'static str, (String, String)>,
    picker: Option<(Purpose, Task<Option<PathBuf>>)>,
    dialog: Option<Dialog>,
    copied: Option<(String, Instant)>,
}

impl Host {
    pub fn show_settings(&mut self) {
        migrate(&mut self.prefs);
        self.open(Settings::default());
    }
}

impl View for Settings {
    fn layout(&self) -> Layout {
        Layout::window(
            Role::Settings,
            format!("Winshot · {}", tr("Settings")),
            700.,
            640.,
        )
    }

    fn show(&mut self, ctx: &Context, host: &mut Host) -> Result<Flow> {
        self.history_limit.get_or_insert(host.prefs.limit());
        // Everything is drawn before an error ends the frame, or the window would flicker.
        let picked = self.poll_picker(ctx, host);
        self.record_shortcut(ctx, host);
        let close = self.recorder.is_none()
            && ctx.input_mut(|i| {
                i.consume_key(Modifiers::COMMAND, Key::Q)
                    || i.consume_key(Modifiers::COMMAND, Key::W)
            });

        let before = self.tab;
        let mut committed = Ok(());
        TopBottomPanel::top("settings tabs")
            .frame(
                Frame::new()
                    .fill(style::BAR)
                    .inner_margin(Margin::symmetric(8, 6)),
            )
            .show(ctx, |ui| self.tabs(ui));
        if self.tab != before {
            self.stop_recording(host);
            committed = self.uploads.commit(host);
        }
        let credits = TopBottomPanel::bottom("settings footer")
            .frame(
                Frame::new()
                    .fill(style::BAR)
                    .inner_margin(Margin::symmetric(20, 7)),
            )
            .show(ctx, footer)
            .inner;
        let pane = CentralPanel::default()
            .frame(Frame::new().fill(style::PANEL))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt(self.tab)
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        Frame::new()
                            .inner_margin(Margin::symmetric(20, 16))
                            .show(ui, |ui| self.pane(ui, host))
                            .inner
                    })
            })
            .inner
            .inner;
        let dialog = self.show_dialog(ctx, host);
        picked.and(committed).and(credits).and(pane).and(dialog)?;
        Ok(if close { Flow::Close } else { Flow::Keep })
    }

    fn finish(&mut self, host: &mut Host) {
        self.stop_recording(host);
        if let Err(error) = self.uploads.commit(host) {
            host.show_error(error);
        }
        let limit = host.prefs.limit();
        if self.history_limit.is_some_and(|before| limit < before) {
            host.prune_history(limit, host.prefs.by_edit());
        }
    }
}

impl Settings {
    fn tabs(&mut self, ui: &mut Ui) {
        let font = FontId::proportional(11.5);
        let labels = Tab::ALL.map(|tab| tr(tab.label()));
        let widths = labels.each_ref().map(|label| {
            let text = ui
                .painter()
                .layout_no_wrap(label.clone(), font.clone(), style::TEXT);
            (text.size().x + 18.).max(76.)
        });
        let gap = 4.;
        let total = widths.iter().sum::<f32>() + gap * 6.;
        let scale = (ui.available_width() / total).min(1.);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap * scale;
            ui.add_space((ui.available_width() - total * scale).max(0.) / 2.);
            for ((tab, label), width) in Tab::ALL.into_iter().zip(labels).zip(widths) {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width * scale, 50.), Sense::click());
                let selected = self.tab == tab;
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &label)
                });
                if selected || response.hovered() || response.has_focus() {
                    let fill = if selected {
                        Color32::from_white_alpha(28)
                    } else {
                        Color32::from_white_alpha(12)
                    };
                    ui.painter().rect_filled(rect, 7, fill);
                }
                let color = if selected { style::TEXT } else { style::SOFT };
                let icon =
                    Rect::from_center_size(rect.center_top() + vec2(0., 17.), Vec2::splat(22.));
                widgets::paint_symbol(ui, tab.symbol(), icon, color);
                let mut job =
                    text::LayoutJob::simple_singleline(label.clone(), font.clone(), color);
                job.wrap = text::TextWrapping::truncate_at_width(rect.width() - 4.);
                let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
                let at = pos2(
                    rect.center().x - text.size().x / 2.,
                    rect.bottom() - text.size().y - 4.,
                );
                ui.painter().galley(at, text, color);
                if response.clicked() {
                    self.tab = tab;
                }
            }
        });
    }

    fn pane(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        ui.set_width(ui.available_width());
        match self.tab {
            Tab::General => self.general(ui, host),
            Tab::Capture => self.capture(ui, host),
            Tab::Shortcuts => self.shortcuts(ui, host),
            Tab::Tools => self.tools(ui, host),
            Tab::Recording => self.recording(ui, host),
            Tab::Uploads => self.uploads(ui, host),
            Tab::About => self.about(ui, host),
        }
    }

    /// Opens a file dialog owned by this window. The result arrives in [`Self::poll_picker`].
    fn pick(&mut self, purpose: Purpose, host: &Host) {
        if self.picker.is_some() {
            return;
        }
        let owner = Owner(NonZeroIsize::new(host.current_hwnd as isize));
        let folder = match purpose {
            Purpose::RecordingFolder => host.paths.recordings(&host.prefs),
            _ => host.paths.save_dir(&host.prefs),
        };
        let task = Task::start(move || {
            let mut dialog = rfd::FileDialog::new();
            if owner.0.is_some() {
                dialog = dialog.set_parent(&owner);
            }
            let json = |dialog: rfd::FileDialog| dialog.add_filter("JSON (*.json)", &["json"]);
            Ok(match purpose {
                Purpose::SaveFolder | Purpose::RecordingFolder => {
                    let title = tr("Save folder:");
                    dialog = dialog.set_title(title.trim_end_matches([':', '：']));
                    if folder.is_dir() {
                        dialog = dialog.set_directory(folder);
                    }
                    dialog.pick_folder()
                }
                Purpose::Export => json(dialog)
                    .set_title(tr("Export Settings"))
                    .set_file_name(
                        winshot_storage::format_filename("winshot-settings-{date}") + ".json",
                    )
                    .save_file(),
                Purpose::Import => json(dialog).set_title(tr("Import Settings")).pick_file(),
            })
        });
        self.picker = Some((purpose, task));
    }

    fn poll_picker(&mut self, ctx: &Context, host: &mut Host) -> Result<()> {
        let Some((purpose, task)) = &self.picker else {
            return Ok(());
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let Some(result) = task.poll() else {
            return Ok(());
        };
        let purpose = *purpose;
        self.picker = None;
        let Some(mut path) = result? else {
            return Ok(());
        };
        match purpose {
            Purpose::SaveFolder => host.prefs.set("saveDirectory", path),
            Purpose::RecordingFolder => host.prefs.set("recordingSaveDirectory", path),
            Purpose::Export => {
                if path.extension().is_none() {
                    path.set_extension("json");
                }
                host.prefs.export(&path)?;
                self.message(tr("Settings exported"), path.display().to_string());
            }
            Purpose::Import => match host.prefs.clone().import(&path) {
                Ok(()) => self.dialog = Some(Dialog::ConfirmImport(path)),
                Err(error) => self.message(tr("Import failed"), format!("{error:#}")),
            },
        }
        Ok(())
    }

    fn message(&mut self, title: String, text: String) {
        self.dialog = Some(Dialog::Message { title, text });
    }

    fn show_dialog(&mut self, ctx: &Context, host: &mut Host) -> Result<()> {
        let Some(dialog) = &self.dialog else {
            return Ok(());
        };
        let mut import = None;
        let response = Modal::new(Id::new("settings dialog")).show(ctx, |ui| {
            ui.set_width(400.);
            let (title, text) = match dialog {
                Dialog::ConfirmImport(_) => (
                    tr("Replace your current settings?"),
                    tr("Importing will replace your current preferences with the ones in this file. Your save folder, upload credentials, and screenshot history are kept. This cannot be undone."),
                ),
                Dialog::Message { title, text } => (title.clone(), text.clone()),
            };
            ui.label(RichText::new(title).size(16.).strong());
            ui.add(Label::new(RichText::new(text).color(style::SOFT)).wrap().selectable(true));
            ui.add_space(8.);
            let mut close = false;
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if let Dialog::ConfirmImport(path) = dialog {
                    if style::primary(ui, "Import").clicked() {
                        import = Some(path.clone());
                    }
                    close = ui.button(tr("Cancel")).clicked();
                } else {
                    close = style::primary(ui, "OK").clicked();
                }
            });
            close
        });
        if response.inner || response.should_close() || import.is_some() {
            self.dialog = None;
        }
        if let Some(path) = import {
            self.import(ctx, host, path)?;
        }
        Ok(())
    }

    fn import(&mut self, ctx: &Context, host: &mut Host, path: PathBuf) -> Result<()> {
        let starts = |host: &Host| host.prefs.flag("rustLaunchAtLogin", true);
        let (startup, language) = (starts(host), host.prefs.language().to_owned());
        host.prefs.import(&path)?;
        host.prefs
            .init_startup(!host.isolated && platform::legacy_startup());
        migrate(&mut host.prefs);
        if language != host.prefs.language() {
            general::apply_language(ctx, host.prefs.language());
        }
        self.previews.clear();
        // The dialog says the history is kept.
        self.history_limit = Some(host.prefs.limit());
        host.history_changed();
        self.message(tr("Settings imported"), file_name(&path));
        // Last, so the settings count as imported even if Windows refuses this one.
        if starts(host) != startup && !host.isolated {
            platform::startup(starts(host))?;
        }
        Ok(())
    }

    /// A button that puts text on the clipboard and says so for a moment.
    fn copy_button(
        &mut self,
        ui: &mut Ui,
        host: &Host,
        label: &str,
        text: impl FnOnce() -> String,
    ) -> Result<()> {
        let id = ui.next_auto_id().value().to_string();
        let copied = self
            .copied
            .as_ref()
            .is_some_and(|(at, when)| *at == id && when.elapsed().as_millis() < 1500);
        if ui
            .button(tr(if copied { "Copied!" } else { label }))
            .clicked()
        {
            if !host.isolated {
                platform::clipboard::copy_text(&text())?;
            }
            self.copied = Some((id, Instant::now()));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(1500));
        }
        Ok(())
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn footer(ui: &mut Ui) -> Result<()> {
    let text = |text: String| RichText::new(text).size(11.5);
    let mut open = None;
    ui.horizontal(|ui| {
        let credit = tr_format("Based on %@", &["macshot by sw33tLie".into()]);
        let original = "https://github.com/sw33tLie/macshot";
        if ui
            .link(text(credit).color(style::SOFT))
            .on_hover_text(original)
            .clicked()
        {
            open = Some(original);
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui
                .link(text("github.com/neoyarus/Winshot".into()))
                .clicked()
            {
                open = Some("https://github.com/neoyarus/Winshot");
            }
        });
    });
    open.map_or(Ok(()), platform::open_web)
}

/// Lets a file dialog on another thread belong to this window.
struct Owner(Option<NonZeroIsize>);
impl HasWindowHandle for Owner {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        let handle = Win32WindowHandle::new(self.0.ok_or(HandleError::Unavailable)?);
        // Windows checks the handle, so a window that closed in the meantime only leaves the dialog without an owner.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}
impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

#[cfg(test)]
mod tests;
