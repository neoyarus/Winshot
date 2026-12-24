//! The left side: a rail of topics, and settings for the chosen topic or the selected item.

use super::icons::Icon;
use super::style::*;
use super::{Dialog, Studio};
use crate::document::Selection;
use crate::model::*;
use crate::raster::{self, Image};
use egui::{Color32, Rect, TextureHandle, Ui, pos2, vec2};
use winshot_resources::{tr, tr_format};

pub const RAIL: f32 = 56.0;
pub const PANEL_WIDTH: f32 = 304.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Background,
    Pointer,
    Zoom,
    Keystrokes,
    Camera,
    Captions,
}

impl Section {
    pub const ALL: [(Self, Icon, &'static str); 6] = [
        (Self::Background, Icon::Picture, "Background"),
        (Self::Pointer, Icon::Pointer, "Pointer"),
        (Self::Zoom, Icon::ZoomIn, "Zoom"),
        (Self::Keystrokes, Icon::Keyboard, "Keystrokes"),
        (Self::Camera, Icon::Person, "Camera"),
        (Self::Captions, Icon::Bubble, "Captions"),
    ];
}

const COLORS: [(&str, [f64; 3]); 12] = [
    ("Charcoal", [0.07, 0.07, 0.08]),
    ("White", [0.95, 0.95, 0.96]),
    ("Navy", [0.11, 0.14, 0.24]),
    ("Plum", [0.20, 0.13, 0.36]),
    ("Red", [0.93, 0.36, 0.33]),
    ("Orange", [0.98, 0.62, 0.23]),
    ("Yellow", [0.98, 0.84, 0.35]),
    ("Green", [0.30, 0.75, 0.45]),
    ("Blue", [0.20, 0.62, 0.95]),
    ("Violet", [0.52, 0.42, 0.96]),
    ("Pink", [0.93, 0.44, 0.70]),
    ("Slate", [0.55, 0.58, 0.62]),
];

fn percent(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

fn percent_or_off(v: f64) -> String {
    if v < 0.01 { tr("Off") } else { percent(v) }
}

fn points(v: f64) -> String {
    format!("{v:.0} pt")
}

fn times(v: f64) -> String {
    format!("{v:.1}×")
}

fn seconds(v: f64) -> String {
    format!("{v:.1}s")
}

fn fine_seconds(v: f64) -> String {
    format!("{v:.2}s")
}

fn labelled<T: Copy>(all: &[T], label: impl Fn(T) -> &'static str) -> Vec<(T, &'static str)> {
    all.iter().map(|v| (*v, label(*v))).collect()
}

/// Every gradient in one texture, eight to a row.
pub struct Swatches {
    texture: TextureHandle,
    pub names: Vec<String>,
}

impl Swatches {
    const COLUMNS: usize = 8;
    const SIZE: usize = 72;

    pub fn new(ctx: &egui::Context) -> Self {
        let names: Vec<_> = raster::gradient_ids().collect();
        let (w, h) = (
            Self::COLUMNS * Self::SIZE,
            names.len().div_ceil(Self::COLUMNS) * Self::SIZE,
        );
        let mut sheet = vec![Color32::TRANSPARENT; w * h];
        for (i, name) in names.iter().enumerate() {
            let mut tile = Image::new(Self::SIZE, Self::SIZE);
            raster::gradient(&mut tile, name);
            let (x, y) = (
                i % Self::COLUMNS * Self::SIZE,
                i / Self::COLUMNS * Self::SIZE,
            );
            for (row, line) in tile.px.chunks_exact(Self::SIZE * 4).enumerate() {
                for (column, p) in line.chunks_exact(4).enumerate() {
                    sheet[(y + row) * w + x + column] = Color32::from_rgb(p[0], p[1], p[2]);
                }
            }
        }
        let image = egui::ColorImage::new([w, h], sheet);
        Self {
            texture: ctx.load_texture("studio gradients", image, Default::default()),
            names,
        }
    }

    fn draw(&self, painter: &egui::Painter, i: usize, to: Rect) {
        let [w, h] = self.texture.size().map(|v| v as f32);
        let size = Self::SIZE as f32;
        let min = pos2(
            (i % Self::COLUMNS) as f32 * size + 0.5,
            (i / Self::COLUMNS) as f32 * size + 0.5,
        );
        let max = min + vec2(size - 1.0, size - 1.0);
        let uv = Rect::from_min_max(pos2(min.x / w, min.y / h), pos2(max.x / w, max.y / h));
        painter.add(
            egui::epaint::RectShape::filled(to, 8, Color32::WHITE)
                .with_texture(self.texture.id(), uv),
        );
    }
}

/// Shows a picture so that it fills a square, cropped rather than stretched.
fn draw_thumbnail(painter: &egui::Painter, texture: Option<&TextureHandle>, to: Rect) {
    let Some(texture) = texture else {
        painter.rect_filled(to, 8, Color32::from_gray(51));
        return;
    };
    let [w, h] = texture.size().map(|v| v as f32);
    let (u, v) = if w > h {
        ((1.0 - h / w) / 2.0, 0.0)
    } else {
        (0.0, (1.0 - w / h) / 2.0)
    };
    let uv = Rect::from_min_max(pos2(u, v), pos2(1.0 - u, 1.0 - v));
    painter
        .add(egui::epaint::RectShape::filled(to, 8, Color32::WHITE).with_texture(texture.id(), uv));
}

impl Studio {
    pub(super) fn show_inspector(&mut self, ui: &mut Ui, area: Rect) {
        ui.painter().rect_filled(area, 0, PANEL);
        for (i, (section, icon, name)) in Section::ALL.into_iter().enumerate() {
            let at = area.min + vec2(9.0, 16.0 + i as f32 * 44.0);
            let mut rail = ui.new_child(
                egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(38.0, 38.0))),
            );
            let active = self.doc.selection.is_none() && self.section == section;
            if icon_button(&mut rail, icon, name, vec2(38.0, 38.0), active).clicked() {
                self.section = section;
                self.doc.selection = None;
            }
        }
        ui.painter().vline(
            area.left() + RAIL,
            area.y_range(),
            egui::Stroke::new(1.0_f32, SEPARATOR),
        );

        let panel =
            Rect::from_min_max(area.min + vec2(RAIL + 1.0, 0.0), area.max).shrink2(vec2(16.0, 0.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(panel));
        ui.set_clip_rect(panel.expand2(vec2(6.0, 0.0)).intersect(ui.clip_rect()));
        ui.add_space(16.0);
        let section = Section::ALL[self.section as usize];
        let title = match self.doc.selection {
            Some(Selection::Zoom(_)) => "Zoom",
            Some(Selection::Censor(_)) => "Blur",
            Some(Selection::Text(_)) => "Text",
            Some(Selection::Cut(_)) => "Cut",
            Some(Selection::Speed(_)) => "Speed",
            Some(Selection::Freeze(_)) => "Freeze Frame",
            Some(Selection::Caption(_)) => "Caption",
            None => section.2,
        };
        ui.label(
            egui::RichText::new(tr(title))
                .font(font(16.0))
                .color(Color32::WHITE),
        );
        ui.add_space(2.0);
        let id = match self.doc.selection {
            Some(selection) => format!("{selection:?}"),
            None => title.into(),
        };
        egui::ScrollArea::vertical()
            .id_salt(&id)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut ui, |ui| {
                // Keeps a focused or dragged control from one item from acting on the next.
                ui.push_id(&id, |ui| match self.doc.selection {
                    Some(selection) => self.item_panel(ui, selection),
                    None => match self.section {
                        Section::Background => self.background_panel(ui),
                        Section::Pointer => self.pointer_panel(ui),
                        Section::Zoom => self.zoom_panel(ui),
                        Section::Keystrokes => self.keystroke_panel(ui),
                        Section::Camera => self.camera_panel(ui),
                        Section::Captions => self.captions_panel(ui),
                    },
                });
                ui.add_space(24.0);
            });
    }

