namespace Winshot;

/// <summary>
/// NSScreen equivalent. One per monitor.
///
/// Coordinate spaces used throughout Winshot:
/// <list type="bullet">
/// <item><b>Global pixels</b> — Windows virtual-screen coordinates in physical pixels
/// (<see cref="PixelBounds"/>). The only space that is unambiguous across mixed-DPI monitors.
/// Use it for anything that crosses monitors (last selection rect, recording rect, window snapping).</item>
/// <item><b>Local DIPs</b> — WPF device-independent units inside one monitor's overlay window, origin at the
/// monitor's top-left, y down. This is what macshot calls "points" in view coordinates.
/// <c>pixels = dips × <see cref="Scale"/></c> (macshot's backingScaleFactor).</item>
/// </list>
/// </summary>
public sealed class ScreenInfo : IEquatable<ScreenInfo>
{
    public IntPtr HMonitor { get; }
    /// <summary>Device name such as <c>\\.\DISPLAY1</c>; stable identity for a monitor.</summary>
    public string DeviceName { get; }
    /// <summary>Monitor bounds in global physical pixels.</summary>
    public Int32Rect PixelBounds { get; }
    /// <summary>Work area (excludes the taskbar) in global physical pixels (NSScreen.visibleFrame).</summary>
    public Int32Rect PixelWorkArea { get; }
    /// <summary>Effective DPI / 96 (macshot backingScaleFactor).</summary>
    public double Scale { get; }
    public bool IsPrimary { get; }

    /// <summary>Size of the monitor in local DIPs.</summary>
    public Size DipSize => new(PixelBounds.Width / Scale, PixelBounds.Height / Scale);
    /// <summary>Monitor rect in local DIPs (origin 0,0).</summary>
    public Rect LocalBounds => new(0, 0, PixelBounds.Width / Scale, PixelBounds.Height / Scale);
    /// <summary>Work area in local DIPs relative to this monitor's top-left.</summary>
    public Rect LocalWorkArea => new(
        (PixelWorkArea.X - PixelBounds.X) / Scale, (PixelWorkArea.Y - PixelBounds.Y) / Scale,
        PixelWorkArea.Width / Scale, PixelWorkArea.Height / Scale);

    /// <summary>
    /// Bounds expressed in WPF "screen DIPs" as used by <c>Window.Left/Top</c> for a window that lives on this
    /// monitor (per-monitor-v2: Left/Top = pixel position / this monitor's scale).
    /// </summary>
    public Rect WindowBounds => new(PixelBounds.X / Scale, PixelBounds.Y / Scale, PixelBounds.Width / Scale, PixelBounds.Height / Scale);

    public Rect WindowWorkArea => new(PixelWorkArea.X / Scale, PixelWorkArea.Y / Scale, PixelWorkArea.Width / Scale, PixelWorkArea.Height / Scale);

    private ScreenInfo(IntPtr hMonitor, string deviceName, Int32Rect bounds, Int32Rect work, double scale, bool primary)
    {
        HMonitor = hMonitor; DeviceName = deviceName; PixelBounds = bounds; PixelWorkArea = work; Scale = scale; IsPrimary = primary;
    }

    // MARK: - Conversions

    public Point LocalToGlobalPixel(Point localDip) => new(PixelBounds.X + localDip.X * Scale, PixelBounds.Y + localDip.Y * Scale);
    public Point GlobalPixelToLocal(Point globalPixel) => new((globalPixel.X - PixelBounds.X) / Scale, (globalPixel.Y - PixelBounds.Y) / Scale);

    public Rect LocalToGlobalPixel(Rect localDip) => new(
        PixelBounds.X + localDip.X * Scale, PixelBounds.Y + localDip.Y * Scale, localDip.Width * Scale, localDip.Height * Scale);

    public Rect GlobalPixelToLocal(Rect globalPixel) => new(
        (globalPixel.X - PixelBounds.X) / Scale, (globalPixel.Y - PixelBounds.Y) / Scale, globalPixel.Width / Scale, globalPixel.Height / Scale);

    /// <summary>Local DIP rect → pixel rect inside this monitor's screenshot (origin = monitor top-left), rounded outward.</summary>
    public Int32Rect LocalToImagePixels(Rect localDip)
    {
        int x0 = (int)Math.Floor(localDip.Left * Scale + 1e-6), y0 = (int)Math.Floor(localDip.Top * Scale + 1e-6);
        int x1 = (int)Math.Ceiling(localDip.Right * Scale - 1e-6), y1 = (int)Math.Ceiling(localDip.Bottom * Scale - 1e-6);
        x0 = Math.Clamp(x0, 0, PixelBounds.Width); x1 = Math.Clamp(x1, 0, PixelBounds.Width);
        y0 = Math.Clamp(y0, 0, PixelBounds.Height); y1 = Math.Clamp(y1, 0, PixelBounds.Height);
        return new Int32Rect(x0, y0, Math.Max(0, x1 - x0), Math.Max(0, y1 - y0));
    }

