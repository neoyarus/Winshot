use super::{Settings, config, widgets::*};
use crate::{host::Host, operations::Task, preferences::Prefs};
use anyhow::Result;
use egui::*;
use winshot_recording::Device;
use winshot_resources::tr;

/// Microphones and cameras, listed in the background without opening any.
#[derive(Default)]
pub struct Devices {
    lists: [Option<Task<Vec<Device>>>; 2],
    found: [Vec<Device>; 2],
    loaded: [bool; 2],
}

impl Devices {
    fn update(&mut self, isolated: bool, ctx: &Context, prefs: &Prefs) {
        if isolated {
            return;
        }
        if !self.loaded[0] && prefs.flag("recordMicAudio", false) {
            self.loaded[0] = true;
            self.lists[0] = Some(Task::start(winshot_recording::microphones));
        }
        if !self.loaded[1] && prefs.flag("recordWebcam", false) {
            self.loaded[1] = true;
            self.lists[1] = Some(Task::start(winshot_recording::cameras));
        }
        for (task, found) in self.lists.iter_mut().zip(&mut self.found) {
            let Some(list) = task else { continue };
            if let Some(result) = list.poll() {
                *found = result.unwrap_or_default();
                *task = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }
}

/// The items of a device list. A saved device that is not connected stays selected, so it is used once it is back.
fn device_items(devices: &[Device], saved: &str) -> Vec<(String, String)> {
    let mut items = vec![(String::new(), tr("Default"))];
    items.extend(devices.iter().map(|d| (d.id.clone(), d.name.clone())));
    if !items.iter().any(|(id, _)| id == saved) {
        items.push((saved.into(), tr("Device not connected")));
    }
    items
}

fn device_row(ui: &mut Ui, prefs: &mut Prefs, label: &str, key: &str, devices: &[Device]) {
    let saved = prefs.text(key, "");
    let mut id = if key == "selectedMicDeviceUID" {
        winshot_recording::microphone_id(saved).unwrap_or_default()
    } else {
        saved
    }
    .to_owned();
    let items = device_items(devices, &id);
    if row(ui, label, |ui| choose(ui, key, &mut id, &items)) {
        if id.is_empty() {
            prefs.remove(key);
        } else {
            prefs.set(key, id);
        }
    }
}

/// A webcam that was dragged somewhere is not in any corner until one is picked.
fn webcam_position(ui: &mut Ui, prefs: &mut Prefs) {
    let mut items: Vec<_> = CORNERS
        .iter()
        .map(|(id, label)| (Some(*id), tr(label)))
        .collect();
    let saved = prefs.text("webcamPosition", "");
    let mut corner = CORNERS
        .iter()
        .map(|(id, _)| *id)
        .find(|id| *id == saved)
        .or(Some(CORNERS[0].0));
    if config::webcam_center(prefs).is_some() {
        items.push((None, tr("Custom")));
        corner = None;
    }
    if row(ui, "Position:", |ui| {
        choose(ui, "webcamPosition", &mut corner, &items)
    }) && let Some(corner) = corner
    {
        set_webcam_corner(prefs, corner);
    }
}

fn set_webcam_corner(prefs: &mut Prefs, corner: &str) {
    prefs.set("webcamPosition", corner);
    prefs.remove("webcamFreeCenter");
}

impl Settings {
    pub(super) fn recording(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        self.devices.update(host.isolated, ui.ctx(), &host.prefs);

        section(ui, "Output");
        let rates = [
            (15, "15 fps"),
            (24, "24 fps"),
            (30, "30 fps"),
            (60, "60 fps"),
            (120, "120 fps"),
        ];
        choice_number(
            ui,
            &mut host.prefs,
            "Frame rate:",
            "recordingFPS",
            &rates,
            30,
        );
        ui.add_space(2.);
        self.save_folder(ui, host, true);
        ui.add_space(2.);
        self.filename(ui, host, true);

        let prefs = &mut host.prefs;
        section(ui, "Behavior");
        let when_done = [
            ("editor", "Open editor"),
            ("finder", "Show in Finder"),
            ("clipboard", "Copy to clipboard"),
            ("save", "Save + copy to clipboard"),
        ];
        choice(ui, prefs, "When done:", "recordingOnStop", &when_done);
        ui.add_space(2.);
        indented_toggle(
            ui,
            prefs,
            "Editable pointer, clicks and keystrokes",
            "recordEditablePointer",
            true,
        );
        ui.add_space(-6.);
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "When recordings open in the editor, the pointer is recorded separately so you can smooth, resize, restyle or hide it, and add zooms that follow it.",
                ),
            )
        });
        ui.add_space(4.);
        indented_toggle(
            ui,
            prefs,
            "Hide recording controls",
            "hideRecordingHUD",
            false,
        );
        ui.add_space(-6.);
        indented(ui, |ui| {
            hint(ui, tr("Stop recording from the menu bar icon instead."))
        });

        section(ui, "Webcam");
        webcam_position(ui, prefs);
        ui.add_space(2.);
        let mut size = config::webcam_size(prefs).round();
        row(ui, "Size:", |ui| {
            ui.spacing_mut().slider_width = 220.;
            if ui
                .add(
                    Slider::new(&mut size, 80. ..=480.)
                        .step_by(1.)
                        .show_value(false),
                )
                .changed()
            {
                prefs.set("webcamSizePoints", size);
            }
            ui.add_space(12.);
            ui.label(RichText::new(format!("{size} px")).monospace().size(11.));
        });
        let shapes = [("circle", "Circle"), ("roundedRect", "Rounded Rectangle")];
        choice(ui, prefs, "Shape:", "webcamShape", &shapes);
        toggle(
            ui,
            prefs,
            "Snap webcam to corners when moved",
            "webcamSnapToCorners",
            true,
        );

        section(ui, "Scroll Capture");
        let auto = "Auto-scroll (sends synthetic scroll events)";
        toggle(ui, prefs, auto, "scrollAutoScrollEnabled", false);
        ui.add_enabled_ui(prefs.flag("scrollAutoScrollEnabled", false), |ui| {
            let speeds = [(1, "Slow"), (2, "Medium"), (3, "Fast"), (4, "Very fast")];
            choice_number(
                ui,
                prefs,
                "Scroll speed:",
                "scrollAutoScrollSpeed",
                &speeds,
                3,
            );
        });
        let mut height = prefs.int("scrollMaxHeight", 30000).clamp(0, 100_000);
        row(ui, "Max height:", |ui| {
            if number(ui, &mut height, 0..=100_000, 5000, false) {
                prefs.set("scrollMaxHeight", height);
            }
            ui.label(RichText::new(tr("px (0 = unlimited)")).size(12.).weak());
        });
        toggle(
            ui,
            prefs,
            "Detect fixed/sticky headers",
            "scrollFrozenDetection",
            true,
        );

        // Keep the additional shortcuts to the recording overlay's controls below
        // the original output, behavior, webcam and scrolling options.
        section(ui, "Recording Settings");
        indented_toggle(
            ui,
            prefs,
            "Highlight Mouse Clicks",
            "recordMouseHighlight",
            false,
        );
        indented_toggle(ui, prefs, "Show Keystrokes", "recordKeystroke", false);
        indented(ui, |ui| {
            hint(
                ui,
                tr("Shows shortcuts and keys such as Tab, arrows and F5. Excludes typed text."),
            )
        });
        indented_toggle(ui, prefs, "Record System Audio", "recordSystemAudio", false);
        indented_toggle(ui, prefs, "Record Microphone", "recordMicAudio", false);
        if prefs.flag("recordMicAudio", false) {
            device_row(
                ui,
                prefs,
                "Microphone:",
                "selectedMicDeviceUID",
                &self.devices.found[0],
            );
        }

        indented_toggle(ui, prefs, "Webcam Overlay", "recordWebcam", false);
        if prefs.flag("recordWebcam", false) {
            device_row(
                ui,
                prefs,
                &format!("{}:", tr("Camera")),
                "selectedCameraDeviceUID",
                &self.devices.found[1],
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_device_stays_selected() {
        let devices = [Device {
            id: "a".into(),
            name: "Desk".into(),
        }];
        let ids = |saved| {
            device_items(&devices, saved)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(""), ["", "a"]);
        assert_eq!(ids("a"), ["", "a"]);
        assert_eq!(ids("gone"), ["", "a", "gone"]);
    }

    #[test]
    fn a_corner_replaces_a_dragged_position() {
        let mut p = Prefs::default();
        p.set("webcamFreeCenter", [0.3, 0.4]);
        set_webcam_corner(&mut p, "topLeft");
        assert_eq!(p.text("webcamPosition", ""), "topLeft");
        assert_eq!(config::webcam_center(&p), None);
    }
}
