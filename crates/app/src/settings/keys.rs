//! Shortcuts inside the overlay and the editor. Global ones are in [`Prefs::bindings`].
use crate::{action::Chord, preferences::Prefs};
use base64::{Engine, engine::general_purpose::STANDARD};
use egui::{Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use unicode_segmentation::UnicodeSegmentation;
use winshot_canvas::{Shortcuts, Tool};

const TOOL_KEYS: &str = "overlayToolShortcuts";

/// Something a single key does while the overlay or the editor is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolAction {
    Tool(Tool),
    Move,
    AdjustSelection,
    OpenInEditor,
    Pin,
    Upload,
    Copy,
    Save,
    Ocr,
    ScrollCapture,
    Beautify,
    InvertColors,
    RemoveBackground,
    Translate,
}

struct Binding {
    action: ToolAction,
    /// Its name in the settings file.
    id: &'static str,
    label: &'static str,
    default: &'static str,
}

const fn binding(
    action: ToolAction,
    id: &'static str,
    label: &'static str,
    default: &'static str,
) -> Binding {
    Binding {
        action,
        id,
        label,
        default,
    }
}

const BINDINGS: [Binding; 28] = {
    use ToolAction::*;
    [
        binding(Tool(self::Tool::Select), "select", "Select & Move", "v"),
        binding(Tool(self::Tool::Pencil), "pencil", "Pencil", "p"),
        binding(Tool(self::Tool::Arrow), "arrow", "Arrow", "a"),
        binding(Tool(self::Tool::Line), "line", "Line", "l"),
        binding(Tool(self::Tool::Rectangle), "rectangle", "Rectangle", "r"),
        binding(Tool(self::Tool::Ellipse), "ellipse", "Ellipse", "o"),
        binding(Tool(self::Tool::Marker), "marker", "Marker", "m"),
        binding(Tool(self::Tool::Text), "text", "Text", "t"),
        binding(Tool(self::Tool::Number), "number", "Number", "n"),
        binding(Tool(self::Tool::Pixelate), "censor", "Censor", "b"),
        binding(Tool(self::Tool::Highlight), "highlight", "Highlight", "h"),
        binding(
            Tool(self::Tool::ColorSampler),
            "colorSampler",
            "Color Picker",
            "i",
        ),
        binding(Tool(self::Tool::Stamp), "stamp", "Stamp", "g"),
        binding(Tool(self::Tool::Measure), "measure", "Measure", ""),
        binding(Tool(self::Tool::Loupe), "loupe", "Loupe", ""),
        binding(Move, "moveSelection", "Move Selection", " "),
        binding(
            AdjustSelection,
            "adjustSelection",
            "Auto-Adjust Selection",
            "s",
        ),
        binding(OpenInEditor, "openInEditor", "Open in Editor", "e"),
        binding(Pin, "pin", "Pin", "f"),
        binding(Upload, "upload", "Upload", "u"),
        binding(Copy, "copy", "Copy", ""),
        binding(Save, "save", "Save", ""),
        binding(Ocr, "ocr", "OCR & QR", ""),
        binding(ScrollCapture, "scrollCapture", "Scroll Capture", ""),
        binding(Beautify, "beautify", "Beautify", ""),
        binding(InvertColors, "invertColors", "Invert Colors", ""),
        binding(
            RemoveBackground,
            "removeBackground",
            "Remove Background",
            "",
        ),
        binding(Translate, "translate", "Translate", ""),
    ]
};

impl ToolAction {
    pub fn all() -> impl Iterator<Item = Self> {
        BINDINGS.iter().map(|b| b.action)
    }

    fn binding(self) -> &'static Binding {
        BINDINGS
            .iter()
            .find(|b| b.action == self)
            .expect("every action is listed")
    }

    pub fn label(self) -> &'static str {
        self.binding().label
    }

    /// One lowercase character, or nothing.
    pub fn key(self, prefs: &Prefs) -> String {
        let binding = self.binding();
        match prefs
            .object(TOOL_KEYS)
            .and_then(|keys| keys.get(binding.id))
            .and_then(Value::as_str)
        {
            Some("") => String::new(),
            Some(key) => normalize(key).unwrap_or_else(|| binding.default.into()),
            None => binding.default.into(),
        }
    }

    pub fn is_default(self, prefs: &Prefs) -> bool {
        self.key(prefs) == self.binding().default
    }

    /// Assigns a key and takes it from the action that had it. An empty key removes the shortcut.
    pub fn set_key(self, prefs: &mut Prefs, key: &str) {
        let mut keys = prefs
            .get::<Map<String, Value>>(TOOL_KEYS)
            .unwrap_or_default();
        if !key.is_empty() {
            for other in Self::all().filter(|other| *other != self && other.key(prefs) == key) {
                keys.insert(other.binding().id.into(), "".into());
            }
        }
        keys.insert(self.binding().id.into(), key.into());
        prefs.set(TOOL_KEYS, keys);
    }

    pub fn reset(self, prefs: &mut Prefs) {
        self.set_key(prefs, self.binding().default);
    }
}

