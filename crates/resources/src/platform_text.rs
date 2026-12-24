//! The single place where macshot's text is adapted for Windows.
//!
//! Text only changes where the OS difference makes the original wrong (app name, Finder, `⌘`
//! shortcuts, menu bar, Retina, System Settings). Everything else is shown as macshot shows it.

pub const APP_NAME: &str = "Winshot";

/// Replacements for whole English strings whose meaning is macOS-specific.
#[rustfmt::skip]
const ENGLISH_OVERRIDES: &[(&str, &str)] = &[
    ("Quick Look", "Preview"),
    ("Hide menu bar icon", "Hide tray icon"),
    ("Menu Bar Order", "Tray Menu Order"),
    ("Choose the order of capture actions in the macshot menu bar menu.", "Choose the order of capture actions in the Winshot tray menu."),
    ("Menu bar icon:", "Tray icon:"),
    ("Stop recording from the menu bar icon instead.", "Stop recording from the tray icon instead."),
    ("Halves dimensions on Retina displays, ~4x smaller files", "Halves dimensions on high-DPI displays, ~4x smaller files"),
    ("A free, open-source screenshot & screen recording tool for macOS.\nFully native, built with Swift and AppKit.",
     "A free, open-source screenshot & screen recording tool for Windows.\nFully native, built with Rust."),
    ("Download language packs in System Settings…", "Download language packs in Windows Settings…"),
];

/// Substring replacements for English text only, applied in order.
const ENGLISH_REPLACEMENTS: &[(&str, &str)] = &[
    (
        "System Settings › Privacy & Security",
        "Windows Settings › Privacy & security",
    ),
    ("System Settings", "Windows Settings"),
    ("System Preferences", "Windows Settings"),
    ("another Mac", "another PC"),
    (
        "inside macshot's app container",
        "in Winshot's app data folder",
    ),
    ("menu bar icon", "tray icon"),
    ("Menu bar icon", "Tray icon"),
    ("menu bar", "system tray"),
    ("Menu Bar", "System Tray"),
    ("Menu bar", "System tray"),
    ("Retina", "high-DPI"),
    ("in Terminal", "in a terminal"),
];

/// Replacements for every language: brand names are untranslated in all tables.
const UNIVERSAL_REPLACEMENTS: &[(&str, &str)] = &[
    ("macshot", APP_NAME),
    ("MacShot", APP_NAME),
    ("Macshot", APP_NAME),
    ("Finder", "File Explorer"),
];

/// Adapts the `value` of `key` in a table of `language`. Untranslated text counts as English.
pub(crate) fn adapt(language: &str, key: &str, value: &str) -> String {
    let english = language == "en" || key == value;
    if english && let Some((_, text)) = ENGLISH_OVERRIDES.iter().find(|(from, _)| *from == key) {
        return (*text).to_owned();
    }
    let mut text = value.to_owned();
    let english_only = if english { ENGLISH_REPLACEMENTS } else { &[] };
    for (from, to) in english_only.iter().chain(UNIVERSAL_REPLACEMENTS) {
        if text.contains(from) {
            text = text.replace(from, to);
        }
    }
    convert_shortcut_glyphs(&text)
}

fn is_modifier(c: char) -> bool {
    matches!(c, '⌘' | '⌥' | '⌃' | '⇧')
}

fn key_glyph(c: char) -> Option<&'static str> {
    Some(match c {
        '↩' | '⏎' => "Enter",
        '⌫' => "Backspace",
        '⌦' => "Delete",
        '⎋' => "Esc",
        '⇥' => "Tab",
        _ => return None,
    })
}

