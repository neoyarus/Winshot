using System.Windows.Automation;

namespace Winshot;

public partial class OverlayView
{
    public enum SnapMode { Window, Element, Off }
    public readonly record struct WindowSnapResult(Rect Rect, IntPtr WindowID, int OwnerPID);
    public const string BrowserElementSnapEnabledKey = "browserElementSnapEnabled";

    public SnapMode SnapModeSetting
    {
        get
        {
            int raw = Defaults.Integer("captureSnapMode", -1);
            if (raw is >= 0 and <= 2)
                return (SnapMode)raw;
            return Defaults.Bool("windowSnapEnabled", true) ? SnapMode.Window : SnapMode.Off;
        }
        set
        {
            Defaults.Set("captureSnapMode", (int)value);
            Defaults.Set("windowSnapEnabled", value != SnapMode.Off);
            RefreshSnapMode();
        }
    }

    public bool BoundarySnapEnabled => Defaults.Bool("boundarySnapEnabled", true);
    public Rect? HoveredSnapRect { get; set; }
    public IntPtr? HoveredSnapWindowID { get; set; }
    public bool SelectionIsWindowSnap { get; set; }
    public IntPtr? SnappedWindowID { get; set; }
    public BitmapSource? SnappedWindowImage { get; set; }

    private IReadOnlyList<WindowInfo> snapWindows = [];
    private readonly Dictionary<(IntPtr Window, int X, int Y), Rect?> elementCache = [];
    private Task<Rect?>? elementWorker;
    private Point? pendingElementPoint;
    private int snapGeneration;
    private BoundarySnapIndex? boundarySnapIndex;
    private int boundaryGeneration;
    private Rect boundarySnapDrawRect;
    private bool pendingAutoAdjustSelection;
    private double? boundarySnapGuideX;
    private double? boundarySnapGuideY;
    private const double BoundarySnapRadiusPoints = 4;

    public void SetWindowSnapshot(IReadOnlyList<WindowInfo> candidates)
    {
        ResetSnapTargets();
        snapWindows = candidates.OrderBy(window => window.ZOrder).ToArray();
    }

    public void RefreshSnapMode()
    {
        snapGeneration++;
        elementCache.Clear();
        pendingElementPoint = null;
        HoveredSnapRect = null;
        HoveredSnapWindowID = null;
        if (IsMouseOver)
            QuerySnapTarget(Mouse.GetPosition(this));
        DrawChrome();
    }

    public void CycleSnapMode()
    {
        SnapModeSetting = SnapModeSetting switch
        {
            SnapMode.Window => SnapMode.Off,
            SnapMode.Off => SnapMode.Element,
            _ => SnapMode.Window
        };
        OverlayDelegate?.OverlayViewDidChangeSnapMode();
    }

    public static WindowSnapResult? WindowRectOnBackground(Point globalPixel, ScreenInfo screen,
        IReadOnlyList<WindowInfo> candidates)
    {
        foreach (var candidate in candidates)
        {
            if (!candidate.PixelFrame.Contains(globalPixel))
                continue;
            var rect = Rect.Intersect(screen.GlobalPixelToLocal(candidate.PixelFrame), screen.LocalBounds);
            if (HasArea(rect))
                return new WindowSnapResult(rect, candidate.Handle, candidate.ProcessId);
        }

        return null;
    }

