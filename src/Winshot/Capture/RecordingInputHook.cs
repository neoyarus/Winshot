using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

namespace Winshot;

/// <summary>
/// A low-level keyboard (13) or mouse (14) hook on its own thread. Input aimed at administrator windows, which
/// Windows keeps from this hook, also arrives from the Run as administrator helper when it is connected
/// (<see cref="ElevatedHelper"/>); it is posted to the same thread so the handler sees one ordered stream.
/// </summary>
internal sealed class RecordingInputHook : IDisposable
{
    private const uint WmElevatedInput = 0x8000 + 0x51; // WM_APP + n; lParam: a copy of the hook struct to free
    private readonly Thread _thread;
    private readonly RecordingNative.Hook _callback;
    private readonly Action<uint, nint> _handle;
    private readonly ManualResetEventSlim _ready = new();
    private readonly int _kind;
    private uint _threadID;
    private Exception? _error;
    private bool _disposed;
    private IDisposable? _elevated;
    private readonly object _forwardLock = new();

    internal RecordingInputHook(int kind, Action<uint, nint> handle)
    {
        _kind = kind;
        _handle = handle;
        _callback = (code, message, value) =>
        {
            if (code >= 0)
            {
                try { handle((uint)message, value); }
                catch (Exception ex) { Log.Warn($"Recording input hook: {ex.Message}"); }
            }
            return RecordingNative.CallNextHookEx(0, code, message, value);
        };
        _thread = new Thread(Run) { IsBackground = true, Name = "Winshot recording input" };
        _thread.Start();
        _ready.Wait();
        if (_error is not null) { Dispose(); throw _error; }
        _elevated = kind == 13
            ? ElevatedHelper.SubscribeKeys(ElevatedProtocol.KeyStream.All, ForwardElevated)
            : ElevatedHelper.SubscribeMouse(ForwardElevated);
    }

    /// <summary>Posts a copy to the hook thread. The lock keeps a post from landing after Dispose's final drain.</summary>
    private void ForwardElevated(uint message, byte[] data)
    {
        lock (_forwardLock)
        {
            if (_disposed) return;
            nint copy = Marshal.AllocHGlobal(data.Length);
            Marshal.Copy(data, 0, copy, data.Length);
            if (!RecordingNative.PostThreadMessage(_threadID, WmElevatedInput, message, copy)) Marshal.FreeHGlobal(copy);
        }
    }

    private void Run()
    {
        _threadID = RecordingNative.GetCurrentThreadId();
        RecordingNative.PeekMessage(out _, 0, 0, 0, 0);
        nint hook = RecordingNative.SetWindowsHookEx(_kind, _callback, RecordingNative.GetModuleHandle(null), 0);
        if (hook == 0) _error = new Win32Exception(Marshal.GetLastWin32Error());
        _ready.Set();
        if (hook == 0) return;
        try
        {
            while (RecordingNative.GetMessage(out var message, 0, 0, 0) > 0)
            {
                if (message.Id == WmElevatedInput)
                {
                    try { _handle((uint)message.WParam, message.LParam); }
                    catch (Exception ex) { Log.Warn($"Recording input hook: {ex.Message}"); }
                    finally { Marshal.FreeHGlobal(message.LParam); }
                    continue;
                }
                RecordingNative.TranslateMessage(in message);
                RecordingNative.DispatchMessage(in message);
            }
        }
        finally
        {
            RecordingNative.UnhookWindowsHookEx(hook);
            while (RecordingNative.PeekMessage(out var left, 0, WmElevatedInput, WmElevatedInput, 1 /* PM_REMOVE */))
                Marshal.FreeHGlobal(left.LParam);
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _elevated?.Dispose();
        lock (_forwardLock) _disposed = true; // posts made before this are drained after WM_QUIT
        RecordingNative.PostThreadMessage(_threadID, 0x0012, 0, 0);
        _thread.Join();
        _ready.Dispose();
    }
}

internal static partial class RecordingNative
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct CursorInfo { public int Size, Flags; public nint Handle; public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    internal struct IconInfo { public int IsIcon, HotspotX, HotspotY; public nint Mask, Color; }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Message
    {
        public nint Window;
        public uint Id;
        public nuint WParam;
        public nint LParam;
        public int Time, X, Y, Private;
    }

    internal delegate nint Hook(int code, nuint message, nint value);

    [DllImport("user32.dll")] internal static extern bool GetCursorInfo(ref CursorInfo info);
    [DllImport("user32.dll")] internal static extern bool GetIconInfo(nint icon, out IconInfo info);
    [DllImport("gdi32.dll")] internal static extern bool DeleteObject(nint obj);
    [DllImport("user32.dll")] internal static extern short GetAsyncKeyState(int key);
    [DllImport("user32.dll")] internal static extern short GetKeyState(int key);
    [DllImport("user32.dll")] internal static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] internal static extern uint GetWindowThreadProcessId(nint window, nint processID);
    [DllImport("user32.dll")] internal static extern nint GetKeyboardLayout(uint thread);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    internal static extern int ToUnicodeEx(uint key, uint scan, byte[] state, StringBuilder chars, int size, uint flags, nint layout);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    internal static extern nint SetWindowsHookEx(int kind, Hook callback, nint module, uint threadID);
    [DllImport("user32.dll")] internal static extern bool UnhookWindowsHookEx(nint hook);
    [DllImport("user32.dll")] internal static extern nint CallNextHookEx(nint hook, int code, nuint message, nint value);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    internal static extern int GetMessage(out Message message, nint hwnd, uint min, uint max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    internal static extern bool PeekMessage(out Message message, nint hwnd, uint min, uint max, uint remove);
    [DllImport("user32.dll")] internal static extern bool TranslateMessage(in Message message);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    internal static extern nint DispatchMessage(in Message message);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    internal static extern bool PostThreadMessage(uint threadID, uint message, nuint wParam, nint lParam);
    [DllImport("kernel32.dll")] internal static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    internal static extern nint GetModuleHandle(string? name);

    internal static bool IsKeyDown(int key) => GetAsyncKeyState(key) < 0;
}