/// Converts macOS shortcut glyphs to Windows notation: `⇧⌘S` becomes `Ctrl+Shift+S` and
/// `(⌘, ⌥, ⌃, ⇧)` becomes `(Ctrl, Alt, Win, Shift)`.
///
/// Command maps to Ctrl, Option to Alt, Control to Win and Shift to Shift.
pub fn convert_shortcut_glyphs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if !is_modifier(c) {
            match key_glyph(c) {
                Some(name) => out.push_str(name),
                None => out.push(c),
            }
            continue;
        }
        let mut modifiers = vec![c];
        while let Some(modifier) = chars.next_if(|c| is_modifier(*c)) {
            modifiers.push(modifier);
        }
        let mut parts: Vec<String> = [('⌘', "Ctrl"), ('⌃', "Win"), ('⌥', "Alt"), ('⇧', "Shift")]
            .into_iter()
            .filter(|(glyph, _)| modifiers.contains(glyph))
            .map(|(_, name)| name.to_owned())
            .collect();

        let mut after = chars.clone();
        after.next();
        // A comma right before whitespace separates a list, it is not the shortcut's key.
        let comma_is_key = after.next().is_none_or(|c| !c.is_whitespace());
        let key = chars.next_if(|c| {
            key_glyph(*c).is_some()
                || c.is_ascii_alphanumeric()
                || ".-=[];'/\\`+←→↑↓".contains(*c)
                || (*c == ',' && comma_is_key)
        });
        match key {
            Some(key) => {
                parts.push(
                    key_glyph(key)
                        .map_or_else(|| key.to_ascii_uppercase().to_string(), str::to_owned),
                );
                out.push_str(&parts.join("+"));
            }
            None => out.push_str(&parts.join(", ")),
        }
    }
    out
}

/// Shortcut text for menus, tooltips and settings, in the Windows order `Ctrl+Win+Alt+Shift+Key`.
pub fn shortcut_display(ctrl: bool, win: bool, alt: bool, shift: bool, key: &str) -> String {
    let mut out = String::new();
    for (held, name) in [
        (ctrl, "Ctrl+"),
        (win, "Win+"),
        (alt, "Alt+"),
        (shift, "Shift+"),
    ] {
        if held {
            out.push_str(name);
        }
    }
    out + key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_glyphs_convert_to_windows_notation() {
        for (mac, windows) in [
            ("Save (⇧⌘S)", "Save (Ctrl+Shift+S)"),
            ("Copy  ⌘↩", "Copy  Ctrl+Enter"),
            ("(⌘, ⌥, ⌃, ⇧)", "(Ctrl, Alt, Win, Shift)"),
            ("⌃⌥⇧⌘x", "Ctrl+Win+Alt+Shift+X"),
            ("Settings ⌘,", "Settings Ctrl+,"),
            ("⌘,x", "Ctrl+,x"),
            ("⌘←", "Ctrl+←"),
            ("⌘+ and ⌘-", "Ctrl++ and Ctrl+-"),
            ("⎋ or ⌫", "Esc or Backspace"),
            ("Hold ⇧ to snap", "Hold Shift to snap"),
            ("no glyphs, naïve → text", "no glyphs, naïve → text"),
        ] {
            assert_eq!(convert_shortcut_glyphs(mac), windows);
        }
    }

    #[test]
    fn wording_is_adapted_per_language() {
        assert_eq!(adapt("en", "Quick Look", "Quick Look"), "Preview");
        assert_eq!(
            adapt("en", "x", "Open System Settings in the menu bar"),
            "Open Windows Settings in the system tray"
        );
        assert_eq!(
            adapt("en", "Reveal in Finder", "Reveal in Finder"),
            "Reveal in File Explorer"
        );
        // Translations keep their own words, apart from brand names and shortcuts.
        assert_eq!(adapt("de", "Quick Look", "Vorschau"), "Vorschau");
        assert_eq!(
            adapt("de", "x", "macshot im Finder, Retina ⌘C"),
            "Winshot im File Explorer, Retina Ctrl+C"
        );
        // Text a table leaves in English is adapted as English.
        assert_eq!(adapt("de", "Quick Look", "Quick Look"), "Preview");
    }

    #[test]
    fn shortcut_display_uses_windows_order() {
        assert_eq!(
            shortcut_display(true, true, true, true, "F5"),
            "Ctrl+Win+Alt+Shift+F5"
        );
        assert_eq!(shortcut_display(false, false, false, false, "Esc"), "Esc");
    }
}
