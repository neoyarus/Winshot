using System.Runtime.CompilerServices;
using System.Windows.Interop;

[assembly: InternalsVisibleTo("Winshot.Tests")]

namespace Winshot;

/// <summary>Application-wide shortcuts registered on the UI thread.</summary>
/// <remarks>
/// The original Defaults keys store Windows VK_* values and RegisterHotKey
/// MOD_* flags (Alt=1, Control=2, Shift=4, Win=8). NoRepeat is registration-only.
/// A true hotkeyDisabled_{slot} overrides both a saved chord and its default.
/// </remarks>
public sealed class HotkeyManager
{
    public enum HotkeySlot
    {
        CaptureArea = 1, CaptureFullScreen, RecordArea, RecordScreen, HistoryOverlay,
        CaptureOCR, QuickCapture, ScrollCapture, OpenFromClipboard, CaptureLastArea,
        PinFromClipboard, ClearHistory, RecordGIF,
    }

    internal const GlobalHotkeys.Modifiers BindingModifiers =
        GlobalHotkeys.Modifiers.Alt | GlobalHotkeys.Modifiers.Control |
        GlobalHotkeys.Modifiers.Shift | GlobalHotkeys.Modifiers.Win;

    public static HotkeyManager Shared { get; } = new(GlobalHotkeys.Register, GlobalHotkeys.Unregister);
    private readonly Dictionary<HotkeySlot, Action> _callbacks = [];
    private readonly Dictionary<HotkeySlot, int> _registrations = [];
    private readonly Func<uint, GlobalHotkeys.Modifiers, Action, int> _register;
    private readonly Action<int> _unregister;
    public bool IsSuspended { get; private set; }

    internal HotkeyManager(Func<uint, GlobalHotkeys.Modifiers, Action, int> register, Action<int> unregister)
    {
        _register = register;
        _unregister = unregister;
    }

    public void Register(HotkeySlot slot, Action callback)
    {
        _callbacks[slot] = callback;
        Arm(slot, callback);
    }

    private void Arm(HotkeySlot slot, Action callback)
    {
        if (_registrations.Remove(slot, out int id)) _unregister(id);
        if (IsSuspended) return;
        var (key, mods) = ReadHotkey(slot);
        if (!IsBindable(key, mods)) return;
        id = _register(key, mods, () => InvokeHotkey(callback));
        if (id != 0) _registrations[slot] = id;
    }

    private static void InvokeHotkey(Action callback)
    {
        if (ComponentDispatcher.IsThreadModal)
        {
            IntPtr modal = SettingsNative.GetActiveWindow();
            if (modal != IntPtr.Zero && SettingsNative.GetWindow(modal, 4 /* GW_OWNER */) != IntPtr.Zero)
                SettingsNative.SendMessage(modal, 0x0010 /* WM_CLOSE */, IntPtr.Zero, IntPtr.Zero);
        }
        callback();
    }

    public void RegisterAll(Action captureArea, Action captureFullScreen, Action recordArea, Action recordScreen,
        Action historyOverlay, Action captureOCR, Action quickCapture, Action scrollCapture,
        Action openFromClipboard, Action captureLastArea, Action pinFromClipboard, Action clearHistory, Action recordGIF)
    {
        UnregisterAll();
        ResolveDuplicateHotkeys();
        Register(HotkeySlot.CaptureArea, captureArea);
        Register(HotkeySlot.CaptureFullScreen, captureFullScreen);
        Register(HotkeySlot.RecordArea, recordArea);
        Register(HotkeySlot.RecordScreen, recordScreen);
        Register(HotkeySlot.HistoryOverlay, historyOverlay);
        Register(HotkeySlot.CaptureOCR, captureOCR);
        Register(HotkeySlot.QuickCapture, quickCapture);
        Register(HotkeySlot.ScrollCapture, scrollCapture);
        Register(HotkeySlot.OpenFromClipboard, openFromClipboard);
        Register(HotkeySlot.CaptureLastArea, captureLastArea);
        Register(HotkeySlot.PinFromClipboard, pinFromClipboard);
        Register(HotkeySlot.ClearHistory, clearHistory);
        Register(HotkeySlot.RecordGIF, recordGIF);
    }

