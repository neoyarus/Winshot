using System.Windows.Automation;
using System.Windows.Controls;

namespace Winshot;

/// <summary>
/// Settings → Shortcuts. Each shortcut is a field: click it to record a new combination in its place (the field
/// shows the combination as it is held), hover it for a × that removes it. Global shortcuts can have up to
/// <see cref="HotkeyManager.MaxHotkeysPerSlot"/> per action, added with +; ↺ appears whenever an action differs from
/// its default.
/// </summary>
public sealed partial class SettingsWindowController
{
    /// <summary>Global shortcuts are recorded through the keyboard hook (Win chords, PrtScn); the rest through WPF keys.</summary>
    private enum ShortcutInput { Hook, Keys }

    private sealed class ShortcutRow
    {
        public required string Label { get; init; }
        public required StackPanel Controls { get; init; }
        public required Func<IReadOnlyList<string>> Display { get; init; }
        public required bool CanAdd { get; init; }
        public required Func<bool> IsDefault { get; init; }
        public required Action Reset { get; init; }
        public required Action<int> Remove { get; init; }
        public required ShortcutInput Input { get; init; }
        /// <summary>Records the chord at an index (the count adds one). False keeps the field waiting.</summary>
        public Func<uint, GlobalHotkeys.Modifiers, int, bool>? RecordHook { get; init; }
        public Func<KeyEventArgs, int, bool>? RecordKeys { get; init; }
        public Action? Changed { get; init; }
    }

    private readonly List<ShortcutRow> _recorderRows = [];
    private (ShortcutRow Row, int Index)? _recording;
    private TextBlock? _recordingText;
    private DispatcherTimer? _recordingTimeout;

    private FrameworkElement MakeShortcutsTabView()
    {
        _recorderRows.Clear();
        var (scroll, stack) = Pane(top: 0);

        Heading(stack, L("Keyboard Shortcuts"));
        foreach (var slot in Enum.GetValues<HotkeyManager.HotkeySlot>())
        {
            AddShortcutRow(stack, new ShortcutRow
            {
                Label = slot.Label,
                Controls = ShortcutControls(),
                Display = () => HotkeyManager.ReadHotkeys(slot).Select(h => HotkeyManager.DisplayString(h.KeyCode, h.Modifiers)).ToList(),
                CanAdd = true,
                IsDefault = () => HotkeyManager.IsDefault(slot),
                Reset = () => HotkeyManager.ResetHotkeys(slot),
                Remove = index => HotkeyManager.RemoveHotkey(slot, index),
                Input = ShortcutInput.Hook,
                RecordHook = (keyCode, modifiers, index) =>
                {
                    if (!HotkeyManager.IsBindable(keyCode, modifiers)) return false;
                    HotkeyManager.SetHotkey(slot, index, keyCode, modifiers);
                    return true;
                },
                Changed = NotifyHotkeyChanged,
            });
        }
        Put(stack, Indented(Note(L("Click a shortcut and press a key combination to change it, or + to add another."))), 20);

        Heading(stack, $"{L("Undo")} / {L("Redo")}");
        var actions = Enum.GetValues<EditorCommandShortcutManager.Action>();
        foreach (var action in actions)
        {
            AddShortcutRow(stack, new ShortcutRow
            {
                Label = action.Label,
                Controls = ShortcutControls(),
                Display = () => EditorCommandShortcutManager.Shortcuts(action).Select(EditorCommandShortcutManager.DisplayString).ToList(),
                CanAdd = false,
                IsDefault = () => EditorCommandShortcutManager.IsDefault(action),
                Reset = () => EditorCommandShortcutManager.Reset(action),
                Remove = index => EditorCommandShortcutManager.RemoveShortcut(action, index),
                Input = ShortcutInput.Keys,
                RecordKeys = (e, index) =>
                {
                    var mods = KeyboardShortcutMatcher.Modifiers(e);
                    var character = KeyboardShortcutMatcher.SemanticCharacter(e);
                    if ((mods & ModifierKeys.Control) == 0 || character == null) return false;
                    EditorCommandShortcutManager.SetShortcut(new(character, mods), action, index);
                    return true;
                },
                Changed = () => OnEditorCommandShortcutChanged?.Invoke(),
            }, bottom: action == actions[^1] ? 20 : 8);
        }

        Heading(stack, L("Overlay / Editor Shortcuts"));
        AddToggle(stack, L("Show shortcuts in tooltips"), "showToolShortcutsInTooltips", spacing: 12);
        foreach (var action in Enum.GetValues<ToolShortcutManager.Action>())
        {
            AddShortcutRow(stack, new ShortcutRow
            {
                Label = action.Label,
                Controls = ShortcutControls(),
                Display = () => ToolShortcutManager.Key(action).Length == 0 ? [] : [ToolShortcutManager.DisplayString(action)],
                CanAdd = false,
                IsDefault = () => ToolShortcutManager.IsDefault(action),
                Reset = () => ToolShortcutManager.SetKey(action.DefaultKey, action),
                Remove = _ => ToolShortcutManager.SetKey("", action),
                Input = ShortcutInput.Keys,
                RecordKeys = (e, _) =>
                {
                    var mods = KeyboardShortcutMatcher.Modifiers(e);
                    if ((mods & ~ModifierKeys.Shift) != 0 ||
                        KeyboardShortcutMatcher.SemanticCharacter(e) is not { } character) return false;
                    ToolShortcutManager.SetKey(character, action);
                    return true;
                },
            });
        }
        Put(stack, Indented(Note(L("Press a single key to assign it as the shortcut for that tool. These work when the overlay or editor is active."))));
        return scroll;
    }

