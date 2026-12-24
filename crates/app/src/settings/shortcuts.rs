//! Click a shortcut and press a new one in its place. Global shortcuts are read by a keyboard hook, the others by egui.
use super::{
    Settings,
    hook::{KeyHook, Press},
    keys::{self, Command, CommandKey, ToolAction},
    widgets::*,
};
use crate::{
    action::{Action, Chord},
    host::Host,
    preferences::Prefs,
    style,
};
use anyhow::Result;
use egui::*;
use std::time::{Duration, Instant};
use winshot_resources::tr;

const MAX_GLOBAL: usize = 4;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Global(Action),
    Command(Command),
    Tool(ToolAction),
}

pub struct Recorder {
    target: Target,
    index: usize,
    /// The modifiers held so far, shown in the field.
    held: String,
    since: Instant,
    hook: Option<KeyHook>,
    /// The global shortcuts were in force before.
    suspended: bool,
    /// Only waiting for the keys to be let go, so they do not run the new shortcut.
    done: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Stop,
}

impl Target {
    fn label(self) -> String {
        match self {
            Self::Global(Action::Gif) => format!("{} {}", tr("Record"), tr("GIF")),
            Self::Global(action) => tr(action.name()),
            Self::Command(command) => tr(command.label()),
            Self::Tool(action) => tr(action.label()),
        }
    }

    fn shown(self, prefs: &Prefs) -> Vec<String> {
        match self {
            Self::Global(action) => global(prefs, action)
                .into_iter()
                .map(Chord::label)
                .collect(),
            Self::Command(command) => command.keys(prefs).iter().map(CommandKey::label).collect(),
            Self::Tool(action) => Some(action.key(prefs))
                .filter(|k| !k.is_empty())
                .iter()
                .map(|k| keys::key_label(k))
                .collect(),
        }
    }

    fn can_add(self, count: usize) -> bool {
        matches!(self, Self::Global(_)) && (1..MAX_GLOBAL).contains(&count)
    }

    fn is_default(self, prefs: &Prefs) -> bool {
        match self {
            Self::Global(action) => global(prefs, action) == action.defaults(),
            Self::Command(command) => command.is_default(prefs),
            Self::Tool(action) => action.is_default(prefs),
        }
    }

    fn reset(self, prefs: &mut Prefs) {
        match self {
            Self::Global(action) => prefs.reset_keys(action),
            Self::Command(command) => command.reset(prefs),
            Self::Tool(action) => action.reset(prefs),
        }
    }

    fn remove(self, prefs: &mut Prefs, index: usize) {
        match self {
            Self::Global(action) => {
                let mut chords = global(prefs, action);
                if index < chords.len() {
                    chords.remove(index);
                    prefs.bind(action, &chords);
                }
            }
            Self::Command(command) => command.remove(prefs, index),
            Self::Tool(action) => action.set_key(prefs, ""),
        }
    }
}

fn global(prefs: &Prefs, action: Action) -> Vec<Chord> {
    prefs
        .bindings()
        .into_iter()
        .find(|(a, _)| *a == action)
        .map(|(_, chords)| chords)
        .unwrap_or_default()
}

impl Recorder {
    fn new(target: Target, index: usize) -> Self {
        Self {
            target,
            index,
            held: String::new(),
            since: Instant::now(),
            hook: None,
            suspended: false,
            done: false,
        }
    }

    fn hold(&mut self, modifiers: u8) {
        self.held = keys::modifier_label(modifiers);
        self.since = Instant::now();
    }

    /// A key read by the hook.
    fn press(&mut self, prefs: &mut Prefs, press: Press) -> Step {
        let Target::Global(action) = self.target else {
            return Step::Stop;
        };
        let (code, modifiers) = match press {
            Press::Modifiers(modifiers) => {
                self.hold(modifiers);
                return Step::Wait;
            }
            Press::Key { code, modifiers } => (code, modifiers),
        };
        match (code, modifiers) {
            (0x1B, 0) => return Step::Stop,
            (0x08, 0) => {
                self.target.remove(prefs, self.index);
                return Step::Stop;
            }
            _ => {}
        }
        let chord = Chord::new(code, modifiers);
        if !chord.valid() {
            return Step::Wait;
        }
        prefs.bind(
            action,
            &keys::with_chord(global(prefs, action), self.index, chord),
        );
        Step::Stop
    }