    public void UnregisterAll()
    {
        Disarm();
        _callbacks.Clear();
    }

    public void Unregister() => UnregisterAll();

    private void Disarm()
    {
        foreach (int id in _registrations.Values) _unregister(id);
        _registrations.Clear();
    }

    public void Suspend()
    {
        IsSuspended = true;
        Disarm();
    }

    public void Resume()
    {
        if (!IsSuspended) return;
        IsSuspended = false;
        ReloadBindings();
    }

    public void ReloadBindings()
    {
        if (IsSuspended) return;
        Disarm();
        ResolveDuplicateHotkeys();
        foreach (var (slot, callback) in _callbacks) Arm(slot, callback);
    }

    public static (uint KeyCode, GlobalHotkeys.Modifiers Modifiers) ReadHotkey(HotkeySlot slot)
    {
        if (Defaults.Bool(slot.DisabledKey)) return default;
        var key = (uint)Defaults.Integer(slot.KeyCodeKey);
        var mods = (GlobalHotkeys.Modifiers)Defaults.Integer(slot.ModifiersKey);
        if (key == 0 && mods == 0) return (slot.DefaultKeyCode, slot.DefaultModifiers);
        mods &= BindingModifiers;
        return IsBindable(key, mods) ? (key, mods) : default;
    }

    public static List<HotkeySlot> AssignHotkey(HotkeySlot slot, uint keyCode, GlobalHotkeys.Modifiers modifiers)
    {
        modifiers &= BindingModifiers;
        if (keyCode == 0 && modifiers == 0)
        {
            Defaults.Remove(slot.KeyCodeKey);
            Defaults.Remove(slot.ModifiersKey);
            Defaults.Remove(slot.DisabledKey);
            return [];
        }
        if (!IsBindable(keyCode, modifiers)) return [];
        var displaced = Enum.GetValues<HotkeySlot>()
            .Where(other => other != slot && ReadHotkey(other) == (keyCode, modifiers)).ToList();
        foreach (var other in displaced) DisableHotkey(other);
        SaveHotkey(slot, keyCode, modifiers);
        return displaced;
    }

    public static void ResolveDuplicateHotkeys()
    {
        HashSet<(uint, GlobalHotkeys.Modifiers)> taken = [];
        foreach (var slot in Enum.GetValues<HotkeySlot>())
        {
            var binding = ReadHotkey(slot);
            if (binding.KeyCode != 0 && !taken.Add(binding)) DisableHotkey(slot);
        }
    }

    public static void SaveHotkey(HotkeySlot slot, uint keyCode, GlobalHotkeys.Modifiers modifiers)
    {
        Defaults.Set(slot.KeyCodeKey, (long)keyCode);
        Defaults.Set(slot.ModifiersKey, (long)(modifiers & BindingModifiers));
        Defaults.Remove(slot.DisabledKey);
    }

    public static void DisableHotkey(HotkeySlot slot) => Defaults.Set(slot.DisabledKey, true);
    public static bool IsFunctionKey(uint keyCode) => keyCode is >= 0x70 and <= 0x83;

    internal static bool IsBindable(uint keyCode, GlobalHotkeys.Modifiers modifiers) =>
        keyCode is > 0 and < 0xff &&
        keyCode is not (0x10 or 0x11 or 0x12 or 0x5b or 0x5c or >= 0xa0 and <= 0xa5) &&
        (modifiers != 0 || IsFunctionKey(keyCode));

    public static string DisplayString(HotkeySlot slot) => MenuShortcut(slot) ?? L("None");

    public static string? MenuShortcut(HotkeySlot slot)
    {
        var (key, mods) = ReadHotkey(slot);
        return key == 0 ? null : PlatformText.ShortcutDisplay(GlobalHotkeys.ToWpf(mods), KeyString(key));
    }

    public static string? MenuShortcut(string slot) =>
        Enum.TryParse<HotkeySlot>(slot, ignoreCase: true, out var value) && Enum.IsDefined(value)
            ? MenuShortcut(value) : null;

    public static void ApplyMenuShortcut(HotkeySlot slot, NativeMenuItem item) => item.Shortcut = MenuShortcut(slot);

