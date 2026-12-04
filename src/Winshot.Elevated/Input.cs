using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using static Winshot.ElevatedProtocol;
using static Winshot.Elevated.Native;

namespace Winshot.Elevated;

/// <summary>
/// The helper's low-level hooks (on their own thread with a message loop, like Winshot's) and the input it sends.
/// Shortcuts Winshot hands over are claimed everywhere, exactly like Winshot's own hook claims them. Key presses,
/// mouse buttons and wheel turns are passed on only while Winshot asks for them and only when they go to a window
/// Winshot's own hooks can't see (one running at a higher integrity level), so nothing arrives twice.
/// </summary>
internal static unsafe class Input
{
    private readonly record struct Binding(int Id, uint Key, uint Modifiers);

    private const uint WmMouseHook = WM_APP + 1, WmActivate = WM_APP + 2;
    private static readonly nint Marker = (nint)InjectedMarker;

    private static volatile Binding[] _bindings = [];
    private static volatile bool _suspended;
    private static volatile int _keyStream;
    private static volatile bool _mouseStream;
    private static int _clientLevel = 0x2000;
    private static uint _clientProcess;
    private static Action<byte[]> _send = _ => { };

    // Hook-thread state.
    private static readonly HashSet<uint> Swallowed = [];
    private static readonly Dictionary<uint, (int Level, long Tick)> Levels = [];
    private static Thread? _thread;
    private static uint _threadId;
    private static nint _keyboardHook, _mouseHook;

    /// <summary>Starts the hook thread; false when Windows refused the keyboard hook.</summary>
    public static bool Start(uint clientProcess, int clientLevel, Action<byte[]> send)
    {
        _clientProcess = clientProcess;
        _clientLevel = clientLevel;
        _send = send;
        _bindings = [];
        _suspended = false;
        _keyStream = (int)KeyStream.None;
        _mouseStream = false;
        using var ready = new ManualResetEventSlim();
        _thread = new Thread(() => Run(ready)) { IsBackground = true, Name = "Winshot elevated hooks", Priority = ThreadPriority.AboveNormal };
        _thread.Start();
        return ready.Wait(TimeSpan.FromSeconds(5)) && _keyboardHook != 0;
    }

    public static void Stop()
    {
        if (_thread is null) return;
        if (_threadId != 0) PostThreadMessageW(_threadId, WM_QUIT, 0, 0);
        _thread.Join(TimeSpan.FromSeconds(2));
        _thread = null;
        _send = _ => { };
    }

    public static void SetHotkeys(IEnumerable<(int Id, uint Key, uint Modifiers)> hotkeys) =>
        _bindings = hotkeys.Select(h => new Binding(h.Id, h.Key, h.Modifiers)).ToArray();

    public static void Suspend(bool suspended) => _suspended = suspended;

    public static void SetStreams(KeyStream keys, bool mouse)
    {
        _keyStream = (int)keys;
        if (mouse == _mouseStream) return;
        _mouseStream = mouse;
        if (_threadId != 0) PostThreadMessageW(_threadId, WmMouseHook, mouse ? 1 : 0, 0);
    }