    /// A key read by egui.
    fn key(&mut self, prefs: &mut Prefs, key: Key, held: Modifiers) -> Step {
        match key {
            Key::Escape => return Step::Stop,
            Key::Backspace => {
                self.target.remove(prefs, self.index);
                return Step::Stop;
            }
            _ => {}
        }
        match self.target {
            Target::Global(_) => return Step::Wait,
            Target::Command(command) => {
                let Some(new) = CommandKey::from_event(key, held) else {
                    return Step::Wait;
                };
                command.set(prefs, self.index, new);
            }
            Target::Tool(action) => {
                // Space is reserved for moving a selection during a drag.
                let letter =
                    keys::character(key).filter(|c| c != " " || action == ToolAction::Move);
                let Some(new) =
                    letter.filter(|c| !held.shift || c.chars().all(char::is_alphabetic))
                else {
                    return Step::Wait;
                };
                if held.command || held.alt {
                    return Step::Wait;
                }
                action.set_key(prefs, &new);
            }
        }
        Step::Stop
    }
}

impl Settings {
    fn start_recording(&mut self, ctx: &Context, host: &mut Host, target: Target, index: usize) {
        self.stop_recording(host);
        let mut recorder = Recorder::new(target, index);
        if matches!(target, Target::Global(_)) && !host.isolated {
            let (wake, viewport) = (ctx.clone(), ctx.viewport_id());
            match KeyHook::start(host.current_hwnd, move || wake.request_repaint_of(viewport)) {
                Ok(hook) => recorder.hook = Some(hook),
                Err(error) => return host.show_error(error.into()),
            }
            recorder.suspended = !host.suspended;
            host.suspend(true);
        }
        if let Some(focus) = ctx.memory(|memory| memory.focused()) {
            ctx.memory_mut(|memory| memory.surrender_focus(focus));
        }
        self.recorder = Some(recorder);
    }

    /// Gives the global shortcuts back.
    pub(super) fn stop_recording(&mut self, host: &mut Host) {
        if let Some(recorder) = self.recorder.take() {
            drop(recorder.hook);
            if recorder.suspended {
                host.suspend(false);
            }
        }
    }

    /// Handles the keys of this frame before any widget sees them.
    pub(super) fn record_shortcut(&mut self, ctx: &Context, host: &mut Host) {
        let Some(recorder) = &mut self.recorder else {
            return;
        };
        let focused = ctx.input(|i| i.viewport().focused) != Some(false);
        if !focused || recorder.since.elapsed() > TIMEOUT {
            return self.stop_recording(host);
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let events = ctx.input_mut(|i| {
            let (keys, rest): (Vec<_>, Vec<_>) =
                std::mem::take(&mut i.events).into_iter().partition(|e| {
                    matches!(
                        e,
                        Event::Key { .. }
                            | Event::Text(_)
                            | Event::Copy
                            | Event::Cut
                            | Event::Paste(_)
                    )
                });
            i.events = rest;
            i.keys_down.clear();
            keys
        });
        if recorder.hook.is_none() && !recorder.done {
            recorder.held = keys::modifier_label(keys::flags(ctx.input(|i| i.modifiers)));
            for event in events {
                if let Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = event
                    && recorder.key(&mut host.prefs, key, modifiers) == Step::Stop
                {
                    recorder.done = true;
                    break;
                }
            }
        }
        while !recorder.done
            && let Some(press) = recorder.hook.as_ref().and_then(KeyHook::next)
        {
            recorder.done = recorder.press(&mut host.prefs, press) == Step::Stop;
        }
        if recorder.done && recorder.hook.as_ref().is_none_or(KeyHook::is_idle) {
            self.stop_recording(host);
        }
    }

    pub(super) fn shortcuts(&mut self, ui: &mut Ui, host: &mut Host) -> Result<()> {
        section(ui, "Keyboard Shortcuts");
        for action in Action::BINDABLE {
            self.shortcut_row(ui, host, Target::Global(action));
        }
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "Click a shortcut and press a key combination to change it, or + to add another.",
                ),
            )
        });

        section_text(ui, &format!("{} / {}", tr("Undo"), tr("Redo")));
        for command in Command::ALL {
            self.shortcut_row(ui, host, Target::Command(command));
        }

        section(ui, "Overlay / Editor Shortcuts");
        for action in ToolAction::all() {
            self.shortcut_row(ui, host, Target::Tool(action));
        }
        indented(ui, |ui| {
            hint(
                ui,
                tr(
                    "Press a single key to assign it as the shortcut for that tool. These work when the overlay or editor is active.",
                ),
            )
        });
        Ok(())
    }

    fn shortcut_row(&mut self, ui: &mut Ui, host: &mut Host, target: Target) {
        let label = target.label();
        let shown = target.shown(&host.prefs);
        let recording = self
            .recorder
            .as_ref()
            .filter(|r| r.target == target && !r.done)
            .map(|r| r.index);
        let adding = recording.is_some_and(|index| index >= shown.len() && !shown.is_empty());
        let mut start = None;
        let mut stop = false;
        let mut remove = None;
        let mut reset = false;
        row_text(ui, &format!("{label}:"), |ui| {
            for index in 0..shown.len().max(1) + usize::from(adding) {
                let active = recording == Some(index);
                let text = if active {
                    let held = self
                        .recorder
                        .as_ref()
                        .map(|r| r.held.clone())
                        .unwrap_or_default();
                    if held.is_empty() {
                        tr("Waiting...")
                    } else {
                        held
                    }
                } else {
                    shown.get(index).cloned().unwrap_or_else(|| tr("None"))
                };
                let (clicked, removed) = field(ui, &label, &text, active, index < shown.len());
                if removed {
                    remove = Some(index);
                } else if clicked {
                    if active {
                        stop = true
                    } else {
                        start = Some(index)
                    }
                }
            }
            if target.can_add(shown.len())
                && !adding
                && small_button(ui, "plus.circle.fill", "Add", 22.).clicked()
            {
                start = Some(shown.len());
            }
            if !target.is_default(&host.prefs)
                && small_button(
                    ui,
                    "arrow.counterclockwise.circle.fill",
                    "Reset to default",
                    22.,
                )
                .clicked()
            {
                reset = true;
            }
        });
        if reset {
            self.stop_recording(host);
            target.reset(&mut host.prefs);
        } else if let Some(index) = remove {
            self.stop_recording(host);
            target.remove(&mut host.prefs, index);
        } else if stop {
            self.stop_recording(host);
        } else if let Some(index) = start {
            self.start_recording(ui.ctx(), host, target, index);
        }
    }
}