    fn background_panel(&mut self, ui: &mut Ui) {
        if self.doc.project.look.frame.background.kind == BackgroundKind::Wallpaper {
            self.load_wallpapers(ui.ctx());
        }
        let frame = &mut self.doc.project.look.frame;
        toggle(
            ui,
            "Frame the recording",
            Some("Background, padding, rounded corners and shadow"),
            &mut frame.enabled,
        );
        header(ui, "Background");
        let mut kind = frame.background.kind;
        if segments(
            ui,
            None,
            &labelled(BackgroundKind::ALL, BackgroundKind::label),
            &mut kind,
        ) {
            frame.background.kind = kind;
            frame.enabled = true;
            let absolute = frame
                .background
                .image_name
                .as_ref()
                .is_some_and(|n| std::path::Path::new(n).is_absolute());
            if kind == BackgroundKind::Wallpaper && !absolute {
                frame.background.image_name = self
                    .wallpapers
                    .first()
                    .map(|w| w.0.to_string_lossy().into_owned());
            }
        }
        let background = &mut frame.background;
        match kind {
            BackgroundKind::Gradient => {
                let swatches = self.swatches.get_or_insert_with(|| Swatches::new(ui.ctx()));
                let current = swatches
                    .names
                    .iter()
                    .position(|n| *n == background.gradient_id);
                let picked = super::style::swatches(ui, &swatches.names, current, |p, i, to| {
                    swatches.draw(p, i, to)
                });
                if let Some(i) = picked {
                    background.gradient_id = swatches.names[i].clone();
                    frame.enabled = true;
                }
            }
            BackgroundKind::Wallpaper => {
                if self.wallpapers.is_empty() {
                    note(
                        ui,
                        Icon::Info,
                        "No system wallpapers were found. Choose an image instead.",
                    );
                } else {
                    let names: Vec<_> = self
                        .wallpapers
                        .iter()
                        .map(|w| w.0.to_string_lossy().into_owned())
                        .collect();
                    let current = names
                        .iter()
                        .position(|n| Some(n) == background.image_name.as_ref());
                    let picked = swatches(ui, &names, current, |p, i, to| {
                        draw_thumbnail(p, self.wallpapers[i].1.as_ref(), to)
                    });
                    if let Some(i) = picked {
                        background.image_name = Some(names[i].clone());
                        frame.enabled = true;
                    }
                }
            }
            BackgroundKind::Color => {
                let names: Vec<_> = COLORS.iter().map(|c| tr(c.0)).collect();
                let preset =
                    |i: usize| Rgba::new(COLORS[i].1[0], COLORS[i].1[1], COLORS[i].1[2], 1.0);
                let current = (0..COLORS.len()).find(|i| preset(*i) == background.color);
                let picked = swatches(ui, &names, current, |p, i, to| {
                    p.rect_filled(to, 8, color32(preset(i)));
                });
                if let Some(i) = picked {
                    background.color = preset(i);
                    frame.enabled = true;
                }
                if color_row(ui, "Custom color", &mut background.color) {
                    background.color.a = 1.0;
                    frame.enabled = true;
                }
            }
            BackgroundKind::Image => {
                let width = ui.available_width();
                if Pill::new("Choose Image…")
                    .icon(Icon::Picture)
                    .width(width)
                    .show(ui)
                    .clicked()
                {
                    self.open_dialog(Dialog::Background);
                }
            }
        }
        let frame = &mut self.doc.project.look.frame;
        slider(
            ui,
            "Background blur",
            &mut frame.background.blur,
            (0.0, 1.0),
            percent,
        );
        header(ui, "Frame");
        card(ui, |ui| {
            let mut changed = slider(ui, "Padding", &mut frame.padding, (0.0, 0.35), percent);
            changed |= slider(
                ui,
                "Corner radius",
                &mut frame.corner_radius,
                (0.0, 64.0),
                points,
            );
            changed |= slider(ui, "Shadow", &mut frame.shadow, (0.0, 1.0), percent);
            changed |= toggle(ui, "Edge highlight", None, &mut frame.border) && frame.border;
            frame.enabled |= changed;
        });
    }

