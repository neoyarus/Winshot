using System.Runtime.CompilerServices;
using System.Windows.Interop;

[assembly: InternalsVisibleTo("Winshot.Tests")]

namespace Winshot;

/// <summary>Application-wide shortcuts registered on the UI thread.</summary>
/// <remarks>
/// The original Defaults keys store Windows VK_* values and RegisterHotKey
/// MOD_* flags (Alt=1, Control=2, Shift=4, Win=8). NoRepeat is registration-only.
/// A true hotkeyDisabled_{slot} overrides both a saved chord and its default.
/// An action can have up to <see cref="MaxHotkeysPerSlot"/> shortcuts: the first lives in the original keys,
/// the others in {prefix}Additional as [{"keyCode":…,"modifiers":…}]. An action with no saved first shortcut
/// uses <see cref="DefaultHotkeys"/>.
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

    public const int MaxHotkeysPerSlot = 4;
    public const uint PrintScreenKey = 0x2C; // VK_SNAPSHOT

    public static HotkeyManager Shared { get; } = new(GlobalHotkeys.Register, GlobalHotkeys.Unregister);
    private readonly Dictionary<HotkeySlot, Action> _callbacks = [];
    private readonly Dictionary<HotkeySlot, List<int>> _registrations = [];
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
        if (_registrations.Remove(slot, out var ids))
            foreach (int registered in ids) _unregister(registered);
        if (IsSuspended) return;
        List<int> armed = [];
        foreach (var (key, mods) in ReadHotkeys(slot))
        {
            int id = _register(key, mods, () => InvokeHotkey(callback));
            if (id != 0) armed.Add(id);
        }
        if (armed.Count > 0) _registrations[slot] = armed;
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
        foreach (var ids in _registrations.Values)
            foreach (int id in ids) _unregister(id);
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

    /// <summary>An action's first shortcut, or (0, None) when it has none.</summary>
    public static (uint KeyCode, GlobalHotkeys.Modifiers Modifiers) ReadHotkey(HotkeySlot slot) =>
        ReadHotkeys(slot) is [var first, ..] ? first : default;

    /// <summary>
    /// Every shortcut of an action, first one first (empty when none). An action nobody changed has its defaults,
    /// except any default another action was explicitly given: the user's choice wins.
    /// </summary>
    public static List<(uint KeyCode, GlobalHotkeys.Modifiers Modifiers)> ReadHotkeys(HotkeySlot slot) =>
        SavedHotkeys(slot) ?? DefaultHotkeys(slot)
            .Where(hotkey => !Enum.GetValues<HotkeySlot>().Any(other => other != slot && SavedHotkeys(other)?.Contains(hotkey) == true))
            .ToList();

    /// <summary>The shortcuts saved for an action, or null while it uses its defaults.</summary>
    private static List<(uint KeyCode, GlobalHotkeys.Modifiers Modifiers)>? SavedHotkeys(HotkeySlot slot)
    {
        if (Defaults.Bool(slot.DisabledKey)) return [];
        var key = (uint)Defaults.Integer(slot.KeyCodeKey);
        var mods = (GlobalHotkeys.Modifiers)Defaults.Integer(slot.ModifiersKey);
        if (key == 0 && mods == 0) return null;
        mods &= BindingModifiers;
        if (!IsBindable(key, mods)) return [];
        List<(uint KeyCode, GlobalHotkeys.Modifiers Modifiers)> hotkeys = [(key, mods)];
        if (Defaults.Json(slot.AdditionalKey) is JsonArray extras)
        {
            foreach (var item in extras.OfType<JsonObject>())
            {
                if (hotkeys.Count == MaxHotkeysPerSlot) break;
                if (!TryNumber(item["keyCode"], out long extraKey) || !TryNumber(item["modifiers"], out long extraMods)) continue;
                var hotkey = ((uint)Math.Clamp(extraKey, 0, 0xFF), (GlobalHotkeys.Modifiers)(uint)Math.Clamp(extraMods, 0, 0xF) & BindingModifiers);
                if (IsBindable(hotkey.Item1, hotkey.Item2) && !hotkeys.Contains(hotkey)) hotkeys.Add(hotkey);
            }
        }
        return hotkeys;
    }

    /// <summary>A JSON number however it was stored (a node read from disk or one built in memory).</summary>
    private static bool TryNumber(JsonNode? node, out long value)
    {
        value = 0;
        if (node is not JsonValue number || number.GetValueKind() != JsonValueKind.Number) return false;
        try { value = number.Deserialize<long>(); return true; }
        catch (Exception e) when (e is JsonException or FormatException or OverflowException) { return false; }
    }

    /// <summary>
    /// Capture Area also takes PrtScn and Win+Shift+S by default, so Winshot replaces Snipping Tool and Lightshot as
    /// soon as it's installed. Every other action has macshot's single default (or none).
    /// </summary>
    public static List<(uint KeyCode, GlobalHotkeys.Modifiers Modifiers)> DefaultHotkeys(HotkeySlot slot) => slot switch
    {
        HotkeySlot.CaptureArea =>
        [
            (slot.DefaultKeyCode, slot.DefaultModifiers),
            (PrintScreenKey, GlobalHotkeys.Modifiers.None),
            ('S', GlobalHotkeys.Modifiers.Win | GlobalHotkeys.Modifiers.Shift),
        ],
        _ => slot.DefaultKeyCode == 0 ? [] : [(slot.DefaultKeyCode, slot.DefaultModifiers)],
    };

    public static bool IsDefault(HotkeySlot slot) => ReadHotkeys(slot).SequenceEqual(DefaultHotkeys(slot));

    /// <summary>Stores an action's shortcuts in order; an empty list leaves the action without one.</summary>
    public static void SaveHotkeys(HotkeySlot slot, IEnumerable<(uint KeyCode, GlobalHotkeys.Modifiers Modifiers)> hotkeys)
    {
        var list = hotkeys.Select(h => (h.KeyCode, Modifiers: h.Modifiers & BindingModifiers))
            .Where(h => IsBindable(h.KeyCode, h.Modifiers)).Distinct().Take(MaxHotkeysPerSlot).ToList();
        if (list.Count == 0)
        {
            DisableHotkey(slot);
            Defaults.Remove(slot.AdditionalKey);
            return;
        }
        SaveHotkey(slot, list[0].KeyCode, list[0].Modifiers);
        if (list.Count == 1) Defaults.Remove(slot.AdditionalKey);
        else Defaults.SetNode(slot.AdditionalKey, new JsonArray(list.Skip(1)
            .Select(h => (JsonNode)new JsonObject { ["keyCode"] = (long)h.KeyCode, ["modifiers"] = (long)h.Modifiers }).ToArray()));
    }

    /// <summary>
    /// Sets the shortcut at <paramref name="index"/> (or adds one when index is the count). A combination belongs to
    /// one action, so it is taken from any other action that had it; those actions are returned.
    /// </summary>
    public static List<HotkeySlot> SetHotkey(HotkeySlot slot, int index, uint keyCode, GlobalHotkeys.Modifiers modifiers)
    {
        modifiers &= BindingModifiers;
        if (!IsBindable(keyCode, modifiers)) return [];
        var hotkey = (keyCode, modifiers);
        var mine = ReadHotkeys(slot);
        int existing = mine.IndexOf(hotkey);
        if (existing >= 0 && existing != index) return [];
        var displaced = TakeFromOtherSlots(slot, hotkey);
        if (index >= 0 && index < mine.Count) mine[index] = hotkey;
        else if (mine.Count < MaxHotkeysPerSlot) mine.Add(hotkey);
        else return displaced;
        SaveHotkeys(slot, mine);
        return displaced;
    }

    public static void RemoveHotkey(HotkeySlot slot, int index)
    {
        var hotkeys = ReadHotkeys(slot);
        if (index < 0 || index >= hotkeys.Count) return;
        hotkeys.RemoveAt(index);
        SaveHotkeys(slot, hotkeys);
    }

    /// <summary>Back to the action's default shortcuts (or none), taking them from other actions if needed.</summary>
    public static List<HotkeySlot> ResetHotkeys(HotkeySlot slot)
    {
        var defaults = DefaultHotkeys(slot);
        var displaced = defaults.SelectMany(hotkey => TakeFromOtherSlots(slot, hotkey)).Distinct().ToList();
        Defaults.Remove(slot.KeyCodeKey);
        Defaults.Remove(slot.ModifiersKey);
        Defaults.Remove(slot.AdditionalKey);
        Defaults.Remove(slot.DisabledKey);
        return displaced;
    }

    private static List<HotkeySlot> TakeFromOtherSlots(HotkeySlot slot, (uint, GlobalHotkeys.Modifiers) hotkey)
    {
        List<HotkeySlot> displaced = [];
        foreach (var other in Enum.GetValues<HotkeySlot>())
        {
            if (other == slot) continue;
            var hotkeys = ReadHotkeys(other);
            if (!hotkeys.Remove(hotkey)) continue;
            SaveHotkeys(other, hotkeys);
            displaced.Add(other);
        }
        return displaced;
    }

    /// <summary>Replaces all of an action's shortcuts with one (0/None resets to the default).</summary>
    public static List<HotkeySlot> AssignHotkey(HotkeySlot slot, uint keyCode, GlobalHotkeys.Modifiers modifiers)
    {
        modifiers &= BindingModifiers;
        if (keyCode == 0 && modifiers == 0)
        {
            Defaults.Remove(slot.KeyCodeKey);
            Defaults.Remove(slot.ModifiersKey);
            Defaults.Remove(slot.AdditionalKey);
            Defaults.Remove(slot.DisabledKey);
            return [];
        }
        if (!IsBindable(keyCode, modifiers)) return [];
        var displaced = TakeFromOtherSlots(slot, (keyCode, modifiers));
        SaveHotkeys(slot, [(keyCode, modifiers)]);
        return displaced;
    }

    /// <summary>Imported or hand-edited settings can repeat a combination: the first action keeps it.</summary>
    public static void ResolveDuplicateHotkeys()
    {
        HashSet<(uint, GlobalHotkeys.Modifiers)> taken = [];
        foreach (var slot in Enum.GetValues<HotkeySlot>())
        {
            var hotkeys = ReadHotkeys(slot);
            var kept = hotkeys.Where(taken.Add).ToList();
            if (kept.Count != hotkeys.Count) SaveHotkeys(slot, kept);
        }
    }

    public static void SaveHotkey(HotkeySlot slot, uint keyCode, GlobalHotkeys.Modifiers modifiers)
    {
        Defaults.Set(slot.KeyCodeKey, (long)keyCode);
        Defaults.Set(slot.ModifiersKey, (long)(modifiers & BindingModifiers));
        Defaults.Remove(slot.DisabledKey);
    }

    public static void DisableHotkey(HotkeySlot slot)
    {
        Defaults.Set(slot.DisabledKey, true);
        Defaults.Remove(slot.AdditionalKey);
    }

    public static bool IsFunctionKey(uint keyCode) => keyCode is >= 0x70 and <= 0x83;

    /// <summary>Keys that work without a modifier: F1–F20 and PrtScn (claimed from Windows like Lightshot does).</summary>
    public static bool WorksAlone(uint keyCode) => IsFunctionKey(keyCode) || keyCode == PrintScreenKey;

    internal static bool IsBindable(uint keyCode, GlobalHotkeys.Modifiers modifiers) =>
        keyCode is > 0 and < 0xff &&
        keyCode is not (0x10 or 0x11 or 0x12 or 0x5b or 0x5c or >= 0xa0 and <= 0xa5) &&
        (modifiers != 0 || WorksAlone(keyCode));

    public static string DisplayString(HotkeySlot slot) => MenuShortcut(slot) ?? L("None");

    public static string DisplayString(uint keyCode, GlobalHotkeys.Modifiers modifiers) =>
        PlatformText.ShortcutDisplay(GlobalHotkeys.ToWpf(modifiers), KeyString(keyCode));

    public static string? MenuShortcut(HotkeySlot slot) =>
        ReadHotkeys(slot) is [var (key, mods), ..] ? DisplayString(key, mods) : null;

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
            0x24 => "Home", 0x23 => "End", 0x21 => "PgUp", 0x22 => "PgDn", PrintScreenKey => "PrtScn",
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
        public string AdditionalKey => slot.DefaultsPrefix + "Additional";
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
