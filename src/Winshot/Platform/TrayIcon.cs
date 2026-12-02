using Microsoft.Win32;
using System.Runtime.InteropServices;
using System.Security;

namespace Winshot;

/// <summary>
/// Notification-area icon — the Windows equivalent of macshot's NSStatusItem (menu bar icon).
/// Left click and right click both raise <see cref="Clicked"/> (macshot opens its menu on any click).
/// </summary>
public sealed class TrayIcon : IDisposable
{
    private const int CallbackMessage = Native.WM_APP + 0x51;
    private const uint NIM_ADD = 0, NIM_MODIFY = 1, NIM_DELETE = 2, NIM_SETVERSION = 4;
    private const uint NIF_MESSAGE = 0x1, NIF_ICON = 0x2, NIF_TIP = 0x4, NIF_SHOWTIP = 0x80;
    private const int NOTIFYICON_VERSION_4 = 4;
    private const int NIN_SELECT = 0x400, NIN_KEYSELECT = 0x401, WM_CONTEXTMENU = 0x007B;
    private const string NotifyIconSettingsPath = @"Control Panel\NotifyIconSettings";

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct NOTIFYICONDATAW
    {
        public int cbSize;
        public IntPtr hWnd;
        public uint uID;
        public uint uFlags;
        public uint uCallbackMessage;
        public IntPtr hIcon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string szTip;
        public uint dwState, dwStateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string szInfo;
        public uint uVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string szInfoTitle;
        public uint dwInfoFlags;
        public Guid guidItem;
        public IntPtr hBalloonIcon;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern bool Shell_NotifyIcon(uint dwMessage, ref NOTIFYICONDATAW lpData);

    [StructLayout(LayoutKind.Sequential)]
    private struct NOTIFYICONIDENTIFIER { public int cbSize; public IntPtr hWnd; public uint uID; public Guid guidItem; }
    [DllImport("shell32.dll")] private static extern int Shell_NotifyIconGetRect(ref NOTIFYICONIDENTIFIER identifier, out Native.RECT iconLocation);

    private readonly uint _id = 1;
    private IntPtr _hIcon;
    private string _tooltip = PlatformText.AppName;
    private bool _added;
    private bool _visible = true;
    private readonly uint _taskbarCreatedMessage;

    /// <summary>Raised on left or right click (anchor = global pixel point to show the menu at).</summary>
    public event Action<Point>? Clicked;

    public TrayIcon()
    {
        _taskbarCreatedMessage = Native.RegisterWindowMessage("TaskbarCreated");
        MessageWindow.Shared.AddHook(Hook);
    }

    /// <summary>Hide/show the icon (Settings: "Hide menu bar icon").</summary>
    public bool IsVisible
    {
        get => _visible;
        set
        {
            if (_visible == value) return;
            _visible = value;
            if (value) Add(); else Remove();
        }
    }

    public string Tooltip
    {
        get => _tooltip;
        set { _tooltip = value; if (_added) Modify(NIF_TIP | NIF_SHOWTIP); }
    }

    /// <summary>Sets the icon from a rendered bitmap (size ≈ SM_CXSMICON at the primary DPI).</summary>
    public void SetImage(BitmapSource image)
    {
        var old = _hIcon;
        _hIcon = HBitmapFactory.CreateIcon(image);
        if (_visible) { if (_added) Modify(NIF_ICON); else Add(); }
        if (old != IntPtr.Zero) Native.DestroyIcon(old);
    }

    internal void PromoteOnFirstLaunch()
    {
        const string promotedKey = "trayIconPromotedOnce";
        if (Defaults.Bool(promotedKey)) return;
        Defaults.Set(promotedKey, true);
        if (!_added || !OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000) ||
            Environment.ProcessPath is not { } executablePath) return;

        _ = Task.Run(async () =>
        {
            // Explorer can create the entry after Shell_NotifyIcon returns.
            for (int attempt = 0; attempt <= 5; attempt++)
            {
                if (attempt > 0) await Task.Delay(TimeSpan.FromSeconds(1)).ConfigureAwait(false);
                try
                {
                    using var settings = Registry.CurrentUser.OpenSubKey(NotifyIconSettingsPath);
                    if (settings is null || !TryPromoteRegistryEntry(settings, executablePath)) continue;
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or SecurityException)
                {
                    return;
                }

                MainThread.Async(() =>
                {
                    if (!_added) return;
                    Remove();
                    Add();
                });
                return;
            }
        });
    }

