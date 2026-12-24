//! Match configured actions first. The only other keyboard events are
//! capture cancellation and opt-in, ready-to-display shortcut labels.
use crate::{
    labels::shortcut,
    wire::{Capture, Event, Hotkey, RecordingEvent},
};

#[derive(Default)]
pub(super) struct Bindings {
    pub token: u64,
    pub keys: Vec<Hotkey>,
    pub scroll: Option<(u64, crate::wire::Area)>,
    pub recording: Option<Capture>,
    // Only claimed actions and displayed chords need repeat suppression.
    held: Vec<(u8, u32)>,
    displayed: Option<u8>,
}

impl Bindings {
    pub fn release(&mut self, key: u8) -> bool {
        if self.displayed == Some(key) {
            self.displayed = None
        }
        if let Some(index) = self.held.iter().position(|(vk, _)| *vk == key) {
            self.held.swap_remove(index);
            return true;
        }
        false
    }
    pub fn press(
        &mut self,
        key: u8,
        time: u32,
        mods: u8,
        altgr: bool,
        elevated: impl FnOnce(Option<Capture>) -> bool,
        emit: impl FnOnce(Event) -> bool,
    ) -> bool {
        if let Some(index) = self.held.iter().position(|(vk, _)| *vk == key) {
            if time.wrapping_sub(self.held[index].1) < 2000 {
                self.held[index].1 = time;
                return true;
            }
            self.held.swap_remove(index);
        }
        if altgr {
            return false;
        }
        if let Some(chord) = self
            .keys
            .iter()
            .find(|k| k.key == key && k.modifiers == mods)
        {
            if emit(Event::Hotkey {
                token: self.token,
                id: chord.id,
            }) {
                self.held.push((key, time));
                return true;
            }
            return false;
        }
        if let Some((token, _)) = self.scroll
            && key == 0x1b
        {
            if elevated(None) {
                emit(Event::Escape { token });
            }
            return false;
        }
        if let Some(c) = self.recording
            && c.shortcuts
            && self.displayed != Some(key)
            && let Some(keys) = shortcut(key, mods, altgr)
            && elevated(Some(c))
            && emit(Event::Recording {
                token: c.token,
                event: RecordingEvent::Shortcut { keys },
            })
        {
            self.displayed = Some(key);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_active_chords_are_claimed_and_repeats_are_suppressed() {
        let mut keys = Bindings {
            token: 17,
            keys: vec![Hotkey {
                id: 3,
                key: b'P',
                modifiers: 2,
            }],
            ..Default::default()
        };
        let never = |_| panic!("no recording is active");
        let reject = |_| panic!("unexpected event");
        assert!(!keys.press(b'P', 1, 0, false, never, reject));
        assert!(!keys.press(b'P', 2, 3, true, never, reject));
        assert!(keys.press(b'P', 3, 2, false, never, |event| matches!(
            event,
            Event::Hotkey { token: 17, id: 3 }
        )));
        assert!(keys.press(b'P', 4, 2, false, never, reject));
        assert!(keys.release(b'P'));
        assert!(!keys.release(b'P'));
        assert!(!keys.press(b'P', 5, 2, false, never, |_| false));
        keys.keys.clear();
        assert!(!keys.press(b'P', 6, 2, false, never, reject));
    }
    #[test]
    fn escape_and_recording_are_limited_to_the_requested_context() {
        let mut keys = Bindings {
            scroll: Some((12, [0, 0, 100, 100])),
            ..Default::default()
        };
        let reject = |_| panic!("must not be forwarded");
        assert!(!keys.press(0x1b, 0, 0, false, |_| false, reject));
        let mut cancel = false;
        assert!(!keys.press(
            0x1b,
            1,
            0,
            false,
            |_| true,
            |event| {
                cancel = matches!(event, Event::Escape { token: 12 });
                true
            }
        ));
        assert!(cancel);
        keys.recording = Some(Capture {
            token: 27,
            area: [0, 0, 100, 100],
            clicks: false,
            shortcuts: true,
        });
        for (mods, altgr) in [(0, false), (4, false), (3, true)] {
            assert!(!keys.press(b'E', 2, mods, altgr, |_| panic!(), reject));
        }
        assert!(!keys.press(b'E', 3, 2, false, |_| false, reject));
        let mut labels = vec![];
        assert!(!keys.press(
            b'E',
            4,
            2,
            false,
            |_| true,
            |event| {
                if let Event::Recording {
                    token: 27,
                    event: RecordingEvent::Shortcut { keys },
                } = event
                {
                    labels = keys
                }
                true
            }
        ));
        assert_eq!(labels, ["Ctrl", "E"]);
        assert!(!keys.press(b'E', 5, 2, false, |_| true, reject));
        assert!(!keys.release(b'E'));
    }

    #[test]
    fn command_labels_are_optional_scoped_and_never_consume_input() {
        let mut keys = Bindings::default();
        let reject = |_| panic!("not recording this window");
        let never = |_| panic!("no recording subscription");
        let tab = 0x09;
        assert!(!keys.press(tab, 0, 0, false, never, reject));
        let mut capture = Capture {
            token: 35,
            area: [0, 0, 80, 60],
            clicks: true,
            shortcuts: false,
        };
        keys.recording = Some(capture);
        assert!(!keys.press(tab, 1, 0, false, never, reject));
        capture.shortcuts = true;
        keys.recording = Some(capture);
        assert!(!keys.press(tab, 2, 0, false, |_| false, reject));
        let mut reported = None;
        assert!(!keys.press(
            tab,
            3,
            4,
            false,
            |scope| scope.is_some_and(|c| c.area == capture.area),
            |event| {
                reported = Some(event);
                true
            }
        ));
        assert!(matches!(reported, Some(Event::Recording {
            token: 35, event: RecordingEvent::Shortcut { keys },
        }) if keys == ["Shift", "Tab"]));
        assert!(!keys.press(tab, 4, 4, false, never, reject));
        assert!(!keys.release(tab));
    }
}
