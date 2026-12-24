//! Both recorders use the same fixed names for non-text commands. Printable
//! keycaps require Ctrl, Alt or Win. The bridge never accepts typed strings.
const COMMANDS: &[(u8, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0d, "Enter"),
    (0x1b, "Esc"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "←"),
    (0x26, "↑"),
    (0x27, "→"),
    (0x28, "↓"),
    (0x2e, "Delete"),
];
const FUNCTION_KEYS: [&str; 24] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15",
    "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
];
const CHORD_ONLY: &[(u8, &str)] = &[
    (0x20, "Space"),
    (0x2d, "Insert"),
    (0x2c, "Print Screen"),
    (0x13, "Pause"),
];
const MODIFIERS: [(u8, &str); 4] = [(2, "Ctrl"), (1, "Alt"), (4, "Shift"), (8, "Win")];

/// Commands with a standalone label in the Windows recording timeline.
/// This lookup is independent of the keyboard layout and text composition.
pub fn command_keycap(key: u8) -> Option<&'static str> {
    match key {
        0x70..=0x87 => Some(FUNCTION_KEYS[usize::from(key - 0x70)]),
        _ => COMMANDS
            .iter()
            .find(|(vk, _)| *vk == key)
            .map(|&(_, name)| name),
    }
}

pub(crate) fn shortcut(key: u8, modifiers: u8, altgr: bool) -> Option<Vec<String>> {
    if altgr || modifiers >= 16 {
        return None;
    }
    let name = if let Some(command) = command_keycap(key) {
        command.to_owned()
    } else if modifiers & 11 == 0 {
        return None;
    } else {
        match key {
            b'A'..=b'Z' | b'0'..=b'9' => char::from(key).to_string(),
            0x60..=0x69 => (key - 0x60).to_string(),
            0x6a..=0x6f => ["*", "+", ",", "-", ".", "/"][(key - 0x6a) as usize].into(),
            0xba..=0xc0 => [";", "=", ",", "-", ".", "/", "\u{60}"][(key - 0xba) as usize].into(),
            0xdb..=0xde => ["[", "\\", "]", "'"][(key - 0xdb) as usize].into(),
            _ => CHORD_ONLY.iter().find(|(vk, _)| *vk == key)?.1.to_owned(),
        }
    };
    let mut keys: Vec<_> = MODIFIERS
        .iter()
        .filter(|(mask, _)| modifiers & mask != 0)
        .map(|(_, name)| (*name).to_owned())
        .collect();
    keys.push(name);
    Some(keys)
}

pub fn valid_shortcut(keys: &[String]) -> bool {
    let Some((key, modifiers)) = keys.split_last() else {
        return false;
    };
    let mut order = MODIFIERS.into_iter();
    if !modifiers
        .iter()
        .all(|label| order.any(|(_, name)| name == label))
    {
        return false;
    }
    if COMMANDS.iter().any(|(_, name)| *name == key) || FUNCTION_KEYS.contains(&key.as_str()) {
        return true;
    }
    let mut chars = key.chars();
    let single = chars
        .next()
        .is_some_and(|c| !c.is_whitespace() && !c.is_control())
        && chars.next().is_none();
    modifiers.iter().any(|name| name != "Shift")
        && (single || CHORD_ONLY.iter().any(|(_, name)| *name == key))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fixed_commands_can_appear_without_ctrl_alt_or_win() {
        for key in 0..=255 {
            let command =
                matches!(key, 0x08 | 0x09 | 0x0d | 0x1b | 0x21..=0x28 | 0x2e | 0x70..=0x87);
            for mods in [0, 4] {
                let label = shortcut(key, mods, false);
                assert_eq!(label.is_some(), command, "key {key}, mods {mods}");
                if let Some(keys) = label {
                    assert!(valid_shortcut(&keys));
                }
            }
            assert!(shortcut(key, 3, true).is_none());
            if let Some(keys) = shortcut(key, 15, false) {
                assert!(valid_shortcut(&keys));
            }
        }
        assert_eq!(shortcut(b'S', 6, false).unwrap(), ["Ctrl", "Shift", "S"]);
        assert_eq!(shortcut(0x26, 4, false).unwrap(), ["Shift", "↑"]);
        assert_eq!(shortcut(0x74, 0, false).unwrap(), ["F5"]);
        for name in ["a", "A", "Space", " ", "é", "F0", "F25", "text"] {
            assert!(!valid_shortcut(&[name.into()]));
            assert!(!valid_shortcut(&["Shift".into(), name.into()]));
        }
        assert_eq!(shortcut(0x87, 9, false).unwrap(), ["Alt", "Win", "F24"]);
        assert!(!valid_shortcut(&["Alt".into(), "text".into()]));
    }
}
