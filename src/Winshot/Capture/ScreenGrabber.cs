using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace Winshot;

/// <summary>One monitor's frozen screenshot (macshot <c>ScreenCapture</c>).</summary>
public sealed class CapturedScreen
{
    public required ScreenInfo Screen { get; init; }
    /// <summary>Physical-pixel image of the whole monitor. DPI = 96 × scale so its WPF size equals the monitor's DIP size.</summary>
    public required BitmapSource Image { get; init; }
    public DateTime CapturedAt { get; init; } = DateTime.Now;
}

/// <summary>
/// Low-level, fast pixel grabbing (GDI BitBlt from the composed desktop). Used for screenshots,
/// scroll-capture frames and color sampling. Recording uses Windows.Graphics.Capture instead.
/// Typical cost: ~10–30 ms for a 4K monitor.
/// </summary>
public static class ScreenGrabber
{
    /// <summary>Captures a whole monitor. <paramref name="includeCursor"/> mirrors macshot's "captureCursor" setting.</summary>
    public static CapturedScreen? CaptureScreen(ScreenInfo screen, bool? includeCursor = null)
    {
        var img = CaptureGlobalPixels(screen.PixelBounds, screen.Scale, includeCursor ?? Defaults.Bool("captureCursor"));
        return img == null ? null : new CapturedScreen { Screen = screen, Image = img };
    }

    /// <summary>Captures every monitor, the one under the pointer first.</summary>
    public static List<CapturedScreen> CaptureAllScreens(bool? includeCursor = null)
    {
        var under = ScreenInfo.UnderCursor;
        var screens = ScreenInfo.All.OrderByDescending(s => s.Equals(under)).ToList();
        var result = new List<CapturedScreen>(screens.Count);
        foreach (var s in screens)
        {
            var c = CaptureScreen(s, includeCursor);
            if (c != null) result.Add(c);
        }
        return result;
    }

    /// <summary>Captures an arbitrary global-pixel rect (may span monitors). DPI defaults to 96 × the dominant monitor scale.</summary>
    public static BitmapSource? CaptureGlobalPixels(Int32Rect rect, double? scale = null, bool includeCursor = false)
    {
        if (rect.Width <= 0 || rect.Height <= 0) return null;
        double s = scale ?? ScreenInfo.FromGlobalPixelRect(rect.ToRect()).Scale;
        IntPtr screenDc = Native.GetDC(IntPtr.Zero);
        IntPtr memDc = Native.CreateCompatibleDC(screenDc);
        var bmi = new Native.BITMAPINFOHEADER
        {
            biSize = Marshal.SizeOf<Native.BITMAPINFOHEADER>(),
            biWidth = rect.Width,
            biHeight = -rect.Height, // top-down
            biPlanes = 1,
            biBitCount = 32,
            biCompression = Native.BI_RGB,
        };
        IntPtr hbmp = Native.CreateDIBSection(screenDc, ref bmi, Native.DIB_RGB_COLORS, out var bits, IntPtr.Zero, 0);
        if (hbmp == IntPtr.Zero)
        {
            Native.DeleteDC(memDc);
            Native.ReleaseDC(IntPtr.Zero, screenDc);
            return null;
        }
        IntPtr old = Native.SelectObject(memDc, hbmp);
        try
        {
            if (!Native.BitBlt(memDc, 0, 0, rect.Width, rect.Height, screenDc, rect.X, rect.Y, Native.SRCCOPY))
                return null;
            if (includeCursor) DrawCursor(memDc, rect.X, rect.Y);
            int stride = rect.Width * 4;
            var bmp = BitmapSource.Create(rect.Width, rect.Height, 96 * s, 96 * s, PixelFormats.Bgr32, null, bits, stride * rect.Height, stride);
            bmp.Freeze();
            return bmp;
        }
        finally
        {
            Native.SelectObject(memDc, old);
            Native.DeleteObject(hbmp);
            Native.DeleteDC(memDc);
            Native.ReleaseDC(IntPtr.Zero, screenDc);
        }
    }

    /// <summary>Color of one screen pixel (color sampler outside the frozen image).</summary>
    public static Color? PixelColor(Point globalPixel)
    {
        var img = CaptureGlobalPixels(new Int32Rect((int)globalPixel.X, (int)globalPixel.Y, 1, 1), 1, false);
        if (img == null) return null;
        var px = new byte[4];
        img.CopyPixels(px, 4, 0);
        return Color.FromRgb(px[2], px[1], px[0]);
    }

