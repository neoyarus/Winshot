using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

namespace Winshot;

internal sealed class RecordingInputHook : IDisposable
{
    private readonly Thread _thread;
    private readonly RecordingNative.Hook _callback;
    private readonly ManualResetEventSlim _ready = new();
    private readonly int _kind;
    private uint _threadID;
    private Exception? _error;
    private bool _disposed;

    internal RecordingInputHook(int kind, Action<uint, nint> handle)
    {
        _kind = kind;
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
                RecordingNative.TranslateMessage(in message);
                RecordingNative.DispatchMessage(in message);
            }
        }
        finally { RecordingNative.UnhookWindowsHookEx(hook); }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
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