    public static string ModifierString(GlobalHotkeys.Modifiers modifiers) =>
        PlatformText.ShortcutDisplay(GlobalHotkeys.ToWpf(modifiers), "").TrimEnd('+');

    public static string KeyString(uint keyCode)
    {
        if (keyCode is >= 0x70 and <= 0x87) return $"F{keyCode - 0x6f}";
        return keyCode switch
        {
            0x20 => "Space", 0x0D => "Enter", 0x09 => "Tab", 0x08 => "Backspace", 0x2E => "Delete",
            0x1B => "Esc", 0x25 => "←", 0x27 => "→", 0x26 => "↑", 0x28 => "↓",
            0x24 => "Home", 0x23 => "End", 0x21 => "PgUp", 0x22 => "PgDn",
            _ => KeyboardShortcutMatcher.CurrentLayoutCharacter(keyCode)?.ToUpperInvariant()
                ?? KeyboardShortcutMatcher.KeyName(keyCode) ?? $"Key {keyCode}",
        };
    }
}

public static class HotkeySlotExtensions
{
    extension(HotkeyManager.HotkeySlot slot)
    {
        private string DefaultsPrefix => "hotkey" + (slot switch
        {
            HotkeyManager.HotkeySlot.CaptureArea => "",
            HotkeyManager.HotkeySlot.CaptureFullScreen => "FullScreen",
            HotkeyManager.HotkeySlot.RecordArea => "Record",
            HotkeyManager.HotkeySlot.RecordScreen => "RecordFullScreen",
            HotkeyManager.HotkeySlot.HistoryOverlay => "History",
            HotkeyManager.HotkeySlot.CaptureOCR => "OCR",
            HotkeyManager.HotkeySlot.OpenFromClipboard => "OpenClipboard",
            HotkeyManager.HotkeySlot.PinFromClipboard => "PinClipboard",
            _ => slot.ToString(),
        });

        public string KeyCodeKey => slot.DefaultsPrefix + "KeyCode";
        public string ModifiersKey => slot.DefaultsPrefix + "Modifiers";
        public string DisabledKey => $"hotkeyDisabled_{(int)slot}";

        public string Label => slot switch
        {
            HotkeyManager.HotkeySlot.CaptureArea => L("Capture Area"),
            HotkeyManager.HotkeySlot.CaptureFullScreen => L("Capture Screen"),
            HotkeyManager.HotkeySlot.RecordArea => L("Record Area"),
            HotkeyManager.HotkeySlot.RecordScreen => L("Record Screen"),
            HotkeyManager.HotkeySlot.HistoryOverlay => L("History"),
            HotkeyManager.HotkeySlot.CaptureOCR => L("Capture OCR & QR"),
            HotkeyManager.HotkeySlot.QuickCapture => L("Quick Capture"),
            HotkeyManager.HotkeySlot.ScrollCapture => L("Scroll Capture"),
            HotkeyManager.HotkeySlot.OpenFromClipboard => L("Open from Clipboard"),
            HotkeyManager.HotkeySlot.CaptureLastArea => L("Capture Last Area"),
            HotkeyManager.HotkeySlot.PinFromClipboard => L("Pin from Clipboard"),
            HotkeyManager.HotkeySlot.ClearHistory => L("Clear History"),
            HotkeyManager.HotkeySlot.RecordGIF => $"{L("Record")} {L("GIF")}",
            _ => "",
        };

        public uint DefaultKeyCode => slot switch
        {
            HotkeyManager.HotkeySlot.CaptureArea => 'X',
            HotkeyManager.HotkeySlot.CaptureFullScreen => 'F',
            HotkeyManager.HotkeySlot.RecordArea => 'R',
            HotkeyManager.HotkeySlot.HistoryOverlay => 'H',
            HotkeyManager.HotkeySlot.CaptureOCR => 'T',
            HotkeyManager.HotkeySlot.QuickCapture => 'S',
            _ => 0,
        };

        public GlobalHotkeys.Modifiers DefaultModifiers => slot.DefaultKeyCode == 0
            ? GlobalHotkeys.Modifiers.None : GlobalHotkeys.Modifiers.Control | GlobalHotkeys.Modifiers.Shift;
    }
}