    fn pointer_panel(&mut self, ui: &mut Ui) {
        let telemetry = &self.doc.source.telemetry;
        if !telemetry.has_pointer() {
            note(
                ui,
                Icon::Info,
                "This video has no recorded pointer data. Recordings made with macshot that open in the editor let you restyle, smooth and resize the pointer after recording.",
            );
            return;
        }
        if telemetry.cursor_in_video {
            note(
                ui,
                Icon::Info,
                "This recording already shows the pointer in its pixels, so it can't be restyled. Zooms can still follow it.",
            );
            return;
        }
        let cursor = &mut self.doc.project.look.cursor;
        toggle(ui, "Show pointer", None, &mut cursor.show);
        segments(
            ui,
            Some("Style"),
            &labelled(CursorAppearance::ALL, CursorAppearance::label),
            &mut cursor.appearance,
        );
        card(ui, |ui| {
            slider(ui, "Size", &mut cursor.size, (0.5, 4.0), times);
            slider(
                ui,
                "Smoothing",
                &mut cursor.smoothing,
                (0.0, 1.0),
                percent_or_off,
            );
            slider(
                ui,
                "Motion blur",
                &mut cursor.motion_blur,
                (0.0, 1.0),
                percent_or_off,
            );
            slider(ui, "Sway", &mut cursor.sway, (0.0, 1.0), percent_or_off);
        });
        if !telemetry.clicks_in_video {
            header(ui, "Clicks");
            card(ui, |ui| {
                segments(
                    ui,
                    None,
                    &labelled(ClickEffect::ALL, ClickEffect::label),
                    &mut cursor.click_effect,
                );
                color_row(ui, "Click color", &mut cursor.click_color);
                toggle(ui, "Press animation", None, &mut cursor.press_bounce);
            });
        }
        header(ui, "Visibility");
        card(ui, |ui| {
            toggle(ui, "Hide when idle", None, &mut cursor.hide_when_idle);
            ui.add_enabled_ui(cursor.hide_when_idle, |ui| {
                slider(
                    ui,
                    "Idle delay",
                    &mut cursor.idle_delay,
                    (0.5, 10.0),
                    seconds,
                );
            });
            toggle(ui, "Hide while typing", None, &mut cursor.hide_while_typing);
            toggle(
                ui,
                "Return to start at the end",
                Some("Makes looping GIFs seamless"),
                &mut cursor.loop_to_start,
            );
        });
    }

