using System.Runtime.InteropServices;
using System.Windows.Interop;

namespace Winshot;

/// <summary>
/// Hidden top-level message window owned by the app. Hosts the tray icon callbacks, global hotkeys
/// (WM_HOTKEY), single-instance hand-off (WM_COPYDATA) and display/power change notifications.
/// Created once on the UI thread by <see cref="App"/>.
/// </summary>
public sealed class MessageWindow : IDisposable
{
    public const string WindowClassTitle = "Winshot.MessageWindow.{6E2D1C0B-5B7E-4C1E-9C69-2B8D4D7C1A11}";

    private static MessageWindow? _shared;
    public static MessageWindow Shared => _shared ?? throw new InvalidOperationException("MessageWindow not created");

    private readonly HwndSource _source;
    private readonly List<Func<IntPtr, int, IntPtr, IntPtr, IntPtr?>> _hooks = new();

    public IntPtr Handle => _source.Handle;

    /// <summary>Raised for WM_COPYDATA from a second instance (string payload).</summary>
    public event Action<string>? CopyDataReceived;
    /// <summary>Monitors added/removed/rearranged or DPI changed (NSApplication.didChangeScreenParametersNotification).</summary>
    public event Action? DisplaysChanged;
    /// <summary>System resumed from sleep (NSWorkspace.didWakeNotification).</summary>
    public event Action? SystemDidWake;
    /// <summary>Theme / settings change (light/dark switch etc).</summary>
    public event Action? SettingsChanged;

    public static MessageWindow Create()
    {
        _shared ??= new MessageWindow();
        return _shared;
    }

    private MessageWindow()
    {
        var p = new HwndSourceParameters(WindowClassTitle)
        {
            Width = 0,
            Height = 0,
            PositionX = -32000,
            PositionY = -32000,
            WindowStyle = 0, // WS_OVERLAPPED, never shown
            ExtendedWindowStyle = Native.WS_EX_TOOLWINDOW,
        };
        _source = new HwndSource(p);
        _source.AddHook(WndProc);
    }

    /// <summary>Adds a raw message hook. Return a value to mark the message handled.</summary>
    public void AddHook(Func<IntPtr, int, IntPtr, IntPtr, IntPtr?> hook) => _hooks.Add(hook);
    public void RemoveHook(Func<IntPtr, int, IntPtr, IntPtr, IntPtr?> hook) => _hooks.Remove(hook);

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        for (int i = 0; i < _hooks.Count; i++)
        {
            var r = _hooks[i](hwnd, msg, wParam, lParam);
            if (r.HasValue) { handled = true; return r.Value; }
        }
        switch (msg)
        {
            case Native.WM_COPYDATA:
                try
                {
                    var cds = Marshal.PtrToStructure<Native.COPYDATASTRUCT>(lParam);
                    var text = cds.lpData == IntPtr.Zero ? "" : Marshal.PtrToStringUni(cds.lpData, cds.cbData / 2);
                    Application.Current.Dispatcher.BeginInvoke(() => CopyDataReceived?.Invoke(text ?? ""));
                }
                catch (Exception ex) { Log.Error("WM_COPYDATA failed", ex); }
                handled = true;
                return new IntPtr(1);
            case Native.WM_DISPLAYCHANGE:
            case Native.WM_DPICHANGED:
                Application.Current.Dispatcher.BeginInvoke(() => DisplaysChanged?.Invoke());
                break;
            case Native.WM_SETTINGCHANGE:
                Application.Current.Dispatcher.BeginInvoke(() => SettingsChanged?.Invoke());
                break;
            case Native.WM_POWERBROADCAST:
                const int PBT_APMRESUMEAUTOMATIC = 0x12;
                if (wParam.ToInt32() == PBT_APMRESUMEAUTOMATIC)
                    Application.Current.Dispatcher.BeginInvoke(() => SystemDidWake?.Invoke());
                break;
        }
        return IntPtr.Zero;
    }

    /// <summary>Sends a string to the running instance's message window. Returns false if none is running.</summary>
    public static bool SendToRunningInstance(string payload)
    {
        var hwnd = Native.FindWindowEx(Native.HWND_MESSAGE, IntPtr.Zero, null, WindowClassTitle);
        if (hwnd == IntPtr.Zero) hwnd = Native.FindWindow(null, WindowClassTitle);
        if (hwnd == IntPtr.Zero) return false;
        var bytes = (payload.Length + 1) * 2;
        var ptr = Marshal.StringToHGlobalUni(payload);
        try
        {
            var cds = new Native.COPYDATASTRUCT { dwData = new IntPtr(0x57534854), cbData = payload.Length * 2, lpData = ptr };
            Native.GetWindowThreadProcessId(hwnd, out var pid);
            Native.AllowSetForegroundWindow((int)pid);
            Native.SendMessage(hwnd, Native.WM_COPYDATA, IntPtr.Zero, ref cds);
            return true;
        }
        finally { Marshal.FreeHGlobal(ptr); }
    }

    public void Dispose() => _source.Dispose();
}