    private static void Run(ManualResetEventSlim ready)
    {
        MSG msg;
        _threadId = GetCurrentThreadId();
        PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE); // create the queue so PostThreadMessage works
        _keyboardHook = SetWindowsHookExW(13, &KeyboardProc, GetModuleHandleW(null), 0);
        if (_keyboardHook == 0) Note($"the keyboard hook couldn't be installed (error {Marshal.GetLastPInvokeError()})");
        ready.Set();
        try
        {
            while (GetMessageW(&msg, 0, 0, 0) > 0)
            {
                if (msg.message == WmMouseHook)
                {
                    if (msg.wParam != 0 && _mouseHook == 0)
                    {
                        _mouseHook = SetWindowsHookExW(14, &MouseProc, GetModuleHandleW(null), 0);
                        if (_mouseHook == 0) Note($"the mouse hook couldn't be installed (error {Marshal.GetLastPInvokeError()})");
                    }
                    else if (msg.wParam == 0 && _mouseHook != 0)
                    {
                        UnhookWindowsHookEx(_mouseHook);
                        _mouseHook = 0;
                    }
                    continue;
                }
                if (msg.message == WmActivate)
                {
                    BringToFront(msg.wParam);
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        finally
        {
            if (_keyboardHook != 0) UnhookWindowsHookEx(_keyboardHook);
            if (_mouseHook != 0) UnhookWindowsHookEx(_mouseHook);
            _keyboardHook = _mouseHook = 0;
            _threadId = 0;
            Swallowed.Clear();
            Levels.Clear();
        }
    }

    [UnmanagedCallersOnly]
    private static nint KeyboardProc(int code, nint wParam, nint lParam)
    {
        try
        {
            if (code >= 0 && HandleKey((uint)wParam, (KBDLLHOOKSTRUCT*)lParam)) return 1;
        }
        catch { }
        return CallNextHookEx(0, code, wParam, lParam);
    }

    [UnmanagedCallersOnly]
    private static nint MouseProc(int code, nint wParam, nint lParam)
    {
        try
        {
            if (code >= 0) HandleMouse((uint)wParam, (MSLLHOOKSTRUCT*)lParam);
        }
        catch { }
        return CallNextHookEx(0, code, wParam, lParam);
    }

    /// <summary>Same rules as Winshot's LowLevelHotkeys: exact modifiers, key-up and auto-repeat of a claimed key
    /// swallowed too, and a dummy key keeps the Start menu closed when a Win chord is claimed.</summary>
    private static bool HandleKey(uint message, KBDLLHOOKSTRUCT* data)
    {
        if (data->dwExtraInfo == Marker) return false;
        bool down = message is 0x0100 or 0x0104, up = message is 0x0101 or 0x0105;
        uint vk = data->vkCode;
        if (!_suspended)
        {
            if (up && Swallowed.Remove(vk)) return true;
            if (down && !IsModifier(vk))
            {
                if (Swallowed.Contains(vk)) return true;
                uint modifiers = CurrentModifiers();
                foreach (var binding in _bindings)
                {
                    if (binding.Key != vk || binding.Modifiers != modifiers) continue;
                    Swallowed.Add(vk);
                    if ((modifiers & ModWin) != 0)
                    {
                        keybd_event(0xFF, 0, 0, Marker);
                        keybd_event(0xFF, 0, KEYEVENTF_KEYUP, Marker);
                    }
                    _send(new Packet(Message.Hotkey).Int(binding.Id).ToArray());
                    return true;
                }
            }
        }

        // Modifiers always go to the keystroke overlay: around a focus change Windows and this check can disagree
        // about which window a key went to, and a lost release would leave Alt or Ctrl shown as held. A modifier
        // that arrives twice only sets the same state again.
        var stream = (KeyStream)_keyStream;
        bool wanted = stream == KeyStream.All
            ? IsModifier(vk) || vk == 0x14 || IsHiddenFromClient(WindowProcess(GetForegroundWindow()))
            : stream == KeyStream.Escape && vk == 0x1B && IsHiddenFromClient(WindowProcess(GetForegroundWindow()));
        if ((down || up) && wanted)
        {
            _send(new Packet(Message.Key).Int((int)message).Int((int)vk).Int((int)data->scanCode)
                .Int((int)data->flags).Int((int)data->time).ToArray());
        }
        return false;
    }

    private static void HandleMouse(uint message, MSLLHOOKSTRUCT* data)
    {
        // Buttons (down/up/double-click) and wheels; never moves, which Winshot reads from the cursor position.
        if (!_mouseStream || data->dwExtraInfo == Marker || message is < 0x0201 or > 0x020E) return;
        // WindowFromPoint skips click-through windows (Winshot's recording overlays) and cloaked ones, like the click.
        if (!IsHiddenFromClient(WindowProcess(WindowFromPoint(data->pt)))) return;
        _send(new Packet(Message.Mouse).Int((int)message).Int(data->pt.X).Int(data->pt.Y)
            .Int((int)data->mouseData).Int((int)data->flags).Int((int)data->time).ToArray());
    }

    /// <summary>True when Windows keeps this process's input from Winshot's own hooks (a higher integrity level, or
    /// one that can't be inspected). Cached per process for a few seconds; the hook must stay fast.</summary>
    private static bool IsHiddenFromClient(uint pid)
    {
        if (pid == 0 || pid == _clientProcess) return false;
        long now = Environment.TickCount64;
        if (!Levels.TryGetValue(pid, out var cached) || now - cached.Tick > 5000)
        {
            if (Levels.Count > 256) Levels.Clear();
            cached = (ProcessIntegrity(pid), now);
            Levels[pid] = cached;
        }
        return cached.Level < 0 || cached.Level > _clientLevel;
    }

    private static void Note(string text) => _send(new Packet(Message.Note).Text(text).ToArray());

    private static uint CurrentModifiers() =>
        (KeyDown(0x11) ? ModControl : 0) | (KeyDown(0x12) ? ModAlt : 0) | (KeyDown(0x10) ? ModShift : 0) |
        (KeyDown(0x5B) || KeyDown(0x5C) ? ModWin : 0);

    private static bool IsModifier(uint vk) => vk is 0x10 or 0x11 or 0x12 or 0x5B or 0x5C or >= 0xA0 and <= 0xA5;

    /// <summary>Scroll capture's wheel turns (ScrollNative.SendWheel's sequence): move to the target, turn the
    /// wheel, move back, queued together so the pointer stays where the user left it.</summary>
    public static bool Wheel(int x, int y, bool horizontal, int notches, int count)
    {
        if (!IsValidWheel(notches, count)) return false;
        POINT cursor;
        if (GetCursorPos(&cursor) == 0) return false;
        int left = GetSystemMetrics(SM_XVIRTUALSCREEN), top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        int width = GetSystemMetrics(SM_CXVIRTUALSCREEN), height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if (width <= 0 || height <= 0) return false;
        bool move = x != cursor.X || y != cursor.Y;
        int total = move ? count + 2 : count;
        INPUT* inputs = stackalloc INPUT[total];
        var wheel = new INPUT
        {
            type = INPUT_MOUSE,
            mi = new MOUSEINPUT
            {
                dwFlags = horizontal ? MOUSEEVENTF_HWHEEL : MOUSEEVENTF_WHEEL,
                mouseData = unchecked((uint)((horizontal ? notches : -notches) * 120)),
                dwExtraInfo = Marker,
            },
        };
        int start = move ? 1 : 0;
        for (int i = 0; i < count; i++) inputs[start + i] = wheel;
        if (move)
        {
            inputs[0] = MoveTo(x, y, left, top, width, height);
            inputs[total - 1] = MoveTo(cursor.X, cursor.Y, left, top, width, height);
        }
        return SendInput((uint)total, inputs, sizeof(INPUT)) == total;
    }

    private static INPUT MoveTo(int x, int y, int left, int top, int width, int height) => new()
    {
        type = INPUT_MOUSE,
        mi = new MOUSEINPUT
        {
            dx = (int)((x - left + 0.5) * 65536 / width),
            dy = (int)((y - top + 0.5) * 65536 / height),
            dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            dwExtraInfo = Marker,
        },
    };

    /// <summary>Brings one of Winshot's own windows to the front when an administrator window has the focus, which
    /// Winshot can't do itself (Windows refuses AttachThreadInput across integrity levels and drops its Alt tap).
    /// Done on the hook thread, which has a message queue to attach.</summary>
    public static void Activate(nint hwnd)
    {
        if (IsWindow(hwnd) == 0 || WindowProcess(hwnd) != _clientProcess || _threadId == 0) return;
        PostThreadMessageW(_threadId, WmActivate, hwnd, 0);
    }

    /// <summary>
    /// Windows lets the process that sent the last input change the foreground window, so this first sends an empty
    /// mouse event (no movement, no buttons: nothing for the app in front to act on, unlike an Alt tap), as PowerToys
    /// does, then sharing the foreground thread's input state as a second try.
    /// </summary>
    private static void BringToFront(nint hwnd)
    {
        if (IsWindow(hwnd) == 0 || WindowProcess(hwnd) != _clientProcess) return;
        var nothing = new INPUT { type = INPUT_MOUSE, mi = new MOUSEINPUT { dwExtraInfo = Marker } };
        SendInput(1, &nothing, sizeof(INPUT));
        if (SetForegroundWindow(hwnd) == 0)
        {
            uint self = GetCurrentThreadId(), foreground = GetWindowThreadProcessId(GetForegroundWindow(), null);
            bool attached = foreground != 0 && foreground != self && AttachThreadInput(self, foreground, 1) != 0;
            try { SetForegroundWindow(hwnd); }
            finally { if (attached) AttachThreadInput(self, foreground, 0); }
        }
        BringWindowToTop(hwnd);
    }
}
