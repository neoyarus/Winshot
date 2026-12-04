using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// Claims combinations that <c>RegisterHotKey</c> can't get: chords Windows reserves for itself (Win+Shift+S,
/// Win+Shift+R), chords another app already registered (a GPU driver's Ctrl+Shift+S), and PrtScn.
///
/// A low-level keyboard hook (<c>WH_KEYBOARD_LL</c>, the technique PowerToys uses) sees the key before the system's
/// hotkey and PrtScn processing, swallows it and raises the callback instead. While Settings records a shortcut, the
/// same hook captures every key (<see cref="BeginCapture"/>) so Windows doesn't act on the combination being recorded.
/// The hook runs on its own thread with a message loop so a busy UI thread can never delay typing.
///
/// Windows doesn't show this hook keys pressed in an app running as administrator. While the Run as administrator
/// helper is connected (<see cref="ElevatedHelper"/>), it claims the shortcuts it accepts instead, everywhere, and
/// reports them back (<see cref="FireRemote"/>); this hook keeps any others and the shortcut recording.
/// </summary>
internal static class LowLevelHotkeys
{
    private sealed record Binding(int Id, uint VirtualKey, GlobalHotkeys.Modifiers Modifiers, Action Callback)
    {
        public bool HelperAccepts { get; } = ElevatedProtocol.IsAllowedHotkey(VirtualKey, (uint)Modifiers & 0xF);
    }

    private static readonly object Lock = new();
    private static bool _remote;
    private static readonly List<Binding> Bindings = new();
    private static Thread? _thread;
    private static uint _threadId;
    private static IntPtr _hook;
    private static HookProc? _proc; // keep the delegate alive
    private static Dispatcher? _dispatcher;
    /// <summary>Virtual keys whose key-down we swallowed; their key-up is swallowed too.</summary>
    private static readonly HashSet<uint> SwallowedKeys = new();