    fn zoom_panel(&mut self, ui: &mut Ui) {
        let pointer = self.doc.source.telemetry.has_pointer();
        let width = ui.available_width();
        ui.add_enabled_ui(pointer, |ui| {
            if Pill::new("Auto Zoom")
                .icon(Icon::Sparkles)
                .tone(Tone::Primary)
                .width(width)
                .show(ui)
                .clicked()
            {
                self.auto_zoom();
            }
        });
        note(
            ui,
            Icon::Sparkles,
            if pointer {
                "Creates zooms that follow the pointer wherever you click or type. Adjust or delete them on the timeline."
            } else {
                "Auto Zoom needs pointer data, which macshot records with every new recording. You can still add zooms by double-clicking the zoom lane."
            },
        );
        if self.doc.project.zooms.iter().any(|z| z.is_automatic)
            && Pill::new("Remove Automatic Zooms")
                .icon(Icon::Trash)
                .width(width)
                .show(ui)
                .clicked()
        {
            self.doc.project.zooms.retain(|z| !z.is_automatic);
        }
        header(ui, "Motion");
        let project = &mut self.doc.project;
        let zoom = &mut project.look.zoom;
        card(ui, |ui| {
            slider(
                ui,
                "Default zoom",
                &mut zoom.default_level,
                (MIN_ZOOM, 4.0),
                times,
            );
            if segments(
                ui,
                Some("Transition"),
                &labelled(ZoomTransition::ALL, ZoomTransition::label),
                &mut zoom.transition,
            ) {
                let duration = zoom.transition.duration();
                for item in &mut project.zooms {
                    (item.fade_in, item.fade_out) = (duration, duration * 0.85);
                }
            }
            toggle(
                ui,
                "Connect nearby zooms",
                Some("Pan between zooms instead of zooming out"),
                &mut zoom.connect_zooms,
            );
            slider(
                ui,
                "Motion blur",
                &mut zoom.motion_blur,
                (0.0, 1.0),
                percent_or_off,
            );
            let mut tightness = 1.0 - (zoom.follow_dead_zone - 0.1) / 0.8;
            if slider(ui, "Follow tightness", &mut tightness, (0.0, 1.0), percent) {
                zoom.follow_dead_zone = 0.1 + (1.0 - tightness) * 0.8;
            }
        });
        if !project.zooms.is_empty()
            && Pill::new("Apply Default Zoom to All")
                .width(width)
                .show(ui)
                .clicked()
        {
            let level = project.look.zoom.default_level;
            project.zooms.iter_mut().for_each(|z| z.zoom_level = level);
        }
    }

