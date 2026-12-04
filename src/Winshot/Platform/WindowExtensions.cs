using System.Windows.Interop;

namespace Winshot;

/// <summary>
/// NSWindow/NSPanel behaviours for WPF windows: window levels, non-activating panels,
/// click-through, capture exclusion, exact pixel placement on a monitor.
/// </summary>
public static class WindowExtensions
{
    extension(Window w)
    {
        public IntPtr Handle => new WindowInteropHelper(w).EnsureHandle();

        /// <summary>
        /// Places the window at an exact global-pixel rect. Use this instead of Left/Top/Width/Height when
        /// the target monitor's DPI may differ from where the window currently is (per-monitor-v2).
        /// </summary>
        public void SetPixelBounds(Int32Rect pixels, bool activate = false)
        {
            var h = w.Handle;
            uint flags = Native.SWP_NOZORDER | Native.SWP_NOOWNERZORDER | (activate ? 0 : Native.SWP_NOACTIVATE);
            Native.SetWindowPos(h, IntPtr.Zero, pixels.X, pixels.Y, pixels.Width, pixels.Height, flags);
            // A move across monitors changes DPI; apply twice so the final size is in the destination's DPI.
            Native.SetWindowPos(h, IntPtr.Zero, pixels.X, pixels.Y, pixels.Width, pixels.Height, flags);
        }

        /// <summary>Global-pixel bounds of the window.</summary>
        public Int32Rect PixelBounds
        {
            get { Native.GetWindowRect(w.Handle, out var r); return r.ToInt32Rect(); }
        }

        /// <summary>WS_EX_TOOLWINDOW: no taskbar button, not in Alt+Tab (LSUIElement panels).</summary>
        public void MakeToolWindow()
        {
            var h = w.Handle;
            long ex = Native.GetWindowLongPtr(h, Native.GWL_EXSTYLE).ToInt64();
            ex |= Native.WS_EX_TOOLWINDOW;
            ex &= ~(long)Native.WS_EX_APPWINDOW;
            Native.SetWindowLongPtr(h, Native.GWL_EXSTYLE, new IntPtr(ex));
            w.ShowInTaskbar = false;
        }

        /// <summary>WS_EX_NOACTIVATE: clicking the window does not steal focus (non-activating NSPanel).</summary>
        public void MakeNonActivating(bool enabled = true) => w.SetExStyle(Native.WS_EX_NOACTIVATE, enabled);

        /// <summary>Mouse events pass through (ignoresMouseEvents = true).</summary>
        public void SetClickThrough(bool enabled) => w.SetExStyle(Native.WS_EX_TRANSPARENT | Native.WS_EX_LAYERED, enabled);

        public void SetExStyle(int bits, bool enabled)
        {
            var h = w.Handle;
            long ex = Native.GetWindowLongPtr(h, Native.GWL_EXSTYLE).ToInt64();
            ex = enabled ? ex | (uint)bits : ex & ~(long)(uint)bits;
            Native.SetWindowLongPtr(h, Native.GWL_EXSTYLE, new IntPtr(ex));
        }

        /// <summary>
        /// Hides the window from screenshots and recordings (sharingType = .none). Use for HUDs, toolbars and
        /// overlays that must not appear in captured pixels.
        /// </summary>
        public void ExcludeFromCapture(bool exclude = true) =>
            Native.SetWindowDisplayAffinity(w.Handle, exclude ? Native.WDA_EXCLUDEFROMCAPTURE : Native.WDA_NONE);