    private static void DrawCursor(IntPtr hdc, int originX, int originY)
    {
        var ci = new Native.CURSORINFO { cbSize = Marshal.SizeOf<Native.CURSORINFO>() };
        if (!Native.GetCursorInfo(ref ci) || (ci.flags & Native.CURSOR_SHOWING) == 0 || ci.hCursor == IntPtr.Zero) return;
        int hx = 0, hy = 0;
        if (Native.GetIconInfo(ci.hCursor, out var ii))
        {
            hx = ii.xHotspot; hy = ii.yHotspot;
            if (ii.hbmMask != IntPtr.Zero) Native.DeleteObject(ii.hbmMask);
            if (ii.hbmColor != IntPtr.Zero) Native.DeleteObject(ii.hbmColor);
        }
        Native.DrawIconEx(hdc, ci.ptScreenPos.X - originX - hx, ci.ptScreenPos.Y - originY - hy, ci.hCursor, 0, 0, 0, IntPtr.Zero, Native.DI_NORMAL);
    }

    /// <summary>
    /// Captures a single window's own pixels even when covered (PrintWindow / PW_RENDERFULLCONTENT).
    /// Returns null for windows that refuse (some DirectX surfaces); callers fall back to cropping the screen image.
    /// </summary>
    public static BitmapSource? CaptureWindow(IntPtr hwnd)
    {
        if (!Native.GetWindowRect(hwnd, out var wr) || wr.Width <= 0 || wr.Height <= 0) return null;
        IntPtr screenDc = Native.GetDC(IntPtr.Zero);
        IntPtr memDc = Native.CreateCompatibleDC(screenDc);
        var bmi = new Native.BITMAPINFOHEADER
        {
            biSize = Marshal.SizeOf<Native.BITMAPINFOHEADER>(), biWidth = wr.Width, biHeight = -wr.Height, biPlanes = 1, biBitCount = 32, biCompression = Native.BI_RGB,
        };
        IntPtr hbmp = Native.CreateDIBSection(screenDc, ref bmi, Native.DIB_RGB_COLORS, out var bits, IntPtr.Zero, 0);
        IntPtr old = Native.SelectObject(memDc, hbmp);
        try
        {
            const uint PW_RENDERFULLCONTENT = 2;
            if (!PrintWindow(hwnd, memDc, PW_RENDERFULLCONTENT)) return null;
            // Crop the invisible resize borders using the DWM visible frame.
            var frame = WindowList.VisibleFrame(hwnd) ?? wr;
            int x = Math.Max(0, frame.Left - wr.Left), y = Math.Max(0, frame.Top - wr.Top);
            int w = Math.Min(frame.Width, wr.Width - x), h = Math.Min(frame.Height, wr.Height - y);
            int stride = wr.Width * 4;
            var full = BitmapSource.Create(wr.Width, wr.Height, 96, 96, PixelFormats.Bgr32, null, bits, stride * wr.Height, stride);
            var scale = ScreenInfo.FromWindow(hwnd).Scale;
            var cropped = new CroppedBitmap(full, new Int32Rect(x, y, Math.Max(1, w), Math.Max(1, h)));
            var copy = new WriteableBitmap(cropped);
            var result = BitmapSource.Create(copy.PixelWidth, copy.PixelHeight, 96 * scale, 96 * scale, copy.Format, null,
                CopyPixels(copy), copy.PixelWidth * 4);
            result.Freeze();
            return result;
        }
        finally
        {
            Native.SelectObject(memDc, old);
            Native.DeleteObject(hbmp);
            Native.DeleteDC(memDc);
            Native.ReleaseDC(IntPtr.Zero, screenDc);
        }
    }

    private static byte[] CopyPixels(BitmapSource src)
    {
        int stride = src.PixelWidth * 4;
        var buf = new byte[stride * src.PixelHeight];
        src.CopyPixels(buf, stride, 0);
        return buf;
    }

    [DllImport("user32.dll")] private static extern bool PrintWindow(IntPtr hwnd, IntPtr hdcBlt, uint nFlags);
}

/// <summary>A visible top-level window (CGWindowListCopyWindowInfo entry).</summary>
public sealed class WindowInfo
{
    public required IntPtr Handle { get; init; }
    /// <summary>Visible frame (DWM extended frame bounds, no invisible resize border) in global pixels.</summary>
    public required Rect PixelFrame { get; init; }
    public required string Title { get; init; }
    public required string AppName { get; init; }
    public required int ProcessId { get; init; }
    /// <summary>0 = frontmost.</summary>
    public required int ZOrder { get; init; }
    public string ClassName { get; init; } = "";
    public bool IsTopmost { get; init; }
}