    fn keystroke_panel(&mut self, ui: &mut Ui) {
        let telemetry = &self.doc.source.telemetry;
        if telemetry.keys.is_empty() || telemetry.shortcuts_in_video {
            note(
                ui,
                Icon::Info,
                if telemetry.shortcuts_in_video {
                    "Keystrokes in this recording are part of the video pixels."
                } else {
                    "Turn on Show Keystrokes before recording. macshot then records them separately so you can style them here."
                },
            );
            return;
        }
        let keys = &mut self.doc.project.look.keystrokes;
        toggle(ui, "Show keystrokes", None, &mut keys.show);
        toggle(
            ui,
            "Shortcuts only",
            Some("Hide ordinary typing, show key combinations"),
            &mut keys.shortcuts_only,
        );
        card(ui, |ui| {
            slider(ui, "Size", &mut keys.size, (0.5, 2.5), times);
            toggle(ui, "Light appearance", None, &mut keys.light_appearance);
        });
        header(ui, "Position");
        position_grid(ui, &mut keys.position);
    }

    fn camera_panel(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let recorded = self.doc.source.telemetry.camera.is_some();
        let has_placement = self
            .doc
            .source
            .telemetry
            .camera_track(&self.doc.project)
            .is_some();
        if !self.has_camera() {
            note(
                ui,
                Icon::Info,
                "Turn on the camera before recording. macshot records it separately so you can move, resize, restyle or hide it here, and shrink it during zooms.",
            );
            if Pill::new("Open Video...")
                .icon(Icon::Person)
                .width(width)
                .show(ui)
                .clicked()
            {
                self.open_dialog(Dialog::Camera);
            }
            return;
        }
        let project = &mut self.doc.project;
        let camera = &mut project.look.camera;
        toggle(ui, "Show camera", None, &mut camera.show);
        segments(
            ui,
            Some("Shape"),
            &labelled(CameraShape::ALL, CameraShape::label),
            &mut camera.shape,
        );
        card(ui, |ui| {
            if slider(ui, "Size", &mut camera.size, (0.08, 0.6), percent) {
                camera.follows_recording = false;
            }
            toggle(ui, "Mirror", None, &mut camera.mirror);
            toggle(ui, "Shrink during zooms", None, &mut camera.shrink_on_zoom);
            toggle(ui, "Shadow", None, &mut camera.shadow);
        });
        header(ui, "Position");
        if has_placement {
            toggle(ui, "Original", None, &mut camera.follows_recording);
        }
        if position_grid(ui, &mut camera.position) {
            camera.follows_recording = false;
        }
        header(ui, "Camera");
        slider(
            ui,
            "Start:",
            &mut project.camera_offset,
            (-10.0, 10.0),
            fine_seconds,
        );
        if Pill::new("Open Video...").width(width).show(ui).clicked() {
            self.open_dialog(Dialog::Camera);
        }
        let project = &mut self.doc.project;
        if project.camera_path.is_some() {
            let label = if recorded {
                "Use Recorded Camera"
            } else {
                "Remove Camera"
            };
            if Pill::new(label)
                .icon(Icon::Trash)
                .width(width)
                .show(ui)
                .clicked()
            {
                (project.camera_path, project.camera_offset) = (None, 0.0);
            }
        }
    }

    fn captions_panel(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let empty = self.doc.project.captions.is_empty();
        if self.doc.source.media.audio_streams == 0 {
            note(ui, Icon::Info, "This recording has no audio to transcribe.");
        } else {
            if self.transcribing.is_some() {
                if Pill::new("Stop")
                    .icon(Icon::Close)
                    .width(width)
                    .show(ui)
                    .clicked()
                {
                    self.transcribing = None;
                    self.say(tr("Cancelled"));
                }
            } else {
                let label = if empty {
                    "Generate Captions"
                } else {
                    "Regenerate Captions"
                };
                let tone = if empty { Tone::Primary } else { Tone::Normal };
                ui.add_enabled_ui(self.track.is_some(), |ui| {
                    if Pill::new(label)
                        .icon(Icon::Waveform)
                        .tone(tone)
                        .width(width)
                        .show(ui)
                        .clicked()
                    {
                        self.generate_captions();
                    }
                });
            }
            note_text(
                ui,
                Icon::Lock,
                &crate::captions::device_text(
                    "Captions are transcribed on this Mac. Nothing is uploaded.",
                ),
            );
        }
        if Pill::new("Add Caption")
            .icon(Icon::Plus)
            .width(width)
            .show(ui)
            .clicked()
        {
            let added = self.doc.add_caption(self.time());
            self.report(added);
        }
        if Pill::new("Import Subtitles (.srt)…")
            .icon(Icon::Document)
            .width(width)
            .show(ui)
            .clicked()
        {
            self.open_dialog(Dialog::ImportSubtitles);
        }
        if empty {
            return;
        }
        let captions = &mut self.doc.project.look.captions;
        toggle(ui, "Show captions", None, &mut captions.show);
        card(ui, |ui| {
            slider(ui, "Size", &mut captions.font_size, (16.0, 120.0), points);
            toggle(ui, "Background", None, &mut captions.background);
            let mut words = captions.max_words as f64;
            if slider(ui, "Words per caption", &mut words, (2.0, 20.0), |v| {
                format!("{v:.0}")
            }) {
                captions.max_words = words.round() as usize;
            }
        });
        header(ui, "Position");
        position_grid(ui, &mut captions.position);
        if Pill::new("Export Subtitles (.srt)…")
            .icon(Icon::Document)
            .width(width)
            .show(ui)
            .clicked()
        {
            self.open_dialog(Dialog::ExportSubtitles);
        }
        if Pill::new("Remove Captions")
            .icon(Icon::Trash)
            .tone(Tone::Danger)
            .width(width)
            .show(ui)
            .clicked()
        {
            self.doc.project.captions.clear();
        }
    }

