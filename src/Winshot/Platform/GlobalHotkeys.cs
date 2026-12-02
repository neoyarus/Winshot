namespace Winshot;

/// <summary>
/// Low-level global hotkey registration (Carbon RegisterEventHotKey equivalent) via RegisterHotKey.
/// HotkeyManager (the macshot port) builds on this. Bindings are physical virtual-key codes plus
/// Windows modifiers. Callbacks run on the UI thread.
/// </summary>
public static class GlobalHotkeys
{
    [Flags]
    public enum Modifiers : uint
    {
        None = 0,
        Alt = 0x0001,
        Control = 0x0002,
        Shift = 0x0004,
        Win = 0x0008,
        NoRepeat = 0x4000,
    }

    private static readonly Dictionary<int, Action> Callbacks = new();
    private static int _nextId = 0x5000;
    private static bool _hooked;

    /// <summary>
    /// Registers a hotkey; returns an id (&gt; 0) or 0 when another app already owns the combination.
    /// Win-key chords that Windows reserves for itself (Win+Shift+S, Win+Shift+R, ...) are claimed through
    /// <see cref="LowLevelHotkeys"/> instead, so they still work.
    /// </summary>
    public static int Register(uint virtualKey, Modifiers modifiers, Action callback)
    {
        EnsureHook();
        int id = ++_nextId;
        if (!Native.RegisterHotKey(MessageWindow.Shared.Handle, id, (uint)(modifiers | Modifiers.NoRepeat), virtualKey))
        {
            int err = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
            if (err == 1409 && modifiers.HasFlag(Modifiers.Win))
            {
                LowLevelHotkeys.Add(id, virtualKey, modifiers, callback);
                Callbacks[id] = callback;
                Log.Info($"Hotkey vk=0x{virtualKey:X2} mods={modifiers} is reserved by Windows; claimed with the keyboard hook");
                return id;
            }
            // 1409 = ERROR_HOTKEY_ALREADY_REGISTERED (another app owns the chord);
            // 1459 = ERROR_REQUIRES_INTERACTIVE_WINDOW_STATION (no desktop session, e.g. a service shell).
            Log.Warn($"RegisterHotKey failed for vk=0x{virtualKey:X2} mods={modifiers} (Win32 error {err}{(err == 1409 ? ": already registered by another app" : "")})");
            return 0;
        }
        Callbacks[id] = callback;
        return id;
    }

    public static void Unregister(int id)
    {
        if (id == 0) return;
        if (!LowLevelHotkeys.Remove(id))
            Native.UnregisterHotKey(MessageWindow.Shared.Handle, id);
        Callbacks.Remove(id);
    }

    public static void UnregisterAll()
    {
        foreach (var id in Callbacks.Keys.ToList()) Unregister(id);
        LowLevelHotkeys.RemoveAll();
    }

    /// <summary>
    /// True if the combination can be used right now: it is free system-wide, or it is a Win-key chord
    /// (Windows-reserved Win chords are claimed with the keyboard hook).
    /// </summary>
    public static bool IsAvailable(uint virtualKey, Modifiers modifiers)
    {
        EnsureHook();
        if (modifiers.HasFlag(Modifiers.Win)) return true;
        const int probeId = 0x4FFF;
        if (!Native.RegisterHotKey(MessageWindow.Shared.Handle, probeId, (uint)(modifiers | Modifiers.NoRepeat), virtualKey)) return false;
        Native.UnregisterHotKey(MessageWindow.Shared.Handle, probeId);
        return true;
    }

    public static Modifiers FromWpf(ModifierKeys m)
    {
        var r = Modifiers.None;
        if (m.HasFlag(ModifierKeys.Control)) r |= Modifiers.Control;
        if (m.HasFlag(ModifierKeys.Alt)) r |= Modifiers.Alt;
        if (m.HasFlag(ModifierKeys.Shift)) r |= Modifiers.Shift;
        if (m.HasFlag(ModifierKeys.Windows)) r |= Modifiers.Win;
        return r;
    }

    public static ModifierKeys ToWpf(Modifiers m)
    {
        var r = ModifierKeys.None;
        if (m.HasFlag(Modifiers.Control)) r |= ModifierKeys.Control;
        if (m.HasFlag(Modifiers.Alt)) r |= ModifierKeys.Alt;
        if (m.HasFlag(Modifiers.Shift)) r |= ModifierKeys.Shift;
        if (m.HasFlag(Modifiers.Win)) r |= ModifierKeys.Windows;
        return r;
    }

    private static void EnsureHook()
    {
        if (_hooked) return;
        _hooked = true;
        MessageWindow.Shared.AddHook((hwnd, msg, wParam, lParam) =>
        {
            if (msg != Native.WM_HOTKEY) return null;
            if (Callbacks.TryGetValue(wParam.ToInt32(), out var cb))
            {
                try { cb(); } catch (Exception ex) { Log.Error("Hotkey callback failed", ex); }
            }
            return IntPtr.Zero;
        });
    }
}