    // Recording: every key goes to the handler (virtual key, modifiers held, key down) and nothing reaches Windows.
    private static Action<uint, GlobalHotkeys.Modifiers, bool>? _capture;
    private static readonly HashSet<uint> CaptureHeld = new();
    private static long _captureActivity;
    /// <summary>Stop swallowing keys after this long without a key, even if the UI never ends the recording.</summary>
    private const long CaptureFailsafeMilliseconds = 30_000;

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
        BindingsChanged();
    }

    public static bool Remove(int id)
    {
        bool removed;
        lock (Lock) removed = Bindings.RemoveAll(b => b.Id == id) > 0;
        BindingsChanged();
        return removed;
    }

    public static void RemoveAll()
    {
        lock (Lock) Bindings.Clear();
        BindingsChanged();
    }

    /// <summary>The helper connected (true) or went away (false): move the shortcuts it accepts to it, or back.</summary>
    public static void SetRemote(bool remote)
    {
        _dispatcher ??= Application.Current?.Dispatcher;
        lock (Lock)
        {
            if (_remote == remote) return;
            _remote = remote;
        }
        if (remote && _capture is not null) ElevatedHelper.SuspendHotkeys(true);
        BindingsChanged();
    }

    /// <summary>The helper claimed one of the shortcuts it was given.</summary>
    public static void FireRemote(int id)
    {
        Binding? binding;
        lock (Lock) binding = Bindings.FirstOrDefault(b => b.Id == id && HandledRemotely(b));
        if (binding is not null) Post(binding.Callback);
    }

    private static bool HandledRemotely(Binding binding) => _remote && binding.HelperAccepts;

    private static void BindingsChanged()
    {
        List<(int, uint, uint)>? remote = null;
        bool local;
        lock (Lock)
        {
            if (_remote) remote = Bindings.Where(b => b.HelperAccepts).Select(b => (b.Id, b.VirtualKey, (uint)b.Modifiers & 0xF)).ToList();
            local = Bindings.Any(b => !HandledRemotely(b));
        }
        if (remote is not null) ElevatedHelper.SendHotkeys(remote);
        if (local) EnsureHook();
        else StopHookIfUnused();
    }

    /// <summary>
    /// Sends every key press and release to <paramref name="onKey"/> on the UI thread, with the modifiers held at
    /// that moment, and keeps them all from Windows and other apps until <see cref="EndCapture"/>.
    /// </summary>
    public static void BeginCapture(Action<uint, GlobalHotkeys.Modifiers, bool> onKey)
    {
        _dispatcher ??= Application.Current?.Dispatcher;
        lock (Lock)
        {
            _capture = onKey;
            CaptureHeld.Clear();
            foreach (int vk in new[] { VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN })
                if (KeyDown(vk)) CaptureHeld.Add((uint)vk);
            _captureActivity = Environment.TickCount64;
        }
        if (_remote) ElevatedHelper.SuspendHotkeys(true);
        EnsureHook();
    }

    public static void EndCapture()
    {
        lock (Lock) _capture = null;
        if (_remote) ElevatedHelper.SuspendHotkeys(false);
        StopHookIfUnused();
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

    /// <summary>The modifier flag a modifier key sets (none for other keys).</summary>
    public static GlobalHotkeys.Modifiers ModifierFlag(uint vk) => vk switch
    {
        0x11 or 0xA2 or 0xA3 => GlobalHotkeys.Modifiers.Control,
        0x12 or 0xA4 or 0xA5 => GlobalHotkeys.Modifiers.Alt,
        0x10 or 0xA0 or 0xA1 => GlobalHotkeys.Modifiers.Shift,
        0x5B or 0x5C => GlobalHotkeys.Modifiers.Win,
        _ => GlobalHotkeys.Modifiers.None,
    };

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

    private static void StopHookIfUnused()
    {
        Thread? t;
        uint tid;
        lock (Lock)
        {
            if (Bindings.Any(b => !HandledRemotely(b)) || _capture != null) return;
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

                if ((down || up) && Capture(vk, down)) return new IntPtr(1);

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
                    Binding? hit;
                    lock (Lock)
                        hit = Bindings.FirstOrDefault(b => !HandledRemotely(b) && Matches(b.VirtualKey, b.Modifiers, vk, ctrl, alt, shift, win));
                    if (hit != null)
                    {
                        lock (SwallowedKeys) SwallowedKeys.Add(vk);
                        if (win)
                        {
                            // Another key "between" Win down and up keeps the Start menu closed on release.
                            keybd_event(DummyKey, 0, 0, InjectedMarker);
                            keybd_event(DummyKey, 0, KEYEVENTF_KEYUP, InjectedMarker);
                        }
                        Post(hit.Callback);
                        return new IntPtr(1);
                    }
                }
            }
        }
        return CallNextHookEx(IntPtr.Zero, nCode, wParam, lParam);
    }

    /// <summary>While recording, hands the key to the recorder and swallows it. False when not recording.</summary>
    private static bool Capture(uint vk, bool down)
    {
        Action<uint, GlobalHotkeys.Modifiers, bool>? capture;
        GlobalHotkeys.Modifiers modifiers = GlobalHotkeys.Modifiers.None;
        lock (Lock)
        {
            capture = _capture;
            if (capture == null) return false;
            long now = Environment.TickCount64;
            if (now - _captureActivity > CaptureFailsafeMilliseconds)
            {
                _capture = null;
                return false;
            }
            _captureActivity = now;
            // The keys are swallowed, so Windows' own key state never sees them: track the modifiers here.
            if (IsModifier(vk))
            {
                if (down) CaptureHeld.Add(vk);
                else CaptureHeld.Remove(vk);
            }
            foreach (uint held in CaptureHeld) modifiers |= ModifierFlag(held);
        }
        Post(() => capture(vk, modifiers, down));
        return true;
    }

    private static void Post(Action callback)
    {
        var d = _dispatcher;
        if (d != null) d.BeginInvoke(() => SafeInvoke(callback));
        else ThreadPool.QueueUserWorkItem(_ => SafeInvoke(callback));
    }

    private static void SafeInvoke(Action cb)
    {
        try { cb(); } catch (Exception ex) { Log.Error("Hotkey callback failed", ex); }
    }

    private static bool KeyDown(int vk) => (Native.GetAsyncKeyState(vk) & 0x8000) != 0;

    private static bool IsModifier(uint vk) => ModifierFlag(vk) != GlobalHotkeys.Modifiers.None;

    // MARK: - Interop

    private const int WH_KEYBOARD_LL = 13;
    private const int WM_QUIT = 0x0012;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const int VK_SHIFT = 0x10, VK_CONTROL = 0x11, VK_MENU = 0x12, VK_LWIN = 0x5B, VK_RWIN = 0x5C;
    private const int VK_LSHIFT = 0xA0, VK_RSHIFT = 0xA1, VK_LCONTROL = 0xA2, VK_RCONTROL = 0xA3, VK_LMENU = 0xA4, VK_RMENU = 0xA5;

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
