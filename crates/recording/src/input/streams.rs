//! Merge optional administrator events with the recorder's local input.
//! Only the local recording hook produces ordinary keys and modifier changes.

use crate::{Config, Region, clock};
use std::{collections::VecDeque, sync::mpsc::Sender};
use winshot_elevated::{RecordingEvent, RecordingGuard, subscribe_recording};

#[derive(Clone)]
pub struct Input {
    pub time: i64,
    pub event: Event,
    elevated: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    Click { x: i32, y: i32, button: u8 },
    Key { modifiers: Modifiers, text: String },
    Modifiers(Modifiers),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(pub u8);

impl Modifiers {
    pub const CTRL: u8 = 1;
    pub const ALT: u8 = 2;
    pub const SHIFT: u8 = 4;
    pub const WIN: u8 = 8;
    pub const CAPS: u8 = 16;
    pub const ALT_GR: u8 = 32;

    const LABELS: [(u8, &str); 5] = [
        (Self::CTRL, "Ctrl"),
        (Self::ALT, "Alt"),
        (Self::SHIFT, "Shift"),
        (Self::WIN, "Win"),
        (Self::CAPS, "Caps Lock"),
    ];

    pub fn shortcut(self) -> bool {
        self.0 & (Self::CTRL | Self::ALT | Self::WIN) != 0
    }

    pub fn label(self, text: &str, separator: &str) -> String {
        Self::LABELS
            .into_iter()
            .filter(|(bit, _)| self.0 & bit != 0)
            .map(|(_, name)| name)
            .chain((!text.is_empty()).then_some(text))
            .collect::<Vec<_>>()
            .join(separator)
    }
}

impl From<RecordingEvent> for Event {
    fn from(event: RecordingEvent) -> Self {
        match event {
            RecordingEvent::Click { x, y, button } => Self::Click { x, y, button },
            RecordingEvent::Shortcut { mut keys } => {
                let text = keys.pop().unwrap_or_default();
                let modifiers = Modifiers::LABELS
                    .into_iter()
                    .filter(|(_, label)| keys.iter().any(|key| key == label))
                    .fold(0, |mask, (bit, _)| mask | bit);
                Self::Key {
                    modifiers: Modifiers(modifiers),
                    text,
                }
            }
        }
    }
}

impl Input {
    pub fn local(event: impl Into<Event>) -> Self {
        Self {
            time: clock::now(),
            event: event.into(),
            elevated: false,
        }
    }

