//! An overlay label is a chord, with one keycap and at least one of Ctrl,
//! Alt or Win. The bridge never accepts keystroke records or typed strings.
const SPECIAL: &[(u8, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0d, "Enter"),
    (0x1b, "Esc"),
    (0x20, "Space"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "←"),
    (0x26, "↑"),
    (0x27, "→"),
    (0x28, "↓"),
    (0x2d, "Insert"),
    (0x2e, "Delete"),
    (0x2c, "Print Screen"),
    (0x13, "Pause"),
];
const MODIFIERS: [(u8, &str); 4] = [(2, "Ctrl"), (1, "Alt"), (4, "Shift"), (8, "Win")];

pub(crate) fn shortcut(key: u8, modifiers: u8, altgr: bool) -> Option<Vec<String>> {
    if altgr || modifiers >= 16 || modifiers & 11 == 0 {
        return None;
    }
    let name = match key {
        b'A'..=b'Z' | b'0'..=b'9' => char::from(key).to_string(),
        0x60..=0x69 => (key - 0x60).to_string(),
        0x70..=0x87 => format!("F{}", key - 0x6f),
        0x6a..=0x6f => ["*", "+", ",", "-", ".", "/"][(key - 0x6a) as usize].into(),
        0xba..=0xc0 => [";", "=", ",", "-", ".", "/", "\u{60}"][(key - 0xba) as usize].into(),
        0xdb..=0xde => ["[", "\\", "]", "'"][(key - 0xdb) as usize].into(),
        _ => SPECIAL.iter().find(|(vk, _)| *vk == key)?.1.to_owned(),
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
    let mut chars = key.chars();
    let single = chars
        .next()
        .is_some_and(|c| !c.is_whitespace() && !c.is_control())
        && chars.next().is_none();
    (1..=4).contains(&modifiers.len())
        && modifiers
            .iter()
            .all(|label| order.any(|(_, name)| name == label))
        && modifiers.iter().any(|name| name != "Shift")
        && (single
            || SPECIAL.iter().any(|(_, name)| *name == key)
            || matches!(
                key.as_bytes(),
                [b'F', b'1'..=b'9'] | [b'F', b'1', b'0'..=b'9'] | [b'F', b'2', b'0'..=b'4']
            ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_only_chords_exclude_plain_shift_and_altgr() {
        for key in 0..=255 {
            for mods in [0, 4] {
                assert!(shortcut(key, mods, false).is_none());
            }
            assert!(shortcut(key, 3, true).is_none());
            if let Some(keys) = shortcut(key, 15, false) {
                assert!(valid_shortcut(&keys));
            }
        }
        assert_eq!(shortcut(b'S', 6, false).unwrap(), ["Ctrl", "Shift", "S"]);
        assert_eq!(shortcut(0x87, 9, false).unwrap(), ["Alt", "Win", "F24"]);
        assert!(!valid_shortcut(&["Alt".into(), "text".into()]));
    }
}
