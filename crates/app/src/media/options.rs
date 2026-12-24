//! Settings for this recording only. Changes in the setup bar don't replace
//! the defaults in Settings. Camera placement and the device toggles persist.
use super::{Config, Prefs, adjusted_config, tr};
use egui::{self, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    Editor,
    Explorer,
    Clipboard,
    Save,
}

impl Destination {
    fn name(self) -> &'static str {
        match self {
            Self::Editor => "editor",
            Self::Explorer => "finder",
            Self::Clipboard => "clipboard",
            Self::Save => "save",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Editor => "Open editor",
            Self::Explorer => "Show in Finder",
            Self::Clipboard => "Copy to clipboard",
            Self::Save => "Save + copy to clipboard",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub fps: u32,
    pub gif_fps: u32,
    pub destination: Destination,
    pub delay: u32,
    pub hide_hud: bool,
}
impl Options {
    pub fn new(prefs: &Prefs) -> Self {
        let config = super::recording_config(prefs, false);
        Self {
            fps: config.fps,
            gif_fps: config.gif.fps,
            destination: match prefs.text("recordingOnStop", "editor") {
                "finder" => Destination::Explorer,
                "save" => Destination::Save,
                "clipboard" => Destination::Clipboard,
                _ => Destination::Editor,
            },
            delay: prefs.delay(),
            hide_hud: prefs.flag("hideRecordingHUD", false),
        }
    }

    pub fn config(&self, prefs: &Prefs, gif: bool, scale: f32) -> Config {
        // Both formats first make an MP4. Keep both tracks until the user has
        // decided whether to mix them, including GIFs that open in Studio.
        let mut config = if self.destination.name() == prefs.text("recordingOnStop", "editor") {
            adjusted_config(prefs, false, scale)
        } else {
            let mut local = prefs.clone();
            local.set("recordingOnStop", self.destination.name());
            adjusted_config(&local, false, scale)
        };
        config.audio_tracks = winshot_recording::AudioTracks::Separate;
        config.fps = self.fps;
        config.gif.fps = self.gif_fps;
        if gif {
            config.gif.scale = 1. / scale.max(1.);
        }
        config
    }

    pub fn menu(&mut self, button: &egui::Response, prefs: &mut Prefs, gif: &mut bool) {
        egui::Popup::menu(button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(240.);
                ui.spacing_mut().item_spacing = egui::vec2(6., 4.);
                ui.spacing_mut().interact_size.y = 24.;
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(12.));
                egui::Grid::new("record-settings")
                    .min_col_width(72.)
                    .spacing([6., 4.])
                    .show(ui, |ui| {
                        ui.label(tr("FPS:"));
                        picker(ui, "fps", &mut self.fps, [15, 30, 60, 120], |rate| {
                            rate.to_string()
                        });
                        ui.end_row();
                        ui.label(tr("When done:"));
                        picker(
                            ui,
                            "destination",
                            &mut self.destination,
                            [
                                Destination::Editor,
                                Destination::Explorer,
                                Destination::Clipboard,
                                Destination::Save,
                            ],
                            |value| tr(value.label()),
                        );
                        ui.end_row();
                        ui.label(tr("Delay:"));
                        picker(ui, "delay", &mut self.delay, [0, 3, 5, 10, 30], |seconds| {
                            if seconds == 0 {
                                tr("None")
                            } else {
                                format!("{seconds} s")
                            }
                        });
                        ui.end_row();
                        if prefs.flag("recordWebcam", false) {
                            ui.label(tr("Cam pos:"));
                            let mut saved = prefs.string("webcamPosition", "bottomRight");
                            let free = prefs.get::<[f32; 2]>("webcamFreeCenter").is_some();
                            egui::ComboBox::from_id_salt("cam-pos")
                                .width(148.)
                                .selected_text(if free {
                                    tr("Custom")
                                } else {
                                    corner(&saved).into()
                                })
                                .show_ui(ui, |ui| {
                                    for pos in ["bottomLeft", "bottomRight", "topLeft", "topRight"]
                                    {
                                        if ui
                                            .selectable_label(!free && saved == pos, corner(pos))
                                            .clicked()
                                        {
                                            saved = pos.to_owned();
                                            prefs.set("webcamPosition", pos);
                                            prefs.remove("webcamFreeCenter");
                                        }
                                    }
                                });
                            ui.end_row();
                            ui.label(tr("Cam size:"));
                            let mut size = super::recording_config(prefs, false)
                                .webcam
                                .map_or(120, |w| w.size);
                            ui.spacing_mut().slider_width = 148.;
                            if ui
                                .add(egui::Slider::new(&mut size, 80..=480).show_value(false))
                                .changed()
                            {
                                prefs.set("webcamSizePoints", size);
                            }
                            ui.end_row();
                            ui.label(tr("Cam shape:"));
                            let before = prefs.text("webcamShape", "circle") != "roundedRect";
                            let mut round = before;
                            picker(ui, "shape", &mut round, [true, false], |value| {
                                if value { "●".into() } else { "▢".into() }
                            });
                            if round != before {
                                prefs.set(
                                    "webcamShape",
                                    if round { "circle" } else { "roundedRect" },
                                );
                            }
                            ui.end_row();
                        }
                        ui.label("");
                        ui.checkbox(&mut self.hide_hud, tr("Hide controls"));
                        ui.end_row();
                        // Keep the Rust format override available off the main strip.
                        ui.label(tr("Format:"));
                        picker(ui, "format", gif, [false, true], |is_gif| {
                            if is_gif { "GIF".into() } else { "MP4".into() }
                        });
                        ui.end_row();
                        if *gif {
                            ui.label("GIF FPS");
                            picker(
                                ui,
                                "gif-fps",
                                &mut self.gif_fps,
                                [5, 10, 15, 20, 24, 30],
                                |rate| rate.to_string(),
                            );
                            ui.end_row();
                        }
                    });
            });
    }
}

fn corner(position: &str) -> &'static str {
    match position {
        "bottomLeft" => "↙",
        "topLeft" => "↖",
        "topRight" => "↗",
        _ => "↘",
    }
}

fn picker<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    id: &str,
    value: &mut T,
    choices: [T; N],
    label: impl Fn(T) -> String,
) {
    egui::ComboBox::from_id_salt(id)
        .width(148.)
        .selected_text(label(*value))
        .show_ui(ui, |ui| {
            for choice in choices {
                ui.selectable_value(value, choice, label(choice));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_overrides_leave_the_saved_defaults_unchanged() {
        let mut prefs = Prefs::default();
        prefs.set("recordingOnStop", "finder");
        prefs.set("recordMicAudio", true);
        prefs.set("recordSystemAudio", true);
        let defaults = prefs.clone();
        let mut session = Options::new(&prefs);
        session.destination = Destination::Editor;
        session.fps = 60;
        session.gif_fps = 20;
        let movie = session.config(&prefs, false, 1.5);
        assert!(movie.write_sidecar && movie.microphone && movie.system_audio);
        assert_eq!(movie.fps, 60);
        let gif = session.config(&prefs, true, 1.5);
        assert!(gif.write_sidecar && gif.microphone && gif.system_audio);
        assert_eq!(gif.gif.fps, 20);
        session.destination = Destination::Explorer;
        let direct = session.config(&prefs, true, 2.);
        assert!(!direct.write_sidecar && direct.show_cursor);
        assert!(direct.microphone && direct.system_audio);
        assert_eq!(
            direct.audio_tracks,
            winshot_recording::AudioTracks::Separate
        );
        assert_eq!(direct.gif.scale, 0.5);
        assert_eq!(defaults, prefs);
    }
}
