//! Recording setup input menus. Right-clicking a button lists that kind of
//! device on a worker. It never opens an audio client or starts a video source.

use super::camera::CameraPreview;
use crate::{operations::Task, preferences::Prefs};
use egui::{Button, Popup, PopupCloseBehavior, Response, ScrollArea, Ui};
use std::time::Duration;
use winshot_recording::Device;
use winshot_resources::tr;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Microphone,
    Camera,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice<'a> {
    Off,
    Default,
    Device(&'a str),
}

impl Input {
    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Microphone => ("recordMicAudio", "selectedMicDeviceUID"),
            Self::Camera => ("recordWebcam", "selectedCameraDeviceUID"),
        }
    }

    fn selection(self, prefs: &Prefs) -> Choice<'_> {
        let (flag, id) = self.keys();
        let saved = prefs.text(id, "");
        let saved = match self {
            Self::Microphone => winshot_recording::microphone_id(saved).unwrap_or_default(),
            Self::Camera => saved,
        };
        match (prefs.flag(flag, false), saved) {
            (false, _) => Choice::Off,
            (_, "") => Choice::Default,
            (_, saved) => Choice::Device(saved),
        }
    }

    fn apply(self, prefs: &mut Prefs, choice: Choice<'_>, camera: &mut CameraPreview) {
        let before = self.selection(prefs);
        if before == choice {
            return;
        }
        if self == Self::Camera {
            camera.device_changed(before != Choice::Off, choice != Choice::Off);
        }
        let (flag, id) = self.keys();
        prefs.set(flag, choice != Choice::Off);
        match choice {
            // Remember the preferred input when recording is disabled.
            Choice::Off => {}
            Choice::Default => prefs.remove(id),
            Choice::Device(value) => prefs.set(id, value),
        }
    }

    fn enumerate(self) -> anyhow::Result<Catalog> {
        let (devices, default) = match self {
            Self::Microphone => (winshot_recording::microphones()?, default_microphone()),
            Self::Camera => {
                let devices = winshot_recording::cameras()?;
                // Reader::open uses the first activation with no saved ID.
                let default = devices.first().map(|d| d.id.clone());
                (devices, default)
            }
        };
        Ok(Catalog { devices, default })
    }
}

/// Match the recorder's multimedia role. Looking up an endpoint ID does
/// not require activating an audio client or asking for any samples.
fn default_microphone() -> Option<String> {
    use windows::Win32::{
        Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eMultimedia},
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            CoUninitialize,
        },
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let id = (|| {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = devices
                .GetDefaultAudioEndpoint(eCapture, eMultimedia)
                .ok()?;
            let id = device.GetId().ok()?;
            if id.is_null() {
                return None;
            }
            let value = id.to_string().ok();
            CoTaskMemFree(Some(id.0.cast()));
            value
        })();
        CoUninitialize();
        id
    }
}

struct Catalog {
    devices: Vec<Device>,
    default: Option<String>,
}

impl Catalog {
    fn find(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id.eq_ignore_ascii_case(id))
    }
}

#[derive(Default)]
enum List {
    #[default]
    Closed,
    Loading(Task<Catalog>),
    Ready(Catalog),
    Failed(String),
    Isolated,
}

impl List {
    fn update(&mut self, input: Input, allow_live: bool) {
        if !allow_live || cfg!(test) {
            *self = Self::Isolated;
            return;
        }
        if matches!(self, Self::Closed | Self::Isolated) {
            *self = Self::Loading(Task::start(move || input.enumerate()));
        }
        if let Self::Loading(task) = self
            && let Some(result) = task.poll()
        {
            *self = match result {
                Ok(catalog) => Self::Ready(catalog),
                Err(e) => Self::Failed(format!("{e:#}")),
            };
        }
    }

    fn close(&mut self) {
        // Avoid launching overlapping scans when a menu is reopened while
        // its worker is still running. Refresh completed lists on each open.
        if let Self::Loading(task) = self
            && task.poll().is_none()
        {
            return;
        }
        *self = Self::Closed;
    }

