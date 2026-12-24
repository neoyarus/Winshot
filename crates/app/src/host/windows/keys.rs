pub(super) fn recover_clipboard_key(
    raw: &mut egui::RawInput,
    before: usize,
    physical: winit::keyboard::PhysicalKey,
    logical: winit::keyboard::Key,
    repeat: bool,
    key_aware: bool,
    text_editing: bool,
) {
    use egui::{Event, Key, Modifiers};
    use winit::keyboard::{Key as WinitKey, KeyCode, NamedKey, PhysicalKey};
    let physical_key = match physical {
        PhysicalKey::Code(KeyCode::KeyC) => Some(Key::C),
        PhysicalKey::Code(KeyCode::KeyV) => Some(Key::V),
        PhysicalKey::Code(KeyCode::KeyX) => Some(Key::X),
        PhysicalKey::Code(KeyCode::Insert) => Some(Key::Insert),
        PhysicalKey::Code(KeyCode::Delete) => Some(Key::Delete),
        PhysicalKey::Code(KeyCode::Paste) => Some(Key::Paste),
        _ => None,
    };
    let modifiers = raw.modifiers;
    let events = &raw.events[before..];
    let translated = matches!(events, [Event::Copy | Event::Cut | Event::Paste(_)]);
    let key = match logical {
        WinitKey::Named(NamedKey::Insert) => Some(Key::Insert),
        WinitKey::Named(NamedKey::Delete) => Some(Key::Delete),
        WinitKey::Character(value) => Key::from_name(&value),
        _ => None,
    }
    .or(physical_key);
    let swallowed_paste = events.is_empty()
        && match key {
            Some(Key::V) => modifiers.command,
            Some(Key::Insert) => modifiers.shift,
            Some(Key::Paste) => true,
            _ => false,
        };
    if !translated && !swallowed_paste {
        return;
    }
    if key_aware && let Some(key) = key {
        let text_command = match key {
            Key::Insert => modifiers.command_only() || modifiers == Modifiers::SHIFT,
            Key::Delete => modifiers == Modifiers::SHIFT,
            Key::C | Key::V | Key::X => modifiers.command_only(),
            _ => true,
        };
        if (!text_editing && key != Key::Paste) || !text_command {
            raw.events.truncate(before);
            raw.events.push(Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat,
                modifiers,
            });
            return;
        }
    }
    // egui-winit omits Paste when the clipboard contains only an image.
    if events.is_empty() && !text_editing {
        raw.events.push(Event::Paste(String::new()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_events_keep_the_key_and_modifiers_that_generated_them() {
        use egui::{Event, Key, Modifiers};
        use winit::keyboard::{KeyCode, NamedKey};
        let control = Modifiers::CTRL | Modifiers::COMMAND;
        for (code, logical, key, modifiers, event) in [
            (
                KeyCode::Insert,
                NamedKey::Insert.into(),
                Key::Insert,
                control,
                Some(Event::Copy),
            ),
            (
                KeyCode::Insert,
                NamedKey::Insert.into(),
                Key::Insert,
                Modifiers::SHIFT,
                None,
            ),
            (
                KeyCode::Insert,
                NamedKey::Insert.into(),
                Key::Insert,
                Modifiers::SHIFT,
                Some(Event::Paste("text".into())),
            ),
            (
                KeyCode::Delete,
                NamedKey::Delete.into(),
                Key::Delete,
                Modifiers::SHIFT,
                Some(Event::Cut),
            ),
            (
                KeyCode::KeyC,
                winit::keyboard::Key::Character("c".into()),
                Key::C,
                control | Modifiers::SHIFT,
                Some(Event::Copy),
            ),
            (
                KeyCode::KeyV,
                winit::keyboard::Key::Character("v".into()),
                Key::V,
                control | Modifiers::ALT,
                Some(Event::Paste("text".into())),
            ),
            (
                KeyCode::KeyV,
                winit::keyboard::Key::Character("v".into()),
                Key::V,
                control,
                None,
            ),
        ] {
            let prior = Event::Copy;
            let mut raw = egui::RawInput {
                modifiers,
                events: std::iter::once(prior.clone()).chain(event).collect(),
                ..Default::default()
            };
            recover_clipboard_key(&mut raw, 1, code.into(), logical, false, true, false);
            assert_eq!(
                raw.events,
                [
                    prior,
                    Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }
                ]
            );
        }
    }

    #[test]
    fn focused_text_boxes_keep_standard_windows_clipboard_chords() {
        use egui::{Event, Modifiers};
        use winit::keyboard::{Key as WinitKey, KeyCode, NamedKey};
        let control = Modifiers::CTRL | Modifiers::COMMAND;
        for (code, logical, modifiers, event) in [
            (
                KeyCode::Insert,
                NamedKey::Insert.into(),
                control,
                Event::Copy,
            ),
            (
                KeyCode::Insert,
                NamedKey::Insert.into(),
                Modifiers::SHIFT,
                Event::Paste("text".into()),
            ),
            (
                KeyCode::Delete,
                NamedKey::Delete.into(),
                Modifiers::SHIFT,
                Event::Cut,
            ),
            (
                KeyCode::KeyV,
                WinitKey::Character("v".into()),
                control,
                Event::Paste("text".into()),
            ),
        ] {
            let mut raw = egui::RawInput {
                modifiers,
                events: vec![event.clone()],
                ..Default::default()
            };
            recover_clipboard_key(&mut raw, 0, code.into(), logical, false, true, true);
            assert_eq!(raw.events, [event]);
        }
    }
}