/// The action of a key pressed alone or with Shift. If a file from the C# app has a key twice, the later entry wins.
pub fn tool_action(prefs: &Prefs, key: Key) -> Option<ToolAction> {
    let character = character(key)?;
    ToolAction::all()
        .filter(|action| action.key(prefs) == character)
        .last()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Undo,
    Redo,
}

/// Modifiers are Win32 `MOD_*` flags, as in [`Chord`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandKey {
    pub character: String,
    #[serde(rename = "modifiersRawValue")]
    pub modifiers: u32,
}

impl CommandKey {
    fn new(character: &str, modifiers: u32) -> Self {
        Self {
            character: character.into(),
            modifiers,
        }
    }

    /// `None` without Ctrl, or for a key that writes nothing.
    pub fn from_event(key: Key, held: Modifiers) -> Option<Self> {
        held.command.then_some(())?;
        Some(Self::new(&character(key)?, flags(held).into()))
    }

    pub fn label(&self) -> String {
        modifier_label(self.modifiers as u8) + &key_label(&self.character)
    }

    fn shortcut(&self) -> Option<KeyboardShortcut> {
        // egui does not see the Windows key.
        if self.modifiers & 8 != 0 {
            return None;
        }
        let mut modifiers = Modifiers::NONE;
        for (flag, modifier) in [
            (1, Modifiers::ALT),
            (2, Modifiers::COMMAND),
            (4, Modifiers::SHIFT),
        ] {
            if self.modifiers & flag != 0 {
                modifiers |= modifier;
            }
        }
        Some(KeyboardShortcut::new(
            modifiers,
            Key::from_name(&self.character)?,
        ))
    }
}

impl Command {
    pub const ALL: [Self; 2] = [Self::Undo, Self::Redo];

    pub fn label(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
        }
    }

    fn pref(self) -> &'static str {
        match self {
            Self::Undo => "editorCommandShortcuts.undo",
            Self::Redo => "editorCommandShortcuts.redo",
        }
    }

    fn defaults(self) -> Vec<CommandKey> {
        match self {
            Self::Undo => vec![CommandKey::new("z", 2)],
            Self::Redo => vec![CommandKey::new("z", 6), CommandKey::new("y", 2)],
        }
    }

    /// Stored as Base64 of a JSON list. A list of only damaged entries counts as missing, an empty one does not.
    pub fn keys(self, prefs: &Prefs) -> Vec<CommandKey> {
        let saved = STANDARD
            .decode(prefs.text(self.pref(), ""))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Value>>(&bytes).ok());
        let Some(saved) = saved else {
            return self.defaults();
        };
        let empty = saved.is_empty();
        let keys: Vec<_> = saved
            .into_iter()
            .filter_map(|value| serde_json::from_value::<CommandKey>(value).ok())
            .filter_map(|key| {
                Some(CommandKey::new(
                    &normalize(&key.character)?,
                    key.modifiers & 15,
                ))
            })
            .filter(|key| key.modifiers != 0)
            .collect();
        if keys.is_empty() && !empty {
            self.defaults()
        } else {
            keys
        }
    }

    fn save(self, prefs: &mut Prefs, keys: &[CommandKey]) {
        if let Ok(json) = serde_json::to_vec(keys) {
            prefs.set(self.pref(), STANDARD.encode(json));
        }
    }

    /// Replaces the shortcut at `index`, or adds one, and takes it from the other command.
    pub fn set(self, prefs: &mut Prefs, index: usize, key: CommandKey) {
        let mut keys = self.keys(prefs);
        if keys.contains(&key) {
            return;
        }
        for other in Self::ALL.into_iter().filter(|other| *other != self) {
            let mut theirs = other.keys(prefs);
            if theirs.contains(&key) {
                theirs.retain(|k| *k != key);
                other.save(prefs, &theirs);
            }
        }
        match keys.get_mut(index) {
            Some(slot) => *slot = key,
            None => keys.push(key),
        }
        self.save(prefs, &keys);
    }

    pub fn remove(self, prefs: &mut Prefs, index: usize) {
        let mut keys = self.keys(prefs);
        if index < keys.len() {
            keys.remove(index);
            self.save(prefs, &keys);
        }
    }

    pub fn is_default(self, prefs: &Prefs) -> bool {
        self.keys(prefs) == self.defaults()
    }

    pub fn reset(self, prefs: &mut Prefs) {
        prefs.remove(self.pref());
    }
}

