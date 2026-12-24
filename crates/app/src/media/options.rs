//! Settings for this recording only. Changes in the setup bar don't replace
//! the defaults in Settings. Camera placement and the device toggles persist.
use super::{Config, Prefs, adjusted_config, icon_button, tr};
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
        let mut local = prefs.clone();
        local.set("recordingOnStop", self.destination.name());
        // GIF has no audio even when Studio will receive an editable MP4.
        if gif {
            local.set("recordMicAudio", false);
            local.set("recordSystemAudio", false);
        }
        let mut config = adjusted_config(
            &local,
            gif && self.destination != Destination::Editor,
            scale,
        );
        config.fps = self.fps;
        config.gif.fps = self.gif_fps;
        config
    }

    pub fn menu(&mut self, ui: &mut Ui, prefs: &mut Prefs) {
        let button = icon_button(ui, "gearshape", "Recording Settings", self.delay > 0);
        egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_min_width(218.);
                ui.spacing_mut().item_spacing.y = 7.;
                ui.strong(tr("When done:"));
                for dest in [
                    Destination::Editor,
                    Destination::Explorer,
                    Destination::Clipboard,
                    Destination::Save,
                ] {
                    ui.selectable_value(&mut self.destination, dest, tr(dest.label()));
                }
                ui.separator();
                ui.label(tr("Delay:"));
                ui.horizontal(|ui| {
                    for seconds in [0, 3, 5, 10, 30] {
                        let title = if seconds == 0 {
                            tr("None")
                        } else {
                            format!("{seconds} s")
                        };
                        ui.selectable_value(&mut self.delay, seconds, title);
                    }
                });
                ui.add_enabled_ui(!prefs.flag("hideMenuBarIcon", false), |ui| {
                    ui.checkbox(&mut self.hide_hud, tr("Hide recording controls"));
                });
                if prefs.flag("recordWebcam", false) {
                    ui.separator();
                    ui.strong(tr("Webcam"));
                    let saved = prefs.string("webcamPosition", "bottomRight");
                    let free = prefs.get::<[f32; 2]>("webcamFreeCenter").is_some();
                    ui.horizontal(|ui| {
                        for (pos, label) in [
                            ("topLeft", "↖"),
                            ("topRight", "↗"),
                            ("bottomLeft", "↙"),
                            ("bottomRight", "↘"),
                        ] {
                            if ui.selectable_label(!free && saved == pos, label).clicked() {
                                prefs.set("webcamPosition", pos);
                                prefs.remove("webcamFreeCenter");
                            }
                        }
                        ui.separator();
                        let round = prefs.text("webcamShape", "circle") != "roundedRect";
                        for (on, shape, label) in
                            [(round, "circle", "●"), (!round, "roundedRect", "▢")]
                        {
                            if ui.selectable_label(on, label).clicked() {
                                prefs.set("webcamShape", shape);
                            }
                        }
                    });
                    let mut size = super::recording_config(prefs, false)
                        .webcam
                        .map_or(120, |w| w.size);
                    if ui
                        .add(egui::Slider::new(&mut size, 80..=480).suffix(" pt"))
                        .changed()
                    {
                        prefs.set("webcamSizePoints", size);
                    }
                }
            });
    }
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
        assert!(gif.write_sidecar && !gif.microphone && !gif.system_audio);
        assert_eq!(gif.gif.fps, 20);
        session.destination = Destination::Explorer;
        let direct = session.config(&prefs, true, 2.);
        assert!(!direct.write_sidecar && direct.show_cursor);
        assert_eq!(direct.gif.scale, 0.5);
        assert_eq!(defaults, prefs);
    }
}
