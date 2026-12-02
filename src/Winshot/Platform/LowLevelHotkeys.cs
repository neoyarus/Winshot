using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// Claims Win-key chords that Windows reserves for itself (e.g. Win+Shift+S for Snipping Tool,
/// Win+Shift+R) so a Winshot shortcut recorded with the Win key works like any other global hotkey.
///
/// <c>RegisterHotKey</c> cannot take a chord Explorer already registered, so for those chords a
/// low-level keyboard hook (<c>WH_KEYBOARD_LL</c>, the technique PowerToys uses) sees the key
/// before the system's hotkey processing, swallows it and raises the callback instead.
/// The hook runs on its own thread with a message loop so a busy UI thread can never delay typing.
/// </summary>
internal static class LowLevelHotkeys
{
    private sealed record Binding(int Id, uint VirtualKey, GlobalHotkeys.Modifiers Modifiers, Action Callback);

    private static readonly object Lock = new();
    private static readonly List<Binding> Bindings = new();
    private static Thread? _thread;
    private static uint _threadId;
    private static IntPtr _hook;
    private static HookProc? _proc; // keep the delegate alive
    private static Dispatcher? _dispatcher;
    /// <summary>Virtual keys whose key-down we swallowed; their key-up is swallowed too.</summary>
    private static readonly HashSet<uint> SwallowedKeys = new();

    /// <summary>Marks our own injected dummy key so the hook ignores it.</summary>
    private static readonly IntPtr InjectedMarker = new(0x57534831); // "WSH1"
    /// <summary>Unassigned virtual key PowerToys also uses to stop the Start menu from opening on Win release.</summary>
    private const byte DummyKey = 0xFF;

    public static bool IsActive { get { lock (Lock) return Bindings.Count > 0; } }

    public static void Add(int id, uint virtualKey, GlobalHotkeys.Modifiers modifiers, Action callback)
    {
        _dispatcher ??= Application.Current?.Dispatcher;
        lock (Lock)
        {
            Bindings.RemoveAll(b => b.Id == id);
            Bindings.Add(new Binding(id, virtualKey, modifiers & ~GlobalHotkeys.Modifiers.NoRepeat, callback));
        }
        EnsureHook();
    }

    public static bool Remove(int id)
    {
        bool removed;
        bool empty;
        lock (Lock)
        {
            removed = Bindings.RemoveAll(b => b.Id == id) > 0;
            empty = Bindings.Count == 0;
        }
        if (empty) StopHook();
        return removed;
    }

    public static void RemoveAll()
    {
        lock (Lock) Bindings.Clear();
        StopHook();
    }

    /// <summary>Exact-modifier chord match (pure; unit-tested).</summary>
    public static bool Matches(uint boundKey, GlobalHotkeys.Modifiers bound, uint pressedKey, bool ctrl, bool alt, bool shift, bool win)
    {
        if (boundKey != pressedKey) return false;
        return bound.HasFlag(GlobalHotkeys.Modifiers.Control) == ctrl
               && bound.HasFlag(GlobalHotkeys.Modifiers.Alt) == alt
               && bound.HasFlag(GlobalHotkeys.Modifiers.Shift) == shift
               && bound.HasFlag(GlobalHotkeys.Modifiers.Win) == win;
    }

    private static void EnsureHook()
    {
        lock (Lock)
        {
            if (_thread != null) return;
            using var ready = new ManualResetEventSlim(false);
            _thread = new Thread(() => HookThread(ready)) { IsBackground = true, Name = "Winshot hotkey hook", Priority = ThreadPriority.AboveNormal };
            _thread.SetApartmentState(ApartmentState.STA);
            _thread.Start();
            ready.Wait(TimeSpan.FromSeconds(2));
        }
    }

    private static void StopHook()
    {
        Thread? t;
        uint tid;
        lock (Lock)
        {
            t = _thread;
            tid = _threadId;
            _thread = null;
        }
        if (t == null) return;
        if (tid != 0) PostThreadMessage(tid, WM_QUIT, IntPtr.Zero, IntPtr.Zero);
        t.Join(TimeSpan.FromSeconds(1));
    }

