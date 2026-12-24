use super::{Event, Keyboard, Modifiers};
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
use winshot_elevated::command_keycap;

const MODIFIER_KEYS: [(VIRTUAL_KEY, u8); 8] = [
    (VK_LCONTROL, Modifiers::CTRL),
    (VK_RCONTROL, Modifiers::CTRL),
    (VK_LMENU, Modifiers::ALT),
    (VK_RMENU, Modifiers::ALT),
    (VK_LSHIFT, Modifiers::SHIFT),
    (VK_RSHIFT, Modifiers::SHIFT),
    (VK_LWIN, Modifiers::WIN),
    (VK_RWIN, Modifiers::WIN),
];

pub(super) struct Keys {
    held: [bool; 256],
    caps: bool,
    mode: Keyboard,
}

impl Keys {
    pub(super) fn start(mode: Keyboard) -> Self {
        Self {
            held: std::array::from_fn(|key| is_down(key as u16)),
            caps: unsafe { GetKeyState(VK_CAPITAL.0.into()) & 1 != 0 },
            mode,
        }
    }

    pub(super) fn event(&mut self, key: &KBDLLHOOKSTRUCT, down: bool) -> Option<Event> {
        let vk = u8::try_from(key.vkCode).ok()?;
        if down {
            // The local hook may miss a release while an elevated window has focus.
            for (virtual_key, _) in MODIFIER_KEYS {
                if virtual_key.0 != u16::from(vk) {
                    self.held[usize::from(virtual_key.0)] = is_down(virtual_key.0);
                }
            }
            self.held[usize::from(vk)] &= is_down(vk.into());
        }
        self.press(vk, key.scanCode, down, translate)
    }

    fn press(
        &mut self,
        vk: u8,
        scan: u32,
        down: bool,
        text_for_key: impl FnOnce(u8, u32, Modifiers) -> Option<String>,
    ) -> Option<Event> {
        let was_down = std::mem::replace(&mut self.held[usize::from(vk)], down);
        if was_down && down {
            return None;
        }
        let modifier =
            vk == VK_CAPITAL.0 as u8 || MODIFIER_KEYS.iter().any(|(key, _)| key.0 == u16::from(vk));
        if vk == VK_CAPITAL.0 as u8 && down {
            self.caps = !self.caps;
        }
        let modifiers = self.modifiers();
        if modifier {
            return self.mode.show_all.then_some(Event::Modifiers(modifiers));
        }
        if !down || !(modifiers.shortcut() || self.mode.show_all || self.mode.editable) {
            return None;
        }
        let text = if vk == VK_SPACE.0 as u8 {
            "Space".into()
        } else if let Some(name) = command_keycap(vk) {
            name.into()
        } else {
            text_for_key(vk, scan, modifiers)?
        };
        Some(Event::Key {
            modifiers: Modifiers(modifiers.0 & !(Modifiers::CAPS | Modifiers::ALT_GR)),
            text,
        })
    }

    fn modifiers(&self) -> Modifiers {
        let mut flags = MODIFIER_KEYS
            .into_iter()
            .filter(|(key, _)| self.held[usize::from(key.0)])
            .fold(0, |mask, (_, bit)| mask | bit);
        if self.caps {
            flags |= Modifiers::CAPS;
        }
        if self.held[usize::from(VK_RMENU.0)] && flags & Modifiers::CTRL != 0 {
            flags |= Modifiers::ALT_GR;
        }
        Modifiers(flags)
    }
}

fn is_down(key: u16) -> bool {
    (unsafe { GetAsyncKeyState(key.into()) }) < 0
}

fn translation_state(modifiers: Modifiers) -> [u8; 256] {
    let mut state = [0; 256];
    if modifiers.0 & Modifiers::SHIFT != 0 {
        state[usize::from(VK_SHIFT.0)] = 0x80;
    }
    if modifiers.0 & Modifiers::CAPS != 0 {
        state[usize::from(VK_CAPITAL.0)] = 1;
    }
    if modifiers.0 & Modifiers::ALT_GR != 0 {
        for key in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
            state[usize::from(key.0)] = 0x80;
        }
    }
    state
}

