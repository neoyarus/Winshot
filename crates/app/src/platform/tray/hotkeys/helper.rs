//! Only configured shortcuts cross the helper connection. Each replacement gets a
//! fresh channel, so a late callback cannot trigger a new binding or survive suspension.

use super::{Action, Chord, HELPER_HOTKEY};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::collections::HashMap;
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};
use winshot_elevated::{Hotkey, MAX_HOTKEYS};

type Shortcut = (i32, Action, Chord);

pub(super) struct Bindings {
    pub(super) session: u64,
    actions: HashMap<u16, Action>,
    events: Receiver<u16>,
}

impl Bindings {
    pub(super) fn install(hwnd: HWND, session: u64, local: &mut Vec<Shortcut>) -> Option<Self> {
        let hwnd = hwnd as isize;
        Self::bind(session, local, |keys, sender| {
            winshot_elevated::bind_hotkeys(session, keys, move |id| {
                if sender.try_send(id).is_ok() {
                    // Window messages can come from other apps. No id is trusted from one.
                    unsafe { PostMessageW(hwnd as HWND, HELPER_HOTKEY, 0, 0) };
                }
            })
        })
    }

    /// Leave all shortcuts local on failure and keep unsupported chords local on success.
    fn bind(
        session: u64,
        local: &mut Vec<Shortcut>,
        request: impl FnOnce(Vec<Hotkey>, Sender<u16>) -> bool,
    ) -> Option<Self> {
        if session == 0 {
            return None;
        }
        let mut actions = HashMap::new();
        let mut keys = vec![];
        for &(id, action, chord) in local.iter() {
            let key = Hotkey {
                id: id as u16,
                key: chord.key_code,
                modifiers: chord.modifiers,
            };
            if key.allowed() {
                actions.insert(key.id, action);
                keys.push(key);
                if keys.len() == MAX_HOTKEYS {
                    break;
                }
            }
        }
        // An empty set releases the previous shortcuts while Settings records a new one.
        let (sender, events) = bounded(MAX_HOTKEYS);
        if !request(keys, sender) {
            return None;
        }
        local.retain(|&(id, _, _)| !actions.contains_key(&(id as u16)));
        Some(Self {
            session,
            actions,
            events,
        })
    }

    pub(super) fn pending(&self, session: u64) -> Vec<Action> {
        if session != self.session {
            return vec![];
        }
        self.events
            .try_iter()
            .filter_map(|id| self.actions.get(&id).copied())
            .collect()
    }

    pub(super) fn clear(self) {
        if !self.actions.is_empty() && self.session == winshot_elevated::session_id() {
            let _ = winshot_elevated::bind_hotkeys(self.session, vec![], |_| {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::tray::hotkeys::{CTRL, SHIFT};

    fn shortcuts() -> Vec<Shortcut> {
        vec![
            (11, Action::Area, Chord::new(b'X', CTRL | SHIFT)),
            (12, Action::Screen, Chord::new(b'S', SHIFT)),
            (13, Action::History, Chord::new(0x2c, 0)),
        ]
    }

    #[test]
    fn only_accepted_shortcuts_leave_the_local_tray() {
        let mut local = shortcuts();
        let remote = Bindings::bind(1, &mut local, |keys, events| {
            assert_eq!(keys.iter().map(|k| k.id).collect::<Vec<_>>(), [11, 13]);
            for id in [11, 12, 13, 99] {
                events.try_send(id).unwrap();
            }
            true
        })
        .unwrap();
        assert_eq!(local, [shortcuts()[1]]);
        assert_eq!(remote.pending(1), [Action::Area, Action::History]);
        assert!(remote.pending(1).is_empty());
    }

    #[test]
    fn disconnection_or_a_failed_replacement_leaves_all_keys_local() {
        let mut local = shortcuts();
        assert!(Bindings::bind(0, &mut local, |_, _| unreachable!()).is_none());
        assert!(Bindings::bind(1, &mut local, |_, _| false).is_none());
        assert_eq!(local, shortcuts());
    }

    #[test]
    fn old_events_cannot_cross_sessions_or_suspension() {
        let mut old = None;
        let active = Bindings::bind(1, &mut shortcuts(), |_, events| {
            old = Some(events);
            true
        })
        .unwrap();
        let old = old.unwrap();
        old.try_send(11).unwrap();
        assert!(active.pending(0).is_empty());
        assert!(active.pending(2).is_empty());
        let suspended = Bindings::bind(1, &mut vec![], |keys, _| {
            assert!(keys.is_empty());
            true
        })
        .unwrap();
        drop(active);
        assert!(old.try_send(11).is_err());
        assert!(suspended.pending(1).is_empty());
    }

    #[test]
    fn excess_bindings_remain_local() {
        let mut local: Vec<_> = (0..=MAX_HOTKEYS)
            .map(|n| {
                let key = b'A' + (n % 26) as u8;
                let modifiers = 1 + (n / 26) as u8;
                ((n + 1) as i32, Action::Area, Chord::new(key, modifiers))
            })
            .collect();
        let last = *local.last().unwrap();
        Bindings::bind(1, &mut local, |keys, _| {
            assert_eq!(keys.len(), MAX_HOTKEYS);
            true
        })
        .unwrap();
        assert_eq!(local, [last]);
    }
}