    fn show(&self, ui: &mut Ui, input: Input, selected: Choice<'_>) -> Option<Choice<'_>> {
        ui.set_width((ui.ctx().content_rect().width() - 32.).clamp(100., 292.));
        ui.strong(tr(match input {
            Input::Microphone => "Microphone",
            Input::Camera => "Camera",
        }));
        if ui
            .selectable_label(selected == Choice::Off, tr("None"))
            .clicked()
        {
            return Some(Choice::Off);
        }
        ui.separator();
        let catalog = match self {
            Self::Ready(c) => Some(c),
            _ => None,
        };
        let default = catalog.and_then(|c| c.find(c.default.as_deref()?));
        let mut label = tr("Default");
        if let Some(device) = default {
            label.push_str(" · ");
            label.push_str(&device.name);
        }
        let available = catalog.is_some_and(|c| !c.devices.is_empty());
        if ui
            .add_enabled(
                available,
                Button::selectable(selected == Choice::Default, &label).truncate(),
            )
            .on_hover_text(label)
            .clicked()
        {
            return Some(Choice::Default);
        }
        if let Choice::Device(id) = selected
            && !catalog.is_some_and(|c| c.find(id).is_some())
        {
            let title = if catalog.is_some() {
                "Device not connected"
            } else {
                "Selected device"
            };
            ui.add_enabled(false, Button::selectable(true, tr(title)))
                .on_disabled_hover_text(id);
        }
        match self {
            Self::Ready(c) if !c.devices.is_empty() => {
                let mut choice = None;
                ScrollArea::vertical().max_height(210.).show(ui, |ui| {
                    for d in &c.devices {
                        let active =
                            matches!(selected, Choice::Device(id) if d.id.eq_ignore_ascii_case(id));
                        if ui
                            .add(Button::selectable(active, &d.name).truncate())
                            .on_hover_text(&d.name)
                            .clicked()
                        {
                            choice = Some(Choice::Device(&d.id));
                        }
                    }
                });
                return choice;
            }
            Self::Ready(_) => {
                ui.weak(tr(match input {
                    Input::Camera => "No cameras found",
                    Input::Microphone => "No microphones found",
                }));
            }
            Self::Isolated => {
                ui.weak(tr("Devices are disabled in isolated mode"));
            }
            Self::Loading(_) | Self::Closed => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(tr("Looking for devices…"));
                });
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
            Self::Failed(error) => {
                ui.label(tr("Could not list devices")).on_hover_text(error);
            }
        }
        None
    }
}

#[derive(Default)]
pub(super) struct DevicePicker {
    microphone: List,
    camera: List,
}