    private void QuerySnapTarget(Point point)
    {
        if (CaptureScreen is not { } screen || ScreenshotImage == null || State != SelectionState.Idle
            || HasSelectionArea(RemoteSelectionRect))
            return;

        var mode = SnapModeSetting;
        var pixel = screen.LocalToGlobalPixel(point);
        var candidate = mode == SnapMode.Off ? null : WindowRectOnBackground(pixel, screen, snapWindows);

        if (candidate is { } target && mode == SnapMode.Element && IsElementSnapEnabled(target.WindowID))
        {
            // The opaque, topmost overlay may be the element under the pointer. The
            // selected HWND also lets the worker search its own UIA tree directly.
            var key = (target.WindowID, (int)Math.Floor(pixel.X), (int)Math.Floor(pixel.Y));
            if (elementCache.TryGetValue(key, out var cached))
            {
                SetSnapHighlight(LocalElementRect(screen, target.Rect, cached), target.WindowID);
            }
            else
            {
                SetSnapHighlight(target.Rect, target.WindowID);
                pendingElementPoint = point;
                if (elementWorker == null)
                    _ = QueryElementAsync(screen, target, key, pixel);
            }
            return;
        }

        pendingElementPoint = null;
        SetSnapHighlight(candidate?.Rect, candidate?.WindowID);
    }

    private bool IsElementSnapEnabled(IntPtr hwnd)
    {
        if (Defaults.Bool(BrowserElementSnapEnabledKey, true))
            return true;
        var window = snapWindows.FirstOrDefault(window => window.Handle == hwnd);
        if (window == null)
            return false;

        return !window.ClassName.StartsWith("Chrome_WidgetWin_", StringComparison.OrdinalIgnoreCase)
            && !window.ClassName.StartsWith("Mozilla", StringComparison.OrdinalIgnoreCase)
            && !window.AppName.Contains("firefox", StringComparison.OrdinalIgnoreCase);
    }

    private async Task QueryElementAsync(ScreenInfo screen, WindowSnapResult window,
        (IntPtr Window, int X, int Y) key, Point globalPixel)
    {
        int generation = snapGeneration;
        pendingElementPoint = null;
        var worker = Task.Run(() => ElementSnapResult(globalPixel, window.WindowID, window.OwnerPID));
        elementWorker = worker;
        try
        {
            var rect = await worker.WaitAsync(TimeSpan.FromMilliseconds(120));
            if (generation == snapGeneration)
            {
                if (elementCache.Count >= 128)
                    elementCache.Clear();
                elementCache[key] = rect;
                if (pendingElementPoint == null && State == SelectionState.Idle && SnapModeSetting == SnapMode.Element)
                    SetSnapHighlight(LocalElementRect(screen, window.Rect, rect), window.WindowID);
            }
        }
        catch (TimeoutException)
        {
            if (generation == snapGeneration)
                elementCache[key] = null;
            // UIA cannot cancel a provider call. Keep a single worker in flight
            // and keep the window highlight usable while that provider is stalled.
            await worker;
        }
        finally
        {
            elementWorker = null;
            if (pendingElementPoint is { } point)
                QuerySnapTarget(point);
        }
    }

    private static Rect LocalElementRect(ScreenInfo screen, Rect window, Rect? element)
    {
        if (element == null)
            return window;
        var rect = Rect.Intersect(screen.GlobalPixelToLocal(element.Value), window);
        return HasArea(rect) ? rect : window;
    }