    private static void HookThread(ManualResetEventSlim ready)
    {
        _threadId = Native.GetCurrentThreadId();
        _proc = HookCallback;
        _hook = SetWindowsHookEx(WH_KEYBOARD_LL, _proc, Native.GetModuleHandle(null), 0);
        if (_hook == IntPtr.Zero) Log.Warn($"WH_KEYBOARD_LL hook failed (Win32 error {Marshal.GetLastWin32Error()})");
        ready.Set();
        try
        {
            while (GetMessage(out var msg, IntPtr.Zero, 0, 0) > 0)
            {
                TranslateMessage(ref msg);
                DispatchMessage(ref msg);
            }
        }
        finally
        {
            if (_hook != IntPtr.Zero) UnhookWindowsHookEx(_hook);
            _hook = IntPtr.Zero;
            _threadId = 0;
            lock (SwallowedKeys) SwallowedKeys.Clear();
        }
    }

    private static IntPtr HookCallback(int nCode, IntPtr wParam, IntPtr lParam)
    {
        if (nCode >= 0)
        {
            var data = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);
            if (data.dwExtraInfo != InjectedMarker)
            {
                int msg = wParam.ToInt32();
                bool down = msg == Native.WM_KEYDOWN || msg == Native.WM_SYSKEYDOWN;
                bool up = msg == Native.WM_KEYUP || msg == Native.WM_SYSKEYUP;
                uint vk = data.vkCode;

                if (up)
                {
                    lock (SwallowedKeys)
                        if (SwallowedKeys.Remove(vk)) return new IntPtr(1);
                }
                else if (down && !IsModifier(vk))
                {
                    lock (SwallowedKeys)
                        if (SwallowedKeys.Contains(vk)) return new IntPtr(1); // auto-repeat of a claimed chord (MOD_NOREPEAT)

                    bool ctrl = KeyDown(VK_CONTROL), alt = KeyDown(VK_MENU), shift = KeyDown(VK_SHIFT);
                    bool win = KeyDown(VK_LWIN) || KeyDown(VK_RWIN);
                    Binding? hit = null;
                    if (win)
                    {
                        lock (Lock)
                            hit = Bindings.FirstOrDefault(b => Matches(b.VirtualKey, b.Modifiers, vk, ctrl, alt, shift, win));
                    }
                    if (hit != null)
                    {
                        lock (SwallowedKeys) SwallowedKeys.Add(vk);
                        // Another key "between" Win down and up keeps the Start menu closed on release.
                        keybd_event(DummyKey, 0, 0, InjectedMarker);
                        keybd_event(DummyKey, 0, KEYEVENTF_KEYUP, InjectedMarker);
                        var cb = hit.Callback;
                        var d = _dispatcher;
                        if (d != null) d.BeginInvoke(() => SafeInvoke(cb));
                        else ThreadPool.QueueUserWorkItem(_ => SafeInvoke(cb));
                        return new IntPtr(1);
                    }
                }
            }
        }
        return CallNextHookEx(IntPtr.Zero, nCode, wParam, lParam);
    }

    private static void SafeInvoke(Action cb)
    {
        try { cb(); } catch (Exception ex) { Log.Error("Hotkey callback failed", ex); }
    }

    private static bool KeyDown(int vk) => (Native.GetAsyncKeyState(vk) & 0x8000) != 0;

    private static bool IsModifier(uint vk) => vk is 0x10 or 0x11 or 0x12 or 0x5B or 0x5C or 0xA0 or 0xA1 or 0xA2 or 0xA3 or 0xA4 or 0xA5;

    // MARK: - Interop

    private const int WH_KEYBOARD_LL = 13;
    private const int WM_QUIT = 0x0012;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const int VK_SHIFT = 0x10, VK_CONTROL = 0x11, VK_MENU = 0x12, VK_LWIN = 0x5B, VK_RWIN = 0x5C;

    [StructLayout(LayoutKind.Sequential)]
    private struct KBDLLHOOKSTRUCT
    {
        public uint vkCode;
        public uint scanCode;
        public uint flags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    private delegate IntPtr HookProc(int nCode, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", SetLastError = true)] private static extern IntPtr SetWindowsHookEx(int idHook, HookProc lpfn, IntPtr hMod, uint dwThreadId);
    [DllImport("user32.dll")] private static extern bool UnhookWindowsHookEx(IntPtr hhk);
    [DllImport("user32.dll")] private static extern IntPtr CallNextHookEx(IntPtr hhk, int nCode, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern int GetMessage(out Native.MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax);
    [DllImport("user32.dll")] private static extern bool TranslateMessage(ref Native.MSG lpMsg);
    [DllImport("user32.dll")] private static extern IntPtr DispatchMessage(ref Native.MSG lpMsg);
    [DllImport("user32.dll")] private static extern bool PostThreadMessage(uint idThread, int msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, IntPtr dwExtraInfo);
}