impl DevicePicker {
    pub(super) fn menu(
        &mut self,
        response: &Response,
        key: &str,
        prefs: &mut Prefs,
        allow_live: bool,
        camera: &mut CameraPreview,
    ) {
        let (input, list) = match key {
            "recordMicAudio" => (Input::Microphone, &mut self.microphone),
            "recordWebcam" => (Input::Camera, &mut self.camera),
            _ => return,
        };
        if !response.enabled() {
            list.close();
            return;
        }
        response.clone().on_hover_text(tr(match input {
            Input::Microphone => "Right-click to choose a microphone",
            Input::Camera => "Right-click to choose a camera",
        }));
        let shown = Popup::context_menu(response)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                list.update(input, allow_live);
                if let Some(choice) = list.show(ui, input, input.selection(prefs)) {
                    input.apply(prefs, choice, camera);
                    ui.close();
                    ui.ctx().request_repaint();
                } else if matches!(list, List::Failed(_) | List::Ready(_))
                    && ui.button(tr("Refresh")).clicked()
                {
                    *list = List::Closed;
                    ui.ctx().request_repaint();
                }
            });
        if shown.is_none() {
            list.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::recording_config;
    use egui::{CentralPanel, Context, Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

    #[test]
    fn off_remembers_the_preference_and_default_tracks_the_system() {
        let mut prefs = Prefs::default();
        let mut preview = CameraPreview::default();
        let mic = Input::Microphone;
        let camera = Input::Camera;
        mic.apply(&mut prefs, Choice::Device("headset"), &mut preview);
        camera.apply(&mut prefs, Choice::Device("camera-2"), &mut preview);
        let config = recording_config(&prefs, false);
        assert!(config.microphone);
        assert_eq!(config.microphone_device.as_deref(), Some("headset"));
        assert_eq!(config.webcam.unwrap().device.as_deref(), Some("camera-2"));
        assert!(!recording_config(&prefs, true).microphone);
        for input in [camera, mic] {
            input.apply(&mut prefs, Choice::Off, &mut preview);
            assert!(matches!(input.selection(&prefs), Choice::Off));
        }
        let off = recording_config(&prefs, false);
        assert!(!off.microphone && off.webcam.is_none());
        assert_eq!(prefs.text("selectedCameraDeviceUID", ""), "camera-2");
        assert_eq!(prefs.text("selectedMicDeviceUID", ""), "headset");
        for input in [camera, mic] {
            input.apply(&mut prefs, Choice::Default, &mut preview);
            assert!(matches!(input.selection(&prefs), Choice::Default));
        }
        let config = recording_config(&prefs, false);
        assert!(config.microphone && config.microphone_device.is_none());
        assert!(config.webcam.unwrap().device.is_none());
    }

    #[test]
    fn synthetic_right_click_shows_only_the_requested_menu_and_never_scans() {
        for (key, enabled, allowed) in [
            ("recordWebcam", true, false),
            ("recordMicAudio", true, true),
            ("recordMicAudio", false, true),
            ("recordSystemAudio", true, true),
        ] {
            let mut prefs = Prefs::default();
            let mut preview = CameraPreview::default();
            let mut picker = DevicePicker::default();
            let ctx = Context::default();
            let mut frame = |events| {
                let mut pos = Pos2::ZERO;
                let _ = ctx.run(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            let response = ui.add_enabled(enabled, Button::new("input"));
                            pos = response.rect.center();
                            picker.menu(&response, key, &mut prefs, allowed, &mut preview);
                        });
                    },
                );
                pos
            };
            let pos = frame(vec![]);
            frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
            let expected = |target| enabled && target == key;
            assert_eq!(
                matches!(picker.camera, List::Isolated),
                expected("recordWebcam")
            );
            assert_eq!(
                matches!(picker.microphone, List::Isolated),
                expected("recordMicAudio")
            );
            assert!(matches!(Input::Microphone.selection(&prefs), Choice::Off));
            assert!(matches!(Input::Camera.selection(&prefs), Choice::Off));
        }
    }

    fn labels(list: List) -> Vec<String> {
        fn collect(shape: &Shape, texts: &mut Vec<String>) {
            match shape {
                Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                Shape::Vec(v) => v.iter().for_each(|s| collect(s, texts)),
                _ => {}
            }
        }
        let output = Context::default().run(Default::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let choice = list.show(ui, Input::Camera, Choice::Device("disconnected"));
                assert!(choice.is_none());
            });
        });
        let mut texts = Vec::new();
        output
            .shapes
            .iter()
            .for_each(|s| collect(&s.shape, &mut texts));
        texts
    }

    #[test]
    fn device_names_and_disconnected_selection_are_distinct_from_scan_errors() {
        let ready = labels(List::Ready(Catalog {
            devices: vec![
                Device {
                    id: "a".into(),
                    name: "Desk camera".into(),
                },
                Device {
                    id: "b".into(),
                    name: "External camera".into(),
                },
            ],
            default: Some("B".into()),
        }));
        assert!(ready.contains(&tr("None")));
        assert!(ready.contains(&tr("Device not connected")));
        assert!(ready.contains(&"Desk camera".into()));
        assert!(ready.contains(&format!("{} · External camera", tr("Default"))));
        let empty = labels(List::Ready(Catalog {
            devices: vec![],
            default: None,
        }));
        assert!(empty.contains(&tr("No cameras found")));
        let failed = labels(List::Failed("Synthetic error".into()));
        assert!(failed.contains(&tr("Could not list devices")));
        assert!(!failed.contains(&tr("Device not connected")));
    }
}