    public static Rect? ElementSnapResult(Point pixel, IntPtr windowID, int ownerPID)
    {
        try
        {
            var direct = AutomationElement.FromPoint(pixel);
            if (direct != null && direct.Current.ProcessId == ownerPID)
            {
                var directBounds = direct.Current.BoundingRectangle;
                if (HasArea(directBounds) && directBounds.Contains(pixel))
                    return directBounds;
            }

            var element = AutomationElement.FromHandle(windowID);
            if (element == null)
                return null;
            var walker = TreeWalker.ControlViewWalker;
            Rect? best = null;
            int queried = 0;
            for (int depth = 0; depth < 30 && queried < 1024; depth++)
            {
                AutomationElement? containing = null;
                for (var child = walker.GetFirstChild(element); child != null && queried < 1024; child = walker.GetNextSibling(child))
                {
                    queried++;
                    var info = child.Current;
                    var rect = info.BoundingRectangle;
                    if (!info.IsOffscreen && HasArea(rect) && rect.Contains(pixel)
                        && (containing == null || rect.Width * rect.Height < best!.Value.Width * best.Value.Height))
                    {
                        best = rect;
                        containing = child;
                    }
                }
                if (containing == null)
                    break;
                element = containing;
            }
            return best;
        }
        catch (Exception ex) when (ex is ElementNotAvailableException or InvalidOperationException
            or System.Runtime.InteropServices.COMException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }

    private void SetSnapHighlight(Rect? rect, IntPtr? hwnd)
    {
        if (HoveredSnapRect == rect && HoveredSnapWindowID == hwnd)
            return;
        HoveredSnapRect = rect;
        HoveredSnapWindowID = hwnd;
        DrawChrome();
    }

    private void ClearWindowSnap()
    {
        if (SnappedWindowID != null)
            snapGeneration++;
        SelectionIsWindowSnap = false;
        SnappedWindowID = null;
        SnappedWindowImage = null;
    }

    private void ResetSnapTargets()
    {
        snapGeneration++;
        pendingElementPoint = null;
        elementCache.Clear();
        snapWindows = [];
        HoveredSnapRect = null;
        HoveredSnapWindowID = null;
        ClearWindowSnap();
    }

    private async void CaptureSnappedWindow()
    {
        if (SnappedWindowID is not { } window || CaptureScreen is not { } screen)
            return;
        int generation = snapGeneration;
        try
        {
            var bitmap = await Task.Run(() => ScreenGrabber.CaptureWindow(window));
            if (generation == snapGeneration && SnappedWindowID == window && bitmap != null)
            {
                SnappedWindowImage = Math.Abs(BitmapUtil.ScaleOf(bitmap) - screen.Scale) > 0.001
                    ? BitmapUtil.WithDpi(bitmap, 96 * screen.Scale) : bitmap;
                DrawBeautifyPreview();
            }
        }
        catch (Exception ex)
        {
            Log.Warn($"Window capture unavailable: {ex.Message}");
        }
    }

    private async void ScheduleBoundarySnapIndexBuild(bool force = false)
    {
        int generation = ++boundaryGeneration;
        boundarySnapIndex = null;
        boundarySnapGuideX = boundarySnapGuideY = null;
        boundarySnapDrawRect = CaptureDrawRect;
        if (warmingCaptureRendering || (!BoundarySnapEnabled && !force) || IsEditorMode ||
            ScreenshotImage is not { } image || !HasArea(boundarySnapDrawRect))
            return;

        var drawRect = boundarySnapDrawRect;
        try
        {
            var result = await Task.Run(() => BoundarySnapIndex.Build(image, drawRect));
            if (generation != boundaryGeneration)
                return;
            boundarySnapIndex = result;
            if (pendingAutoAdjustSelection)
            {
                pendingAutoAdjustSelection = false;
                if (result != null)
                    AutoAdjustSelection();
                else
                    ShowOverlayError(L("Could not analyze selection edges"));
            }
        }
        catch (Exception ex)
        {
            Log.Warn($"Boundary snap index unavailable: {ex.Message}");
            if (generation == boundaryGeneration && pendingAutoAdjustSelection)
            {
                pendingAutoAdjustSelection = false;
                ShowOverlayError(L("Could not analyze selection edges"));
            }
        }
    }

    private bool CanBoundarySnap(ModifierKeys modifiers) =>
        BoundarySnapEnabled && !modifiers.HasFlag(ModifierKeys.Alt) && boundarySnapIndex != null;

    private double? NearestVertical(double x, double y1, double y2, double radius = BoundarySnapRadiusPoints) =>
        boundarySnapIndex?.NearestVertical(x, Math.Min(y1, y2), Math.Max(y1, y2), radius)?.ViewPosition;

    private double? NearestHorizontal(double y, double x1, double x2, double radius = BoundarySnapRadiusPoints) =>
        boundarySnapIndex?.NearestHorizontal(y, Math.Min(x1, x2), Math.Max(x1, x2), radius)?.ViewPosition;

    private Point SnapMovingPoint(Point point, Point anchor)
    {
        boundarySnapGuideX = NearestVertical(point.X, point.Y, anchor.Y);
        boundarySnapGuideY = NearestHorizontal(point.Y, point.X, anchor.X);
        return new Point(boundarySnapGuideX ?? point.X, boundarySnapGuideY ?? point.Y);
    }

    public Rect BoundarySnappedMovedRect(Rect rect, ModifierKeys modifiers = ModifierKeys.None)
    {
        boundarySnapGuideX = boundarySnapGuideY = null;
        if (!CanBoundarySnap(modifiers))
            return rect;

        var x = NearestVertical(rect.Left, rect.Top, rect.Bottom);
        var otherX = NearestVertical(rect.Right, rect.Top, rect.Bottom);
        var y = NearestHorizontal(rect.Top, rect.Left, rect.Right);
        var otherY = NearestHorizontal(rect.Bottom, rect.Left, rect.Right);
        double dx = x - rect.Left ?? double.PositiveInfinity;
        double dy = y - rect.Top ?? double.PositiveInfinity;
        if (Math.Abs(otherX - rect.Right ?? double.PositiveInfinity) < Math.Abs(dx))
        {
            dx = otherX!.Value - rect.Right;
            x = otherX;
        }
        if (Math.Abs(otherY - rect.Bottom ?? double.PositiveInfinity) < Math.Abs(dy))
        {
            dy = otherY!.Value - rect.Bottom;
            y = otherY;
        }
        boundarySnapGuideX = x;
        boundarySnapGuideY = y;
        rect.Offset(double.IsFinite(dx) ? dx : 0, double.IsFinite(dy) ? dy : 0);
        return rect;
    }

    public void AutoAdjustSelection()
    {
        if (State != SelectionState.Selected || IsEditorMode || SelectionRect.Width < 4 || SelectionRect.Height < 4)
            return;
        if (boundarySnapIndex == null)
        {
            if (ScreenshotImage == null)
            {
                ShowOverlayError(L("Could not analyze selection edges"));
            }
            else if (!pendingAutoAdjustSelection)
            {
                pendingAutoAdjustSelection = true;
                ScheduleBoundarySnapIndexBuild(force: true);
                ShowOverlayError(L("Detecting nearby edges…"), isError: false);
            }
            return;
        }

        var original = SelectionRect;
        double xr = Math.Clamp(original.Width * .30, 48, 160), yr = Math.Clamp(original.Height * .30, 48, 160);
        double xi = original.Width * .15, yi = original.Height * .15;
        var l = NearestVertical(original.Left, original.Top + yi, original.Bottom - yi, xr);
        var r = NearestVertical(original.Right, original.Top + yi, original.Bottom - yi, xr);
        var t = NearestHorizontal(original.Top, original.Left + xi, original.Right - xi, yr);
        var b = NearestHorizontal(original.Bottom, original.Left + xi, original.Right - xi, yr);
        double left = l ?? original.Left, right = r ?? original.Right, top = t ?? original.Top, bottom = b ?? original.Bottom;
        if (right - left < 4)
            (left, right) = (original.Left, original.Right);
        if (bottom - top < 4)
            (top, bottom) = (original.Top, original.Bottom);
        if (Math.Abs(left - original.Left) <= .25 && Math.Abs(right - original.Right) <= .25
            && Math.Abs(top - original.Top) <= .25 && Math.Abs(bottom - original.Bottom) <= .25)
        {
            ShowOverlayError(l != null || r != null || t != null || b != null
                ? L("Selection is already aligned") : L("No nearby edges found"), isError: false);
            return;
        }

        LockedAspect = null;
        ClearWindowSnap();
        ChangeSelection(new Rect(new Point(left, top), new Point(right, bottom)));
        ShowOverlayError(L("Selection adjusted"), isError: false);
    }
}