    internal static bool TryPromoteRegistryEntry(RegistryKey settings, string executablePath)
    {
        foreach (string name in settings.GetSubKeyNames())
        {
            using var entry = settings.OpenSubKey(name);
            if (entry?.GetValue("ExecutablePath") is not string path ||
                !path.Equals(executablePath, StringComparison.OrdinalIgnoreCase)) continue;

            using var writableEntry = settings.OpenSubKey(name, writable: true);
            if (writableEntry is null) continue;
            writableEntry.SetValue("IsPromoted", 1, RegistryValueKind.DWord);
            return true;
        }
        return false;
    }

    /// <summary>Pixel size the tray expects for the icon on the primary monitor.</summary>
    public static int PreferredPixelSize => (int)Math.Round(16 * ScreenInfo.Primary.Scale);

    /// <summary>Global-pixel rect of the icon, if Windows reports one (anchor for menus).</summary>
    public Rect? IconRect
    {
        get
        {
            var ident = new NOTIFYICONIDENTIFIER { cbSize = Marshal.SizeOf<NOTIFYICONIDENTIFIER>(), hWnd = MessageWindow.Shared.Handle, uID = _id };
            return Shell_NotifyIconGetRect(ref ident, out var r) == 0 ? new Rect(r.Left, r.Top, r.Width, r.Height) : null;
        }
    }

    private NOTIFYICONDATAW Data(uint flags) => new()
    {
        cbSize = Marshal.SizeOf<NOTIFYICONDATAW>(),
        hWnd = MessageWindow.Shared.Handle,
        uID = _id,
        uFlags = flags,
        uCallbackMessage = CallbackMessage,
        hIcon = _hIcon,
        szTip = _tooltip.Length > 127 ? _tooltip[..127] : _tooltip,
        szInfo = "",
        szInfoTitle = "",
        uVersion = NOTIFYICON_VERSION_4,
    };

    private void Add()
    {
        if (_hIcon == IntPtr.Zero) return;
        var d = Data(NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP);
        _added = Shell_NotifyIcon(NIM_ADD, ref d);
        if (_added) Shell_NotifyIcon(NIM_SETVERSION, ref d);
    }

    private void Modify(uint flags)
    {
        var d = Data(flags);
        if (!Shell_NotifyIcon(NIM_MODIFY, ref d)) Add();
    }

    private void Remove()
    {
        if (!_added) return;
        var d = Data(0);
        Shell_NotifyIcon(NIM_DELETE, ref d);
        _added = false;
    }

    private IntPtr? Hook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam)
    {
        if (msg == _taskbarCreatedMessage && _taskbarCreatedMessage != 0)
        {
            _added = false;
            if (_visible) Add();
            return null;
        }
        if (msg != CallbackMessage) return null;
        int ev = (int)(lParam.ToInt64() & 0xFFFF);
        if (ev == NIN_SELECT || ev == NIN_KEYSELECT || ev == WM_CONTEXTMENU)
        {
            // Version 4: wParam carries the anchor point in screen pixels.
            int x = unchecked((short)(wParam.ToInt64() & 0xFFFF));
            int y = unchecked((short)((wParam.ToInt64() >> 16) & 0xFFFF));
            var anchor = new Point(x, y);
            Application.Current.Dispatcher.BeginInvoke(() => Clicked?.Invoke(anchor));
        }
        return IntPtr.Zero;
    }

    public void Dispose()
    {
        Remove();
        MessageWindow.Shared.RemoveHook(Hook);
        if (_hIcon != IntPtr.Zero) { Native.DestroyIcon(_hIcon); _hIcon = IntPtr.Zero; }
    }
}