fn translate(vk: u8, scan: u32, modifiers: Modifiers) -> Option<String> {
    let mut text = [0; 8];
    let count = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        // Do not consume the foreground layout's pending dead key.
        ToUnicodeEx(
            u32::from(vk),
            scan,
            &translation_state(modifiers),
            &mut text,
            4,
            Some(GetKeyboardLayout(thread)),
        )
    };
    if count == 0 {
        return vk.is_ascii_uppercase().then(|| char::from(vk).to_string());
    }
    let text = &text[..count.unsigned_abs().min(8) as usize];
    let end = text
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(text.len());
    (end > 0).then(|| String::from_utf16_lossy(&text[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(show_all: bool, editable: bool) -> Keys {
        Keys {
            held: [false; 256],
            caps: false,
            mode: Keyboard { show_all, editable },
        }
    }

    fn press(keys: &mut Keys, key: VIRTUAL_KEY, down: bool) -> Option<Event> {
        keys.press(key.0 as u8, 4, down, |_, _, mods| {
            Some(
                if mods.0 & Modifiers::ALT_GR != 0 {
                    "@"
                } else if mods.0 & (Modifiers::SHIFT | Modifiers::CAPS) != 0 {
                    "A"
                } else {
                    "a"
                }
                .into(),
            )
        })
    }

    fn label(event: Option<Event>) -> Option<String> {
        match event? {
            Event::Key { modifiers, text } => Some(modifiers.label(&text, "+")),
            Event::Modifiers(modifiers) => Some(modifiers.label("", " ")),
            Event::Click { .. } => unreachable!(),
        }
    }

    #[test]
    fn all_keys_tracks_each_held_key_and_shows_modifier_changes_with_caps() {
        let mut keys = fixture(true, false);
        assert_eq!(
            label(press(&mut keys, VK_CAPITAL, true)).as_deref(),
            Some("Caps Lock")
        );
        assert!(press(&mut keys, VK_CAPITAL, true).is_none());
        assert_eq!(
            label(press(&mut keys, VK_LSHIFT, true)).as_deref(),
            Some("Shift Caps Lock")
        );
        assert_eq!(
            label(press(&mut keys, VK_A, true)).as_deref(),
            Some("Shift+A")
        );
        assert_eq!(
            label(press(&mut keys, VK_LEFT, true)).as_deref(),
            Some("Shift+←")
        );
        assert!(press(&mut keys, VK_A, true).is_none());
        assert!(press(&mut keys, VK_LEFT, false).is_none());
        assert!(press(&mut keys, VK_A, false).is_none());
        assert_eq!(
            label(press(&mut keys, VK_LSHIFT, false)).as_deref(),
            Some("Caps Lock")
        );
        assert_eq!(
            label(press(&mut keys, VK_F24, true)).as_deref(),
            Some("F24")
        );
        assert_eq!(
            label(press(&mut keys, VK_SPACE, true)).as_deref(),
            Some("Space")
        );
        assert!(
            keys.press(VK_INSERT.0 as u8, 0, true, |_, _, _| None)
                .is_none()
        );
    }

    #[test]
    fn editable_recordings_keep_completed_keys_even_in_shortcuts_only_mode() {
        for (editable, expected) in [(true, Some("a")), (false, None)] {
            let mut keys = fixture(false, editable);
            assert_eq!(label(press(&mut keys, VK_A, true)).as_deref(), expected);
            assert!(press(&mut keys, VK_A, false).is_none());
            assert!(press(&mut keys, VK_LCONTROL, true).is_none());
            assert_eq!(
                label(press(&mut keys, VK_A, true)).as_deref(),
                Some("Ctrl+a")
            );
        }
    }

    #[test]
    fn altgr_uses_the_foreground_layout_and_caps_is_only_a_standalone_label() {
        let mut keys = fixture(true, false);
        for key in [VK_CAPITAL, VK_LCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN] {
            press(&mut keys, key, true);
        }
        assert_eq!(
            label(press(&mut keys, VK_A, true)).as_deref(),
            Some("Ctrl+Alt+Shift+Win+@")
        );
        let state = translation_state(keys.modifiers());
        for key in [VK_SHIFT, VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
            assert_eq!(state[usize::from(key.0)], 0x80);
        }
        assert_eq!(state[usize::from(VK_CAPITAL.0)], 1);
    }
}