/// The part of the shortcuts that the canvas handles by itself.
pub fn canvas_shortcuts(prefs: &Prefs) -> Shortcuts {
    let mut tools: Vec<(Key, Tool)> = vec![];
    for action in ToolAction::all() {
        if let Some(key) = Key::from_name(&action.key(prefs)) {
            // The last action wins duplicate keys in imported settings.
            tools.retain(|(other, _)| *other != key);
            if let ToolAction::Tool(tool) = action {
                tools.push((key, tool));
            }
        }
    }
    let chords = |command: Command| {
        command
            .keys(prefs)
            .iter()
            .filter_map(CommandKey::shortcut)
            .collect()
    };
    Shortcuts {
        tools,
        undo: chords(Command::Undo),
        redo: chords(Command::Redo),
    }
}

/// Puts a global shortcut at `index`, or adds it. A shortcut the action already has elsewhere is left alone.
pub fn with_chord(mut keys: Vec<Chord>, index: usize, chord: Chord) -> Vec<Chord> {
    if keys.contains(&chord) {
        return keys;
    }
    match keys.get_mut(index) {
        Some(slot) => *slot = chord,
        None => keys.push(chord),
    }
    keys
}

fn normalize(key: &str) -> Option<String> {
    (key.graphemes(true).count() == 1
        && !key
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')))
    .then(|| key.to_lowercase())
}

/// The lowercase character a key writes, in the form [`Key::from_name`] reads.
pub fn character(key: Key) -> Option<String> {
    let name = match key {
        Key::Space => " ",
        Key::Minus => "-",
        Key::Quote => "'",
        _ => key.symbol_or_name(),
    };
    (name.len() == 1).then(|| name.to_ascii_lowercase())
}

pub fn key_label(key: &str) -> String {
    if key == " " {
        winshot_resources::tr("Space")
    } else {
        key.to_uppercase()
    }
}

/// `Ctrl+Shift+`, in the order [`Chord::label`] uses.
pub fn modifier_label(flags: u8) -> String {
    winshot_resources::shortcut_display(
        flags & 2 != 0,
        flags & 8 != 0,
        flags & 1 != 0,
        flags & 4 != 0,
        "",
    )
}

pub fn flags(held: Modifiers) -> u8 {
    u8::from(held.alt) | u8::from(held.command) << 1 | u8::from(held.shift) << 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_match_the_canvas() {
        let ours = canvas_shortcuts(&Prefs::default());
        let theirs = Shortcuts::default();
        assert_eq!(ours.tools.len(), theirs.tools.len());
        assert!(theirs.tools.iter().all(|pair| ours.tools.contains(pair)));
        assert_eq!((ours.undo, ours.redo), (theirs.undo, theirs.redo));
        assert_eq!(
            tool_action(&Prefs::default(), Key::U),
            Some(ToolAction::Upload)
        );
        assert_eq!(tool_action(&Prefs::default(), Key::Enter), None);
    }

    #[test]
    fn a_key_belongs_to_one_action() {
        let (pencil, arrow) = (
            ToolAction::Tool(Tool::Pencil),
            ToolAction::Tool(Tool::Arrow),
        );
        let mut p = Prefs::default();
        pencil.set_key(&mut p, "a");
        assert_eq!((pencil.key(&p), arrow.key(&p)), ("a".into(), String::new()));
        assert_eq!(tool_action(&p, Key::A), Some(pencil));
        arrow.reset(&mut p);
        assert!(arrow.is_default(&p) && !pencil.is_default(&p));
        assert_eq!(pencil.key(&p), "");
        ToolAction::Copy.set_key(&mut p, "");
        assert!(ToolAction::Copy.is_default(&p));
    }

    #[test]
    fn selection_keys_read_and_write_the_original_binding_names() {
        let mut prefs = Prefs::default();
        assert_eq!(tool_action(&prefs, Key::Space), Some(ToolAction::Move));
        assert_eq!(
            tool_action(&prefs, Key::S),
            Some(ToolAction::AdjustSelection)
        );
        prefs.set(
            TOOL_KEYS,
            json!({"moveSelection":"J", "adjustSelection":"X"}),
        );
        assert_eq!(tool_action(&prefs, Key::Space), None);
        assert_eq!(tool_action(&prefs, Key::J), Some(ToolAction::Move));
        assert_eq!(
            tool_action(&prefs, Key::X),
            Some(ToolAction::AdjustSelection)
        );
        ToolAction::Move.set_key(&mut prefs, "x");
        assert_eq!(prefs.json()[TOOL_KEYS]["moveSelection"], "x");
        assert_eq!(prefs.json()[TOOL_KEYS]["adjustSelection"], "");
    }

    #[test]
    fn saved_tool_keys_survive_damage_and_unknown_actions() {
        let mut p = Prefs::default();
        p.set(
            TOOL_KEYS,
            json!({"pencil": "K", "line": "long", "arrow": 4, "text": "k", "moveSelection": "x"}),
        );
        assert_eq!(ToolAction::Tool(Tool::Pencil).key(&p), "k");
        assert_eq!(ToolAction::Tool(Tool::Line).key(&p), "l");
        assert_eq!(ToolAction::Tool(Tool::Arrow).key(&p), "a");
        // Both are on K in this file, and only one may react.
        let on_k: Vec<_> = canvas_shortcuts(&p)
            .tools
            .into_iter()
            .filter(|(key, _)| *key == Key::K)
            .collect();
        assert_eq!(on_k, [(Key::K, Tool::Text)]);
        ToolAction::Pin.set_key(&mut p, "9");
        assert_eq!(p.json()[TOOL_KEYS]["moveSelection"], "x");
    }

    #[test]
    fn command_keys_use_the_csharp_format() {
        let mut p = Prefs::default();
        let stored = STANDARD.encode(r#"[{"character":"Q","modifiersRawValue":16390},{"character":"","modifiersRawValue":2},7]"#);
        p.set("editorCommandShortcuts.undo", stored);
        assert_eq!(Command::Undo.keys(&p), [CommandKey::new("q", 6)]);
        assert_eq!(Command::Undo.keys(&p)[0].label(), "Ctrl+Shift+Q");
        p.set("editorCommandShortcuts.undo", STANDARD.encode("[1]"));
        assert!(Command::Undo.is_default(&p));
        p.set("editorCommandShortcuts.undo", STANDARD.encode("[]"));
        assert!(Command::Undo.keys(&p).is_empty());
    }

    #[test]
    fn a_command_key_moves_between_undo_and_redo() {
        let mut p = Prefs::default();
        Command::Undo.set(&mut p, 0, CommandKey::new("y", 2));
        assert_eq!(Command::Undo.keys(&p), [CommandKey::new("y", 2)]);
        assert_eq!(Command::Redo.keys(&p), [CommandKey::new("z", 6)]);
        Command::Redo.remove(&mut p, 0);
        assert!(Command::Redo.keys(&p).is_empty() && canvas_shortcuts(&p).redo.is_empty());
        Command::Redo.reset(&mut p);
        assert!(Command::Redo.is_default(&p));
    }

    #[test]
    fn command_keys_need_ctrl() {
        assert_eq!(CommandKey::from_event(Key::K, Modifiers::SHIFT), None);
        assert_eq!(CommandKey::from_event(Key::F5, Modifiers::COMMAND), None);
        let held = Modifiers::COMMAND | Modifiers::ALT;
        assert_eq!(
            CommandKey::from_event(Key::K, held),
            Some(CommandKey::new("k", 3))
        );
        // egui has no Windows key, so such a chord from the C# app cannot fire.
        assert_eq!(CommandKey::new("k", 10).shortcut(), None);
    }

    #[test]
    fn characters_round_trip() {
        assert_eq!(normalize("E\u{301}").as_deref(), Some("e\u{301}"));
        assert_eq!(normalize("\u{2028}"), None);
        assert_eq!(normalize("\u{2029}"), None);
        for key in [
            Key::A,
            Key::Num5,
            Key::Minus,
            Key::Quote,
            Key::Slash,
            Key::Space,
            Key::Backtick,
        ] {
            assert_eq!(Key::from_name(&character(key).unwrap()), Some(key));
        }
        for key in [Key::Enter, Key::ArrowUp, Key::F1, Key::Tab, Key::Delete] {
            assert_eq!(character(key), None);
        }
    }

    #[test]
    fn global_shortcuts_are_replaced_added_and_not_doubled() {
        let [a, b, c] = [1, 2, 3].map(|m| Chord::new(b'A', m));
        assert_eq!(with_chord(vec![a, b], 1, c), [a, c]);
        assert_eq!(with_chord(vec![a], 5, c), [a, c]);
        assert_eq!(with_chord(vec![a, b], 0, b), [a, b]);
    }
}