/// <summary>Enumerates on-screen windows in z-order (front to back), excluding Winshot's own windows.</summary>
public static class WindowList
{
    private static readonly HashSet<string> IgnoredClasses = new(StringComparer.Ordinal)
    {
        "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow",
        "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland", "XamlExplorerHostIslandWindow",
    };

    public static List<WindowInfo> Snapshot(bool includeOwnProcess = false)
    {
        var list = new List<WindowInfo>();
        int myPid = Environment.ProcessId;
        int z = 0;
        var names = new Dictionary<int, string>();
        Native.EnumWindows((h, _) =>
        {
            if (!Native.IsWindowVisible(h) || Native.IsIconic(h)) return true;
            if (IsCloaked(h)) return true;
            Native.GetWindowThreadProcessId(h, out var pid);
            if (!includeOwnProcess && pid == myPid) return true;
            var cls = ClassName(h);
            if (IgnoredClasses.Contains(cls)) return true;
            long ex = Native.GetWindowLongPtr(h, Native.GWL_EXSTYLE).ToInt64();
            if ((ex & Native.WS_EX_TOOLWINDOW) != 0 && Native.GetWindow(h, Native.GW_OWNER) == IntPtr.Zero && string.IsNullOrEmpty(Title(h)))
                return true;
            var frame = VisibleFrame(h);
            if (frame == null) return true;
            var f = frame.Value;
            if (f.Width < 8 || f.Height < 8) return true;
            if (!names.TryGetValue((int)pid, out var app))
            {
                app = ProcessName((int)pid);
                names[(int)pid] = app;
            }
            list.Add(new WindowInfo
            {
                Handle = h,
                PixelFrame = new Rect(f.Left, f.Top, f.Width, f.Height),
                Title = Title(h),
                AppName = app,
                ProcessId = (int)pid,
                ZOrder = z++,
                ClassName = cls,
                IsTopmost = (ex & Native.WS_EX_TOPMOST) != 0,
            });
            return true;
        }, IntPtr.Zero);
        return list;
    }

    /// <summary>The frontmost app's main window title (filename template {window}).</summary>
    public static string? ForegroundWindowTitle()
    {
        var h = Native.GetForegroundWindow();
        if (h == IntPtr.Zero) return null;
        var t = Title(Native.GetAncestor(h, Native.GA_ROOT));
        return string.IsNullOrWhiteSpace(t) ? null : t;
    }

    /// <summary>Process name of the foreground window ({app} token, recording archive names).</summary>
    public static string? ForegroundAppName()
    {
        var h = Native.GetForegroundWindow();
        if (h == IntPtr.Zero) return null;
        Native.GetWindowThreadProcessId(h, out var pid);
        return pid == Environment.ProcessId ? null : ProcessName((int)pid);
    }

    public static Native.RECT? VisibleFrame(IntPtr h)
    {
        if (Native.DwmGetWindowAttribute(h, Native.DWMWA_EXTENDED_FRAME_BOUNDS, out Native.RECT r, Marshal.SizeOf<Native.RECT>()) == 0)
            return r;
        return Native.GetWindowRect(h, out var wr) ? wr : null;
    }

    public static bool IsCloaked(IntPtr h) =>
        Native.DwmGetWindowAttribute(h, Native.DWMWA_CLOAKED, out int cloaked, sizeof(int)) == 0 && cloaked != 0;

    public static string Title(IntPtr h)
    {
        int len = Native.GetWindowTextLength(h);
        if (len <= 0) return "";
        var sb = new StringBuilder(len + 1);
        Native.GetWindowText(h, sb, sb.Capacity);
        return sb.ToString();
    }

    public static string ClassName(IntPtr h)
    {
        var sb = new StringBuilder(256);
        Native.GetClassName(h, sb, sb.Capacity);
        return sb.ToString();
    }

    public static string ProcessName(int pid)
    {
        try
        {
            using var p = Process.GetProcessById(pid);
            try
            {
                var desc = p.MainModule?.FileVersionInfo.FileDescription;
                if (!string.IsNullOrWhiteSpace(desc)) return desc!;
            }
            catch { }
            return p.ProcessName;
        }
        catch { return ""; }
    }
}
