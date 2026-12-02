using System.Windows.Controls;

namespace Winshot;

public sealed partial class SettingsWindowController
{
    private sealed record RecorderRow(TextBox Field, Button SetButton, Func<string> Display, Action Clear,
        Func<KeyEventArgs, bool> Record, Action? Changed, bool SuspendHotkeys);

    private readonly List<RecorderRow> _recorderRows = [];
    private RecorderRow? _activeRecorder;

    private FrameworkElement MakeShortcutsTabView()
    {
        _recorderRows.Clear();
        var (scroll, stack) = Pane(top: 0);

        Heading(stack, L("Keyboard Shortcuts"));
        foreach (var slot in Enum.GetValues<HotkeyManager.HotkeySlot>())
        {
            AddRecorder(stack, slot.Label, 80, () => HotkeyManager.DisplayString(slot),
                () => HotkeyManager.DisableHotkey(slot),
                () => HotkeyManager.AssignHotkey(slot, slot.DefaultKeyCode, slot.DefaultModifiers),
                e =>
                {
                    uint keyCode = (uint)KeyInterop.VirtualKeyFromKey(KeyboardShortcutMatcher.EventKey(e));
                    var mods = GlobalHotkeys.FromWpf(KeyboardShortcutMatcher.Modifiers(e));
                    if (!HotkeyManager.IsBindable(keyCode, mods)) return false;
                    HotkeyManager.AssignHotkey(slot, keyCode, mods);
                    return true;
                }, NotifyHotkeyChanged, true);
        }
        Put(stack, Indented(Note(L("Click \"Set\" and press a key combination with at least one modifier (⌘, ⌥, ⌃, ⇧) to set a shortcut."))), 20);

        Heading(stack, $"{L("Undo")} / {L("Redo")}");
        var actions = Enum.GetValues<EditorCommandShortcutManager.Action>();
        foreach (var action in actions)
        {
            AddRecorder(stack, action.Label, 100, () => EditorCommandShortcutManager.DisplayString(action),
                () => EditorCommandShortcutManager.Disable(action),
                () => EditorCommandShortcutManager.Reset(action),
                e =>
                {
                    var mods = KeyboardShortcutMatcher.Modifiers(e);
                    var character = KeyboardShortcutMatcher.SemanticCharacter(e);
                    if ((mods & ModifierKeys.Control) == 0 || character == null) return false;
                    EditorCommandShortcutManager.SetShortcut(new(character, mods), action);
                    return true;
                }, () => OnEditorCommandShortcutChanged?.Invoke(), true, bottom: action == actions[^1] ? 20 : 8);
        }

        Heading(stack, L("Overlay / Editor Shortcuts"));
        AddToggle(stack, L("Show shortcuts in tooltips"), "showToolShortcutsInTooltips", spacing: 12);
        foreach (var action in Enum.GetValues<ToolShortcutManager.Action>())
        {
            AddRecorder(stack, action.Label, 80, () => ToolShortcutManager.DisplayString(action),
                () => ToolShortcutManager.SetKey("", action),
                () => ToolShortcutManager.SetKey(action.DefaultKey, action),
                e =>
                {
                    var mods = KeyboardShortcutMatcher.Modifiers(e);
                    if ((mods & ~ModifierKeys.Shift) != 0 ||
                        KeyboardShortcutMatcher.SemanticCharacter(e) is not { } character) return false;
                    ToolShortcutManager.SetKey(character, action);
                    return true;
                }, null, false);
        }
        Put(stack, Indented(Note(L("Press a single key to assign it as the shortcut for that tool. These work when the overlay or editor is active."))));
        return scroll;
    }

    private void AddRecorder(Panel stack, string label, double width, Func<string> display, Action clear,
        Action reset, Func<KeyEventArgs, bool> record, Action? changed, bool suspendHotkeys, double bottom = 8)
    {
        var field = Field(display(), width, readOnly: true);
        field.TextAlignment = TextAlignment.Center;
        field.FontSize = 11;
        field.Padding = new Thickness(2, 0, 2, 0);

        void Apply(Action update)
        {
            StopShortcutRecording();
            update();
            RefreshShortcutDisplaysForKeyboardLayout();
            changed?.Invoke();
        }

        RecorderRow recorder = null!;
        var button = Button(L("Set"), _ => StartShortcutRecording(recorder));
        var clearButton = IconButton("xmark.circle.fill", L("None"), _ => Apply(clear));
        var resetButton = IconButton("arrow.counterclockwise.circle.fill", L("Reset to default"), _ => Apply(reset));
        recorder = new RecorderRow(field, button, display, clear, record, changed, suspendHotkeys);
        _recorderRows.Add(recorder);
        Put(stack, Row(label + ":", field, button, clearButton, resetButton), bottom);
    }

    private void NotifyHotkeyChanged()
    {
        if (OnHotkeyChanged is { } changed) changed();
        else HotkeyManager.Shared.ReloadBindings();
    }

    private void StartShortcutRecording(RecorderRow recorder)
    {
        bool toggledOff = _activeRecorder == recorder;
        StopShortcutRecording();
        if (toggledOff) return;

        if (recorder.SuspendHotkeys) HotkeyManager.Shared.Suspend();
        _activeRecorder = recorder;
        recorder.SetButton.Content = recorder.SuspendHotkeys ? L("Press keys...") : L("Press...");
        recorder.Field.Text = recorder.SuspendHotkeys ? L("Waiting...") : "…";
        Keyboard.Focus(recorder.SetButton);
    }

    private void StopShortcutRecording()
    {
        if (_activeRecorder is not { } recorder) return;
        _activeRecorder = null;
        recorder.SetButton.Content = L("Set");
        if (recorder.SuspendHotkeys) HotkeyManager.Shared.Resume();
        RefreshShortcutDisplaysForKeyboardLayout();
    }

    private bool RecordShortcutKey(KeyEventArgs e)
    {
        if (_activeRecorder is not { } recorder) return false;
        e.Handled = true;
        if (e.IsRepeat) return true;
        var key = KeyboardShortcutMatcher.EventKey(e);
        if (key == Key.Escape)
        {
            StopShortcutRecording();
            return true;
        }
        if (key == Key.Back)
        {
            recorder.Clear();
        }
        else if (!recorder.Record(e))
        {
            return true;
        }
        StopShortcutRecording();
        recorder.Changed?.Invoke();
        return true;
    }

    public void RefreshShortcutDisplaysForKeyboardLayout()
    {
        foreach (var recorder in _recorderRows)
        {
            if (recorder == _activeRecorder) continue;
            recorder.Field.Text = recorder.Display();
            recorder.Field.ToolTip = recorder.Field.Text;
        }
    }
}