        /// <summary>Topmost z-order (floating / screenSaver window level).</summary>
        public void SetTopmostLevel(bool topmost = true)
        {
            w.Topmost = topmost;
            Native.SetWindowPos(w.Handle, topmost ? Native.HWND_TOPMOST : Native.HWND_NOTOPMOST, 0, 0, 0, 0,
                Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
        }

        /// <summary>orderFrontRegardless(): show and raise without activating.</summary>
        public void OrderFrontRegardless()
        {
            var h = w.Handle;
            if (!w.IsVisible)
            {
                w.ShowActivated = false;
                w.Show();
            }
            Native.SetWindowPos(h, w.Topmost ? Native.HWND_TOPMOST : Native.HWND_TOP, 0, 0, 0, 0,
                Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE | Native.SWP_SHOWWINDOW);
        }

        /// <summary>makeKeyAndOrderFront + NSApp.activate: show, raise and take keyboard focus reliably.</summary>
        public void MakeKeyAndOrderFront()
        {
            if (!w.IsVisible) w.Show();
            if (w.WindowState == WindowState.Minimized) w.WindowState = WindowState.Normal;
            ForegroundHelper.ForceForeground(w.Handle);
            w.Activate();
            w.Focus();
        }

        /// <summary>Windows 11 rounded corners (DWMWCP_*). No-op on Windows 10.</summary>
        public void SetCornerPreference(int preference)
        {
            int v = preference;
            Native.DwmSetWindowAttribute(w.Handle, Native.DWMWA_WINDOW_CORNER_PREFERENCE, ref v, sizeof(int));
        }

        /// <summary>Dark title bar for standard (titled) windows.</summary>
        public void SetDarkTitleBar(bool dark)
        {
            int v = dark ? 1 : 0;
            Native.DwmSetWindowAttribute(w.Handle, Native.DWMWA_USE_IMMERSIVE_DARK_MODE, ref v, sizeof(int));
        }

        /// <summary>DPI scale of the monitor the window is on.</summary>
        public double DpiScale
        {
            get
            {
                var dpi = Native.GetDpiForWindow(w.Handle);
                return dpi > 0 ? dpi / 96.0 : 1.0;
            }
        }

        public ScreenInfo Screen => ScreenInfo.FromWindow(w.Handle);
    }
}

/// <summary>Reliable focus transfer (NSApp.activate(options: .activateIgnoringOtherApps) equivalent).</summary>
public static class ForegroundHelper
{
    public static void ForceForeground(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return;
        var fg = Native.GetForegroundWindow();
        if (fg == hwnd) return;
        uint fgThread = Native.GetWindowThreadProcessId(fg, out _);
        uint thisThread = Native.GetCurrentThreadId();
        bool attached = false;
        if (fgThread != 0 && fgThread != thisThread)
            attached = Native.AttachThreadInput(thisThread, fgThread, true);
        try
        {
            // An Alt key tap makes SetForegroundWindow succeed when another process owns the foreground.
            if (!Native.SetForegroundWindow(hwnd))
            {
                Native.keybd_event(0x12, 0, 0, UIntPtr.Zero);
                Native.keybd_event(0x12, 0, 2, UIntPtr.Zero);
                Native.SetForegroundWindow(hwnd);
            }
            Native.BringWindowToTop(hwnd);
            Native.SetActiveWindow(hwnd);
        }
        finally
        {
            if (attached) Native.AttachThreadInput(thisThread, fgThread, false);
        }
        // Over an app running as administrator Windows drops the Alt tap and refuses AttachThreadInput; the
        // Run as administrator helper can still hand Winshot the focus.
        if (Native.GetForegroundWindow() != hwnd) ElevatedHelper.TryActivate(hwnd);
    }

    /// <summary>Returns focus to a previously active top-level window (returnFocusIfNeeded).</summary>
    public static void Activate(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero || !Native.IsWindow(hwnd)) return;
        if (Native.IsIconic(hwnd)) Native.ShowWindow(hwnd, Native.SW_RESTORE);
        ForceForeground(hwnd);
    }
}

/// <summary>Light/dark helpers (NSApp.effectiveAppearance).</summary>
public static class SystemAppearance
{
    /// <summary>True when Windows apps use the dark theme (Settings → Personalization → Colors).</summary>
    public static bool IsDarkMode
    {
        get
        {
            try
            {
                using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
                return key?.GetValue("AppsUseLightTheme") is int v && v == 0;
            }
            catch { return false; }
        }
    }

    /// <summary>True when the taskbar / tray uses the dark theme (affects tray icon color).</summary>
    public static bool IsSystemDark
    {
        get
        {
            try
            {
                using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
                return key?.GetValue("SystemUsesLightTheme") is int v ? v == 0 : true;
            }
            catch { return true; }
        }
    }

    /// <summary>Windows accent color (NSColor.controlAccentColor).</summary>
    public static Color AccentColor
    {
        get
        {
            try
            {
                var settings = new global::Windows.UI.ViewManagement.UISettings();
                var c = settings.GetColorValue(global::Windows.UI.ViewManagement.UIColorType.Accent);
                return Color.FromArgb(c.A, c.R, c.G, c.B);
            }
            catch { return MacColors.ControlAccent; }
        }
    }

    private static bool _darkMenusEnabled;

    /// <summary>
    /// Lets native menus (tray menu, context menus) follow the Windows app theme. Win32 popup menus only
    /// draw dark when the process opts in (uxtheme SetPreferredAppMode = AllowDark) and the menu's owner
    /// window is allowed dark mode; <see cref="NativeMenu"/> does the per-owner part.
    /// </summary>
    public static void EnableDarkNativeMenus()
    {
        try
        {
            if (!_darkMenusEnabled)
            {
                Native.SetPreferredAppMode(1 /* AllowDark: follow the system app theme */);
                _darkMenusEnabled = true;
            }
            Native.RefreshImmersiveColorPolicyState();
            Native.FlushMenuThemes();
        }
        catch { }
    }

    /// <summary>Opts one window into dark native menus / common controls (owner of a popup menu).</summary>
    public static void AllowDarkMenus(IntPtr owner)
    {
        if (owner == IntPtr.Zero) return;
        try
        {
            EnableDarkNativeMenus();
            Native.AllowDarkModeForWindow(owner, true);
        }
        catch { }
    }
}