/// One shortcut. Hovering it shows a button that removes it. Returns whether it and that button were clicked.
fn field(ui: &mut Ui, label: &str, text: &str, active: bool, removable: bool) -> (bool, bool) {
    let color = if active { style::SOFT } else { style::TEXT };
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), FontId::proportional(12.5), color);
    let size = vec2((galley.size().x + 18.).clamp(82., 170.), 24.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Button,
            ui.is_enabled(),
            format!("{label}: {text}"),
        )
    });
    let fill = if response.hovered() {
        Color32::from_rgb(62, 62, 67)
    } else {
        style::CONTROL
    };
    let edge = if active {
        Stroke::new(1.5_f32, style::ACCENT)
    } else if response.has_focus() {
        Stroke::new(1_f32, style::TEXT)
    } else {
        Stroke::new(1_f32, Color32::from_white_alpha(14))
    };
    ui.painter().rect(rect, 5, fill, edge, StrokeKind::Inside);
    ui.painter().with_clip_rect(rect.shrink(3.)).galley(
        rect.center() - galley.size() / 2.,
        galley,
        color,
    );

    let corner = Rect::from_center_size(rect.right_top() + vec2(-2., 2.), Vec2::splat(15.));
    let mut removed = false;
    if removable && !active && ui.rect_contains_pointer(rect.union(corner)) {
        let remove = ui
            .interact(corner, response.id.with("remove"), Sense::click())
            .on_hover_text(tr("Delete"));
        ui.painter()
            .circle_filled(corner.center(), 6., Color32::BLACK);
        paint_symbol(
            ui,
            "xmark.circle.fill",
            corner,
            if remove.hovered() {
                style::RECORD
            } else {
                style::TEXT
            },
        );
        removed = remove.clicked();
    }
    (response.clicked(), removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winshot_canvas::Tool;

    #[test]
    fn global_shortcuts_are_recorded_and_taken_over() {
        let mut p = Prefs::default();
        let mut add = Recorder::new(Target::Global(Action::Scroll), 0);
        assert_eq!(add.press(&mut p, Press::Modifiers(6)), Step::Wait);
        assert_eq!(add.held, "Ctrl+Shift+");
        assert_eq!(
            add.press(
                &mut p,
                Press::Key {
                    code: b'K',
                    modifiers: 0
                }
            ),
            Step::Wait,
            "a bare letter"
        );
        assert_eq!(
            add.press(
                &mut p,
                Press::Key {
                    code: b'X',
                    modifiers: 6
                }
            ),
            Step::Stop
        );
        assert_eq!(global(&p, Action::Scroll), [Chord::new(b'X', 6)]);
        assert!(!global(&p, Action::Area).contains(&Chord::new(b'X', 6)));
        assert!(!Target::Global(Action::Area).is_default(&p));
    }

    #[test]
    fn at_most_four_global_shortcuts() {
        let mut p = Prefs::default();
        let target = Target::Global(Action::Scroll);
        for (index, key) in (b'1'..=b'6').enumerate() {
            Recorder::new(target, index).press(
                &mut p,
                Press::Key {
                    code: key,
                    modifiers: 3,
                },
            );
        }
        assert_eq!(global(&p, Action::Scroll).len(), MAX_GLOBAL);
        assert!(
            target.can_add(1)
                && target.can_add(3)
                && !target.can_add(MAX_GLOBAL)
                && !target.can_add(0)
        );
        assert!(!Target::Tool(ToolAction::Pin).can_add(1));
    }

    #[test]
    fn escape_keeps_and_backspace_removes() {
        let mut p = Prefs::default();
        let target = Target::Global(Action::Area);
        assert_eq!(
            Recorder::new(target, 1).press(
                &mut p,
                Press::Key {
                    code: 0x1B,
                    modifiers: 0
                }
            ),
            Step::Stop
        );
        assert!(target.is_default(&p));
        assert_eq!(
            Recorder::new(target, 1).press(
                &mut p,
                Press::Key {
                    code: 0x08,
                    modifiers: 0
                }
            ),
            Step::Stop
        );
        assert_eq!(target.shown(&p), ["Ctrl+Shift+X", "Shift+Win+S"]);
        target.reset(&mut p);
        assert!(target.is_default(&p));
    }

    #[test]
    fn tools_take_one_plain_key() {
        let mut p = Prefs::default();
        let target = Target::Tool(ToolAction::Tool(Tool::Measure));
        let mut recorder = Recorder::new(target, 0);
        for (key, held) in [
            (Key::K, Modifiers::COMMAND),
            (Key::Space, Modifiers::NONE),
            (Key::Enter, Modifiers::NONE),
            (Key::Questionmark, Modifiers::SHIFT),
        ] {
            assert_eq!(recorder.key(&mut p, key, held), Step::Wait, "{key:?}");
        }
        assert_eq!(recorder.key(&mut p, Key::K, Modifiers::SHIFT), Step::Stop);
        assert_eq!(target.shown(&p), ["K"]);
        assert_eq!(
            recorder.key(&mut p, Key::Backspace, Modifiers::NONE),
            Step::Stop
        );
        assert!(target.shown(&p).is_empty());
    }

    #[test]
    fn selection_shortcuts_can_be_remapped_and_move_can_return_to_space() {
        let mut p = Prefs::default();
        let mut motion = Recorder::new(Target::Tool(ToolAction::Move), 0);
        let mut resize = Recorder::new(Target::Tool(ToolAction::AdjustSelection), 0);
        assert_eq!(motion.key(&mut p, Key::H, Modifiers::NONE), Step::Stop);
        assert_eq!(resize.key(&mut p, Key::J, Modifiers::NONE), Step::Stop);
        assert_eq!(ToolAction::Move.key(&p), "h");
        assert_eq!(ToolAction::AdjustSelection.key(&p), "j");
        assert_eq!(motion.key(&mut p, Key::Space, Modifiers::NONE), Step::Stop);
        assert!(ToolAction::Move.is_default(&p));
    }

    #[test]
    fn commands_need_ctrl() {
        let mut p = Prefs::default();
        let mut recorder = Recorder::new(Target::Command(Command::Undo), 0);
        assert_eq!(recorder.key(&mut p, Key::U, Modifiers::NONE), Step::Wait);
        assert_eq!(
            recorder.key(&mut p, Key::U, Modifiers::COMMAND | Modifiers::ALT),
            Step::Stop
        );
        assert_eq!(Target::Command(Command::Undo).shown(&p), ["Ctrl+Alt+U"]);
    }
}