    pub fn for_tracker(&self, config: &Config, poll_buttons: bool) -> bool {
        match &self.event {
            // The tracker already samples buttons when the local hook failed.
            Event::Click { .. } => !poll_buttons,
            Event::Key { .. } => config.record_shortcuts,
            Event::Modifiers(_) => false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct RecordingScope {
    area: [i32; 4],
    pub clicks: bool,
    pub shortcuts: bool,
    pub keyboard: Option<Keyboard>,
}

#[derive(Clone, Copy)]
pub struct Keyboard {
    pub show_all: bool,
    pub editable: bool,
}

impl RecordingScope {
    pub fn new(config: &Config, region: Region) -> Self {
        let editable = config.write_sidecar && config.record_shortcuts;
        let shortcuts = config.show_shortcuts || editable;
        Self {
            area: [
                region.x,
                region.y,
                region.x.saturating_add_unsigned(region.width),
                region.y.saturating_add_unsigned(region.height),
            ],
            clicks: config.write_sidecar || config.highlight_clicks,
            shortcuts,
            keyboard: shortcuts.then_some(Keyboard {
                show_all: config.show_all_keystrokes,
                editable,
            }),
        }
    }

    pub fn subscribe(self, send: Sender<Input>) -> Option<RecordingGuard> {
        subscribe_recording(self.area, self.clicks, self.shortcuts, move |event| {
            if self.accepts(&event) {
                let _ = send.send(Input {
                    time: clock::now(),
                    event: event.into(),
                    elevated: true,
                });
            }
        })
    }

    fn accepts(self, event: &RecordingEvent) -> bool {
        let [left, top, right, bottom] = self.area;
        match event {
            RecordingEvent::Click { x, y, button } => {
                self.clicks
                    && (1..=3).contains(button)
                    && (left..right).contains(x)
                    && (top..bottom).contains(y)
            }
            RecordingEvent::Shortcut { keys } => {
                self.shortcuts && winshot_elevated::valid_shortcut(keys)
            }
        }
    }
}

/// Around a foreground change both sources can see the same action. Match
/// just one identical event from the other source, preserving double clicks.
#[derive(Default)]
pub struct RecentInputs(VecDeque<Input>);

impl RecentInputs {
    pub fn duplicate(&mut self, input: &Input) -> bool {
        const WINDOW: u64 = (clock::SECOND / 20) as u64;
        self.0.retain(|old| old.time.abs_diff(input.time) <= WINDOW);
        if let Some(index) = self
            .0
            .iter()
            .position(|old| old.elevated != input.elevated && same_event(&old.event, &input.event))
        {
            self.0.remove(index);
            return true;
        }
        if self.0.len() == 16 {
            self.0.pop_front();
        }
        self.0.push_back(input.clone());
        false
    }
}

fn same_event(a: &Event, b: &Event) -> bool {
    match (a, b) {
        (
            Event::Key {
                modifiers: am,
                text: at,
            },
            Event::Key {
                modifiers: bm,
                text: bt,
            },
        ) => am == bm && at.eq_ignore_ascii_case(bt),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Region = Region {
        x: -80,
        y: -5,
        width: 100,
        height: 65,
    };

    fn shortcut(keys: &[&str]) -> RecordingEvent {
        RecordingEvent::Shortcut {
            keys: keys.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn click(button: u8) -> RecordingEvent {
        RecordingEvent::Click { x: 0, y: 0, button }
    }

    #[test]
    fn accepts_only_requested_effects_in_physical_pixels() {
        let mut config = Config {
            write_sidecar: false,
            record_shortcuts: true,
            ..Config::default()
        };
        let scope = RecordingScope::new(&config, AREA);
        assert!(!scope.clicks && !scope.shortcuts);
        assert!(!scope.accepts(&shortcut(&["Ctrl", "C"])));
        assert!(!scope.accepts(&click(1)));

        config.highlight_clicks = true;
        let scope = RecordingScope::new(&config, AREA);
        assert_eq!(scope.area, [-80, -5, 20, 60]);
        for button in 1..=3 {
            assert!(scope.accepts(&click(button)));
        }
        assert!(!scope.accepts(&click(0)));
        assert!(!scope.accepts(&click(4)));
        for (x, y, inside) in [
            (-80, -5, true),
            (19, 59, true),
            (-81, -5, false),
            (-80, -6, false),
            (20, 59, false),
            (19, 60, false),
        ] {
            assert_eq!(
                scope.accepts(&RecordingEvent::Click { x, y, button: 1 }),
                inside
            );
        }
        config.highlight_clicks = false;
        config.write_sidecar = true;
        let scope = RecordingScope::new(&config, AREA);
        assert!(scope.clicks && scope.shortcuts);
    }

    #[test]
    fn accepts_only_completed_shortcuts_and_keeps_overlay_and_sidecar_separate() {
        let mut config = Config {
            show_shortcuts: true,
            ..Config::default()
        };
        let scope = RecordingScope::new(&config, AREA);
        for keys in [
            &["Ctrl", "Shift", "S"][..],
            &["Enter"],
            &["Shift", "Tab"],
            &["F24"],
            &["←"],
            &["Alt", "Tab"],
            &["Win", "←"],
            &["Ctrl", "Alt", "Shift", "Win", "F24"],
            &["Shift", "Win", "Page Up"],
        ] {
            assert!(scope.accepts(&shortcut(keys)));
        }
        for keys in [
            &[][..],
            &["A"],
            &["Shift", "A"],
            &["Space"],
            &["Shift", "Space"],
            &["F25"],
            &["Shift", "Shift", "Tab"],
            &["AltGr", "Q"],
            &["Ctrl", "Ctrl", "A"],
            &["Ctrl", "Shift"],
            &["Alt", "Ctrl", "X"],
            &["Alt", "F25"],
            &["Win", "\n"],
            &["Ctrl", "some text"],
        ] {
            assert!(!scope.accepts(&shortcut(keys)), "{keys:?}");
        }
        let mut input = Input {
            time: 0,
            event: shortcut(&["Ctrl", "S"]).into(),
            elevated: true,
        };
        assert!(!input.for_tracker(&config, false));
        config.record_shortcuts = true;
        assert!(input.for_tracker(&config, false));
        input.event = click(1).into();
        assert!(input.for_tracker(&config, false));
        assert!(!input.for_tracker(&config, true));
    }

    #[test]
    fn matches_once_across_sources_and_preserves_repeats() {
        let mut seen = RecentInputs::default();
        let mut duplicate = |millis: i64, elevated, event: RecordingEvent| {
            seen.duplicate(&Input {
                time: millis * (clock::SECOND / 1000),
                elevated,
                event: event.into(),
            })
        };
        assert!(!duplicate(0, false, click(1)));
        assert!(!duplicate(1, false, click(1)));
        assert!(!duplicate(2, true, click(2)));
        assert!(duplicate(3, true, click(1)));
        assert!(duplicate(4, true, click(1)));
        assert!(!duplicate(5, true, click(1)));
        assert!(!duplicate(100, false, click(1)));
        let keys = || shortcut(&["Ctrl", "V"]);
        assert!(!duplicate(101, true, keys()));
        assert!(!duplicate(102, true, keys()));
        assert!(duplicate(103, false, keys()));
        assert!(duplicate(104, false, keys()));
        assert!(!duplicate(105, false, keys()));
    }

    #[test]
    fn all_keys_needs_show_keystrokes_and_modifier_updates_never_reach_the_sidecar() {
        let mut config = Config {
            show_all_keystrokes: true,
            ..Config::default()
        };
        assert!(RecordingScope::new(&config, AREA).keyboard.is_none());
        config.show_shortcuts = true;
        let keyboard = RecordingScope::new(&config, AREA).keyboard.unwrap();
        assert!(keyboard.show_all && !keyboard.editable);
        config.show_shortcuts = false;
        config.write_sidecar = true;
        config.record_shortcuts = true;
        let keyboard = RecordingScope::new(&config, AREA).keyboard.unwrap();
        assert!(keyboard.show_all && keyboard.editable);
        let typed = Input::local(Event::Key {
            modifiers: Modifiers::default(),
            text: "a".into(),
        });
        let held = Input::local(Event::Modifiers(Modifiers(Modifiers::SHIFT)));
        assert!(typed.for_tracker(&config, false));
        assert!(!held.for_tracker(&config, false));
        assert!(!RecordingScope::new(&config, AREA).accepts(&shortcut(&["a"])));
    }
}