    fn item_panel(&mut self, ui: &mut Ui, selection: Selection) {
        let width = ui.available_width();
        let pointer = self.doc.source.telemetry.has_pointer();
        let p = &mut self.doc.project;
        match selection {
            Selection::Zoom(id) => {
                let Some(zoom) = p.zooms.iter_mut().find(|z| z.id == id) else {
                    return;
                };
                slider(
                    ui,
                    "Zoom level",
                    &mut zoom.zoom_level,
                    (MIN_ZOOM, MAX_ZOOM),
                    times,
                );
                if pointer
                    && segments(
                        ui,
                        Some("Focus"),
                        &[(false, "Fixed point"), (true, "Follow pointer")],
                        &mut zoom.follows_cursor,
                    )
                {
                    zoom.is_automatic = false;
                }
                card(ui, |ui| {
                    slider(ui, "Zoom in", &mut zoom.fade_in, (0.1, 2.5), fine_seconds);
                    slider(ui, "Zoom out", &mut zoom.fade_out, (0.1, 2.5), fine_seconds);
                });
                note(
                    ui,
                    Icon::Info,
                    "Drag the frame on the preview to choose where the zoom looks.",
                );
            }
            Selection::Censor(id) => {
                let Some(censor) = p.censors.iter_mut().find(|c| c.id == id) else {
                    return;
                };
                segments(
                    ui,
                    Some("Style"),
                    &labelled(CensorStyle::ALL, CensorStyle::label),
                    &mut censor.style,
                );
                note(
                    ui,
                    Icon::Hidden,
                    "Use Solid to hide sensitive information: blur and pixelation can sometimes be reversed.",
                );
            }
            Selection::Text(id) => self.text_panel(ui, id),
            Selection::Cut(id) => {
                let Some(cut) = p.cuts.iter().find(|c| c.id == id) else {
                    return;
                };
                let length = cut.end_time - cut.start_time;
                note_text(
                    ui,
                    Icon::Scissors,
                    &tr_format(
                        "Removes %.1f seconds from the video. Drag its edges on the timeline to adjust.",
                        &[length.into()],
                    ),
                );
            }
            Selection::Speed(id) => {
                let Some(speed) = p.speeds.iter_mut().find(|s| s.id == id) else {
                    return;
                };
                let mut factor = speed.speed_factor;
                if slider(
                    ui,
                    "Speed",
                    &mut factor,
                    (MIN_SPEED, MAX_SPEED),
                    super::timeline::speed_label,
                ) {
                    let common = [0.25, 0.5, 0.75, 1.5, 2.0, 3.0, 4.0, 5.0, 8.0, 10.0];
                    speed.speed_factor = common
                        .into_iter()
                        .find(|c: &f64| (c - factor).abs() < 0.08)
                        .unwrap_or((factor * 20.0).round() / 20.0);
                }
                let presets = [
                    (0.5, "0.5×"),
                    (1.5, "1.5×"),
                    (2.0, "2×"),
                    (4.0, "4×"),
                    (8.0, "8×"),
                ];
                segments(ui, None, &presets, &mut speed.speed_factor);
            }
            Selection::Freeze(id) => {
                let Some(freeze) = p.freezes.iter_mut().find(|f| f.id == id) else {
                    return;
                };
                if slider(
                    ui,
                    "Duration",
                    &mut freeze.hold_duration,
                    (MIN_HOLD, 10.0),
                    seconds,
                ) {
                    freeze.hold_duration =
                        ((freeze.hold_duration * 10.0).round() / 10.0).max(MIN_HOLD);
                }
                note(
                    ui,
                    Icon::Snowflake,
                    "Holds this frame, without sound, before the video continues.",
                );
            }
            Selection::Caption(id) => {
                let Some(caption) = p.captions.iter_mut().find(|c| c.id == id) else {
                    return;
                };
                let edit = egui::TextEdit::multiline(&mut caption.text)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY);
                self.typing |= focusable(ui, edit, &mut self.focus_text);
            }
        }
        if Pill::new("Delete")
            .icon(Icon::Trash)
            .tone(Tone::Danger)
            .width(width)
            .show(ui)
            .clicked()
        {
            self.doc.selection = Some(selection);
            self.doc.delete_selection();
        }
    }

    fn text_panel(&mut self, ui: &mut Ui, id: Id) {
        let Some(text) = self.doc.project.texts.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let original_style = text.style_only();
        let edit = egui::TextEdit::multiline(&mut text.text)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text(tr("Text"));
        self.typing |= focusable(ui, edit, &mut self.focus_text);
        header(ui, "Font");
        let mut index = self
            .families
            .iter()
            .position(|f| *f == text.font_family)
            .unwrap_or(0);
        let families: Vec<_> = self
            .families
            .iter()
            .enumerate()
            .map(|(i, name)| {
                (
                    i,
                    if name == crate::text::SYSTEM_FONT {
                        tr("System")
                    } else {
                        name.clone()
                    },
                )
            })
            .collect();
        if popup_choice(ui, "font", ui.available_width(), &families, &mut index) {
            text.font_family = self.families[index].clone();
        }
        card(ui, |ui| {
            slider(ui, "Size", &mut text.font_size, (12.0, 200.0), points);
            let mut style = (text.bold, text.italic);
            let styles = [
                ((false, false), "Regular"),
                ((true, false), "Bold"),
                ((false, true), "Italic"),
                ((true, true), "Bold Italic"),
            ];
            if segments(ui, None, &styles, &mut style) {
                (text.bold, text.italic) = style;
            }
            segments(
                ui,
                None,
                &labelled(TextAlignment::ALL, TextAlignment::label),
                &mut text.alignment,
            );
        });
        header(ui, "Colors");
        card(ui, |ui| {
            color_row(ui, "Text", &mut text.text_color);
            segments(
                ui,
                Some("Background"),
                &labelled(TextBackground::ALL, TextBackground::label),
                &mut text.bg_style,
            );
            if text.bg_style != TextBackground::None {
                color_row(ui, "Background color", &mut text.bg_color);
            }
            toggle(ui, "Outline", None, &mut text.outline_enabled);
            if text.outline_enabled {
                color_row(ui, "Outline color", &mut text.outline_color);
                slider(
                    ui,
                    "Outline width",
                    &mut text.outline_width,
                    (0.5, 12.0),
                    |v| format!("{v:.1} pt"),
                );
            }
        });
        card(ui, |ui| {
            slider(ui, "Fade in", &mut text.fade_in, (0.0, 2.0), fine_seconds);
            slider(ui, "Fade out", &mut text.fade_out, (0.0, 2.0), fine_seconds);
        });
        note(
            ui,
            Icon::Info,
            "Double-click the text on the preview to edit it.",
        );
        let style = text.style_only();
        if style != original_style {
            self.remember_title(style);
        }
    }
}

/// Shows a text field, moving the focus to it when asked. Returns whether it is being typed in.
fn focusable(ui: &mut Ui, edit: egui::TextEdit, wanted: &mut bool) -> bool {
    let mut output = edit.margin(egui::Margin::symmetric(9, 7)).show(ui);
    if std::mem::take(wanted) {
        output.response.request_focus();
        let all = egui::text::CCursorRange::select_all(&output.galley);
        output.state.cursor.set_char_range(Some(all));
        output.state.store(ui.ctx(), output.response.id);
    }
    output.response.has_focus()
}