    public bool ContainsGlobalPixel(Point p) =>
        p.X >= PixelBounds.X && p.Y >= PixelBounds.Y && p.X < PixelBounds.X + PixelBounds.Width && p.Y < PixelBounds.Y + PixelBounds.Height;

    // MARK: - Enumeration

    /// <summary>NSScreen.screens. Primary first, then left-to-right.</summary>
    public static IReadOnlyList<ScreenInfo> All
    {
        get
        {
            var list = new List<ScreenInfo>();
            Native.EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (IntPtr h, IntPtr _, ref Native.RECT _, IntPtr _) =>
            {
                var s = FromHandle(h);
                if (s != null) list.Add(s);
                return true;
            }, IntPtr.Zero);
            return list.OrderByDescending(s => s.IsPrimary).ThenBy(s => s.PixelBounds.X).ThenBy(s => s.PixelBounds.Y).ToList();
        }
    }

    /// <summary>NSScreen.main (primary monitor).</summary>
    public static ScreenInfo Primary => All.FirstOrDefault(s => s.IsPrimary) ?? All.First();

    /// <summary>The monitor containing the mouse pointer.</summary>
    public static ScreenInfo UnderCursor
    {
        get
        {
            Native.GetCursorPos(out var p);
            return FromHandle(Native.MonitorFromPoint(p, Native.MONITOR_DEFAULTTONEAREST)) ?? Primary;
        }
    }

    public static ScreenInfo FromGlobalPixel(Point p) =>
        FromHandle(Native.MonitorFromPoint(new Native.POINT((int)Math.Floor(p.X), (int)Math.Floor(p.Y)), Native.MONITOR_DEFAULTTONEAREST)) ?? Primary;

    public static ScreenInfo FromWindow(IntPtr hwnd) =>
        FromHandle(Native.MonitorFromWindow(hwnd, Native.MONITOR_DEFAULTTONEAREST)) ?? Primary;

    public static ScreenInfo? FromDeviceName(string name) => All.FirstOrDefault(s => s.DeviceName == name);

    /// <summary>The screen with the largest intersection with a global pixel rect.</summary>
    public static ScreenInfo FromGlobalPixelRect(Rect r)
    {
        ScreenInfo? best = null; double bestArea = -1;
        foreach (var s in All)
        {
            var b = new Rect(s.PixelBounds.X, s.PixelBounds.Y, s.PixelBounds.Width, s.PixelBounds.Height);
            var i = Rect.Intersect(b, r);
            var area = i.IsEmpty ? 0 : i.Width * i.Height;
            if (area > bestArea) { bestArea = area; best = s; }
        }
        return best ?? Primary;
    }

    /// <summary>Global pointer location in physical pixels (NSEvent.mouseLocation).</summary>
    public static Point CursorGlobalPixel
    {
        get { Native.GetCursorPos(out var p); return new Point(p.X, p.Y); }
    }

    /// <summary>Union of all monitors in global pixels.</summary>
    public static Int32Rect VirtualScreenPixels => new(
        Native.GetSystemMetrics(Native.SM_XVIRTUALSCREEN), Native.GetSystemMetrics(Native.SM_YVIRTUALSCREEN),
        Native.GetSystemMetrics(Native.SM_CXVIRTUALSCREEN), Native.GetSystemMetrics(Native.SM_CYVIRTUALSCREEN));

    public static ScreenInfo? FromHandle(IntPtr hMonitor)
    {
        if (hMonitor == IntPtr.Zero) return null;
        var mi = new Native.MONITORINFOEX { cbSize = System.Runtime.InteropServices.Marshal.SizeOf<Native.MONITORINFOEX>() };
        if (!Native.GetMonitorInfo(hMonitor, ref mi)) return null;
        double scale = 1;
        if (Native.GetDpiForMonitor(hMonitor, Native.MDT_EFFECTIVE_DPI, out var dx, out _) == 0 && dx > 0) scale = dx / 96.0;
        return new ScreenInfo(hMonitor, mi.szDevice ?? "", mi.rcMonitor.ToInt32Rect(), mi.rcWork.ToInt32Rect(), scale,
            (mi.dwFlags & Native.MONITORINFOF_PRIMARY) != 0);
    }

    public bool Equals(ScreenInfo? other) => other != null && other.DeviceName == DeviceName && other.PixelBounds == PixelBounds;
    public override bool Equals(object? obj) => obj is ScreenInfo s && Equals(s);
    public override int GetHashCode() => HashCode.Combine(DeviceName, PixelBounds.X, PixelBounds.Y);
    public override string ToString() => $"{DeviceName} {PixelBounds.X},{PixelBounds.Y} {PixelBounds.Width}x{PixelBounds.Height} @{Scale:0.##}x";
}
