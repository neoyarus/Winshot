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
    private static readonly HashSet<int> AlsoRegistered = new();
    private static int _nextId = 0x5000;
    private static bool _hooked;

    /// <summary>
    /// Registers a hotkey; returns an id (&gt; 0), or 0 when it cannot be registered at all.
    /// A combination Windows or another app already owns (Win+Shift+S, a GPU driver's Ctrl+Shift+S, ...) is claimed
    /// through <see cref="LowLevelHotkeys"/> instead, like PowerToys does, and so is PrtScn: the hook sees the key
    /// before Windows' Snipping Tool and screenshot handling, the way Lightshot takes it over.
    /// Windows doesn't show keys pressed in an administrator window (Task Manager, an admin terminal) to the hook of
    /// a program that isn't one, so PrtScn is also registered normally when nothing else holds it: that registration
    /// covers administrator windows, and everywhere else the hook swallows the key first, so it never fires twice.
    /// </summary>
    public static int Register(uint virtualKey, Modifiers modifiers, Action callback)
    {
        EnsureHook();
        int id = ++_nextId;
        if (virtualKey == HotkeyManager.PrintScreenKey)
        {
            LowLevelHotkeys.Add(id, virtualKey, modifiers, callback);
            Callbacks[id] = callback;
            if (Native.RegisterHotKey(MessageWindow.Shared.Handle, id, (uint)(modifiers | Modifiers.NoRepeat), virtualKey))
                AlsoRegistered.Add(id);
            else
                Log.Info($"PrtScn mods={modifiers} is registered elsewhere (Win32 error {System.Runtime.InteropServices.Marshal.GetLastWin32Error()}); only the keyboard hook claims it, which doesn't see administrator windows");
            return id;
        }
        if (!Native.RegisterHotKey(MessageWindow.Shared.Handle, id, (uint)(modifiers | Modifiers.NoRepeat), virtualKey))
        {
            int err = System.Runtime.InteropServices.Marshal.GetLastWin32Error();
            if (err == 1409)
            {
                // ERROR_HOTKEY_ALREADY_REGISTERED: Windows or another app owns the chord.
                LowLevelHotkeys.Add(id, virtualKey, modifiers, callback);
                Callbacks[id] = callback;
                Log.Info($"Hotkey vk=0x{virtualKey:X2} mods={modifiers} is registered elsewhere; claimed with the keyboard hook");
                return id;
            }
            // 1459 = ERROR_REQUIRES_INTERACTIVE_WINDOW_STATION (no desktop session, e.g. a service shell).
            Log.Warn($"RegisterHotKey failed for vk=0x{virtualKey:X2} mods={modifiers} (Win32 error {err})");
            return 0;
        }
        Callbacks[id] = callback;
        return id;
    }

    /// <summary>True when a hook-claimed hotkey is also registered normally, so it works in administrator windows too.</summary>
    internal static bool IsAlsoRegistered(int id) => AlsoRegistered.Contains(id);

    public static void Unregister(int id)
    {
        if (id == 0) return;
        if (!LowLevelHotkeys.Remove(id) || AlsoRegistered.Remove(id))
            Native.UnregisterHotKey(MessageWindow.Shared.Handle, id);
        Callbacks.Remove(id);
    }

    public static void UnregisterAll()
    {
        foreach (var id in Callbacks.Keys.ToList()) Unregister(id);
        LowLevelHotkeys.RemoveAll();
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