    private static StackPanel ShortcutControls() => new() { Orientation = Orientation.Horizontal, MinHeight = 22 };

    private void AddShortcutRow(Panel stack, ShortcutRow row, double bottom = 8)
    {
        _recorderRows.Add(row);
        BuildShortcutControls(row);
        Put(stack, Row(row.Label + ":", row.Controls), bottom);
    }

    private void BuildShortcutControls(ShortcutRow row)
    {
        var controls = row.Controls;
        controls.Children.Clear();
        var shortcuts = row.Display();
        int? recordingIndex = _recording is { } recording && recording.Row == row ? recording.Index : null;
        bool adding = recordingIndex >= shortcuts.Count && shortcuts.Count > 0;

        void Add(FrameworkElement element, double gap)
        {
            if (controls.Children.Count > 0) element.Margin = new Thickness(gap, 0, 0, 0);
            controls.Children.Add(element);
        }

        for (int i = 0; i < Math.Max(shortcuts.Count, 1); i++)
            Add(ShortcutField(row, i, i < shortcuts.Count ? shortcuts[i] : null, recordingIndex == i), 6);
        if (adding) Add(ShortcutField(row, shortcuts.Count, null, recording: true), 6);

        // Icon buttons have 3.5 px of padding around the glyph: a 3 px margin keeps them as close to the
        // fields as the fields are to each other.
        bool plus = row.CanAdd && shortcuts.Count is > 0 and < HotkeyManager.MaxHotkeysPerSlot && !adding;
        if (plus) Add(IconButton("plus.circle.fill", L("Add"), _ => StartShortcutRecording(row, row.Display().Count)), 3);
        if (!row.IsDefault())
            Add(IconButton("arrow.counterclockwise.circle.fill", L("Reset to default"), _ => ApplyShortcutChange(row, row.Reset)),
                plus ? 0 : 3);
    }

    private FrameworkElement ShortcutField(ShortcutRow row, int index, string? shortcut, bool recording)
    {
        var text = new TextBlock
        {
            Text = recording ? L("Waiting...") : shortcut ?? L("None"),
            FontSize = 11,
            Foreground = recording ? Secondary : Foreground,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        if (recording) _recordingText = text;
        var field = Button(text, _ => ToggleShortcutRecording(row, index));
        field.FontSize = 11;
        field.Height = 22;
        field.MinWidth = 80;
        field.MaxWidth = 132;
        field.Padding = new Thickness(7, 0, 7, 0);
        field.Cursor = Cursors.Hand;
        field.ToolTip = shortcut;
        AutomationProperties.SetName(field, $"{row.Label}: {shortcut ?? L("None")}");

        // While recording, the field gets the accent outline.
        var ring = new Border
        {
            CornerRadius = new CornerRadius(5),
            BorderThickness = new Thickness(1.5),
            Margin = new Thickness(-1.5),
            BorderBrush = recording ? AccentBrush : Brushes.Transparent,
            Child = field,
        };
        var host = new Grid { VerticalAlignment = VerticalAlignment.Center };
        host.Children.Add(ring);
        if (shortcut == null || recording) return host;

        var remove = IconButton("xmark.circle.fill", L("Delete"), _ => ApplyShortcutChange(row, () => row.Remove(index)), 14, 14);
        remove.HorizontalAlignment = HorizontalAlignment.Right;
        remove.VerticalAlignment = VerticalAlignment.Top;
        remove.Margin = new Thickness(0, -6, -6, 0);
        remove.Visibility = Visibility.Hidden;
        host.Children.Add(remove);
        host.MouseEnter += (_, _) => remove.Visibility = Visibility.Visible;
        host.MouseLeave += (_, _) => remove.Visibility = Visibility.Hidden;
        return host;
    }

    private Brush AccentBrush => Paint(_dark ? Color.FromRgb(10, 132, 255) : Color.FromRgb(0, 122, 255));

    private void ApplyShortcutChange(ShortcutRow row, Action update)
    {
        StopShortcutRecording();
        update();
        RefreshShortcutDisplaysForKeyboardLayout();
        row.Changed?.Invoke();
    }

    private void NotifyHotkeyChanged()
    {
        if (OnHotkeyChanged is { } changed) changed();
        else HotkeyManager.Shared.ReloadBindings();
    }

    private void ToggleShortcutRecording(ShortcutRow row, int index)
    {
        if (_recording is { } active && active.Row == row && active.Index == index) StopShortcutRecording();
        else StartShortcutRecording(row, index);
    }

    private void StartShortcutRecording(ShortcutRow row, int index)
    {
        StopShortcutRecording();
        _recording = (row, index);
        if (row.Input == ShortcutInput.Hook)
        {
            // Hotkeys are released while recording, and the hook keeps the combination from Windows
            // (Win+Shift+S, PrtScn) and from the app that owns it.
            HotkeyManager.Shared.Suspend();
            LowLevelHotkeys.BeginCapture(OnCapturedKey);
        }
        BuildShortcutControls(row);
        _recordingTimeout ??= new DispatcherTimer(TimeSpan.FromSeconds(20), DispatcherPriority.Normal,
            (_, _) => StopShortcutRecording(), Dispatcher.CurrentDispatcher);
        _recordingTimeout.Stop();
        _recordingTimeout.Start();
    }

    private void StopShortcutRecording()
    {
        if (_recording is not { } active) return;
        _recording = null;
        _recordingText = null;
        _recordingTimeout?.Stop();
        if (active.Row.Input == ShortcutInput.Hook)
        {
            LowLevelHotkeys.EndCapture();
            HotkeyManager.Shared.Resume();
        }
        if (Window != null) BuildShortcutControls(active.Row);
    }

    /// <summary>Shows the modifiers being held ("Ctrl+Shift+"), or "Waiting..." when none are.</summary>
    private void ShowHeldModifiers(ModifierKeys modifiers)
    {
        if (_recordingText is not { } text) return;
        text.Text = modifiers == ModifierKeys.None ? L("Waiting...") : PlatformText.ShortcutDisplay(modifiers, "");
        text.Foreground = modifiers == ModifierKeys.None ? Secondary : Foreground;
        _recordingTimeout?.Stop();
        _recordingTimeout?.Start();
    }

    /// <summary>Global shortcuts: every key while recording arrives here from the keyboard hook.</summary>
    private void OnCapturedKey(uint keyCode, GlobalHotkeys.Modifiers modifiers, bool down)
    {
        if (_recording is not { } active || active.Row.Input != ShortcutInput.Hook) return;
        if (LowLevelHotkeys.ModifierFlag(keyCode) != GlobalHotkeys.Modifiers.None)
        {
            ShowHeldModifiers(GlobalHotkeys.ToWpf(modifiers));
            return;
        }
        if (!down) return;
        if (modifiers == GlobalHotkeys.Modifiers.None && keyCode == 0x1B) // Esc
        {
            StopShortcutRecording();
            return;
        }
        if (modifiers == GlobalHotkeys.Modifiers.None && keyCode == 0x08) // Backspace removes this shortcut
        {
            if (active.Index < active.Row.Display().Count) ApplyShortcutChange(active.Row, () => active.Row.Remove(active.Index));
            else StopShortcutRecording();
            return;
        }
        if (active.Row.RecordHook?.Invoke(keyCode, modifiers, active.Index) != true) return;
        StopShortcutRecording();
        RefreshShortcutDisplaysForKeyboardLayout();
        active.Row.Changed?.Invoke();
    }

    /// <summary>Undo/Redo and tool shortcuts record through the window's key events.</summary>
    private bool RecordShortcutKey(KeyEventArgs e)
    {
        if (_recording is not { } active) return false;
        e.Handled = true;
        if (active.Row.Input == ShortcutInput.Hook || e.IsRepeat) return true;
        var key = KeyboardShortcutMatcher.EventKey(e);
        if (key is Key.LeftCtrl or Key.RightCtrl or Key.LeftAlt or Key.RightAlt or Key.LeftShift or Key.RightShift or
            Key.LWin or Key.RWin)
        {
            ShowHeldModifiers(KeyboardShortcutMatcher.Modifiers(e));
            return true;
        }
        if (key == Key.Escape)
        {
            StopShortcutRecording();
            return true;
        }
        if (key == Key.Back)
        {
            if (active.Index < active.Row.Display().Count) ApplyShortcutChange(active.Row, () => active.Row.Remove(active.Index));
            else StopShortcutRecording();
            return true;
        }
        if (active.Row.RecordKeys?.Invoke(e, active.Index) != true) return true;
        StopShortcutRecording();
        RefreshShortcutDisplaysForKeyboardLayout();
        active.Row.Changed?.Invoke();
        return true;
    }

    /// <summary>Releasing a modifier while recording updates the held combination.</summary>
    private void RecordShortcutKeyUp(KeyEventArgs e)
    {
        if (_recording is not { Row.Input: ShortcutInput.Keys }) return;
        e.Handled = true;
        ShowHeldModifiers(Keyboard.Modifiers);
    }

    public void RefreshShortcutDisplaysForKeyboardLayout()
    {
        foreach (var row in _recorderRows)
            if (_recording is not { } active || active.Row != row) BuildShortcutControls(row);
    }
}
