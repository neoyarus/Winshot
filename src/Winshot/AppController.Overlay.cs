namespace Winshot;

public sealed partial class AppController : OverlayWindowControllerDelegate
{
    private OverlayWindowController? _selectionOwner;
    private Rect _selectionGlobalRect = Rect.Empty;

    public void OverlayDidRequestRestoreLastSelection(OverlayWindowController controller) => RestoreLastSelection();

    public void OverlayDidCancel(OverlayWindowController controller)
    {
        if (_scrollCaptureController is not null) OverlayDidRequestCancelScrollCapture(controller);
        else DismissOverlays();
    }

    public void OverlayDidConfirm(OverlayWindowController controller, BitmapSource? capturedImage, CaptureAnnotationData? annotationData)
    {
        if (capturedImage is not null) RememberSelection(controller);
        DismissOverlays();
        if (capturedImage is null) return;

        var id = AddToHistory(capturedImage, annotationData);
        MainThread.Async(() => ShowFloatingThumbnail(capturedImage, annotationData, id));
        if (Defaults.Bool("quickCaptureOpenEditor"))
            OpenCaptureInEditor(capturedImage, annotationData, id, disableBeautify: true);
    }

    public void OverlayDidRequestPin(OverlayWindowController controller, BitmapSource image,
        CaptureAnnotationData? annotationData, PinSource? source)
    {
        RememberSelection(controller);
        AddToHistory(image, annotationData);
        DismissOverlays(refocusPreviousApp: false);
        ShowPin(image, source);
        ReturnFocus(forcePreviousApp: true);
    }

    public void OverlayDidRequestOCR(OverlayWindowController controller, OCRScanResult result, BitmapSource? image)
    {
        RememberSelection(controller);
        int action = Defaults.Integer("ocrAction");
        DismissOverlays(refocusPreviousApp: action is not (0 or 1));
        DeliverOCR(result, image, action);
    }

    public void OverlayDidRequestUpload(OverlayWindowController controller, BitmapSource image, CaptureAnnotationData? annotationData)
    {
#if !OFFLINE
        RememberSelection(controller);
        AddToHistory(image, annotationData);
        DismissOverlays(refocusPreviousApp: false);
        UploadImage(image);
        ReturnFocus(forcePreviousApp: true);
#endif
    }

    // UI Automation and Windows input hooks do not require these macOS permissions.
    public void OverlayDidRequestAccessibilityPermission(OverlayWindowController controller) { }
    public void OverlayDidRequestInputMonitoringPermission(OverlayWindowController controller) { }

    public void OverlayDidBeginSelection(OverlayWindowController controller)
    {
        _selectionOwner = controller;
        _selectionGlobalRect = Rect.Empty;
        foreach (var other in _overlayControllers)
        {
            if (ReferenceEquals(other, controller)) continue;
            other.ClearSelection();
            other.SetRemoteSelection(Rect.Empty);
            other.ClearAutoTranslateOverlayMode();
        }
    }

    public void OverlayDidChangeSelection(OverlayWindowController controller, Rect globalRect)
    {
        _selectionOwner = controller;
        _selectionGlobalRect = globalRect;
        foreach (var other in _overlayControllers)
            if (!ReferenceEquals(other, controller)) ApplyRemoteSelection(other, globalRect);
    }

    private static void ApplyRemoteSelection(OverlayWindowController controller, Rect globalRect)
    {
        if (globalRect.IsEmpty)
        {
            controller.SetRemoteSelection(Rect.Empty);
            return;
        }
        var local = controller.Screen.GlobalPixelToLocal(globalRect);
        controller.SetRemoteSelection(Rect.Intersect(controller.Screen.LocalBounds, local), local);
    }

    public void OverlayDidRemoteResizeSelection(OverlayWindowController controller, Rect globalRect)
    {
        if (_selectionOwner is not { } primary || ReferenceEquals(primary, controller) || globalRect.IsEmpty) return;
        primary.ApplySelection(primary.Screen.GlobalPixelToLocal(globalRect));
        _selectionGlobalRect = globalRect;
        foreach (var other in _overlayControllers)
            if (!ReferenceEquals(other, controller) && !ReferenceEquals(other, primary)) ApplyRemoteSelection(other, globalRect);
    }

    public void OverlayDidFinishRemoteResize(OverlayWindowController controller, Rect globalRect)
    {
        if (_selectionOwner is not { } primary || ReferenceEquals(primary, controller) || globalRect.IsEmpty) return;
        primary.ApplySelection(primary.Screen.GlobalPixelToLocal(globalRect));
        primary.MakeKey();
        OverlayDidChangeSelection(primary, primary.Screen.LocalToGlobalPixel(primary.SelectionRect));
    }

    public BitmapSource? OverlayCrossScreenImage(OverlayWindowController controller)
    {
        var raw = OverlayCrossScreenRawImage(controller);
        return raw is null ? null : controller.OverlayView.CompositeSnappedWindow(raw);
    }

    public BitmapSource? OverlayCrossScreenRawImage(OverlayWindowController controller)
    {
        var selection = controller.OverlayView.PixelSnappedSelectionRect;
        if (!IsUsableSelection(selection)) return null;
        var sources = _overlayControllers
            .Where(other => ReferenceEquals(other, controller) || IsUsableSelection(other.RemoteSelectionRect))
            .Where(other => other.ScreenshotImage is not null)
            .Select(other => (PixelBounds(other.Screen), other.ScreenshotImage!))
            .ToList();

        return sources.Count > 1
            ? StitchCrossScreenCapture(controller.Screen.LocalToGlobalPixel(selection), controller.Screen.Scale, sources)
            : null;
    }

    internal static BitmapSource StitchCrossScreenCapture(Rect selection, double scale,
        IReadOnlyList<(Rect Bounds, BitmapSource Image)> sources)
    {
        var pixels = selection.Integral();
        return BitmapUtil.Render(new Size(pixels.Width / scale, pixels.Height / scale), scale, context =>
        {
            foreach (var (bounds, image) in sources)
            {
                var overlap = Rect.Intersect(pixels, bounds);
                if (overlap.IsEmpty || overlap.Width == 0 || overlap.Height == 0) continue;
                var crop = new CroppedBitmap(image, new Int32Rect(
                    (int)(overlap.Left - bounds.Left), (int)(overlap.Top - bounds.Top),
                    (int)overlap.Width, (int)overlap.Height));
                context.DrawImage(crop, new Rect((overlap.Left - pixels.Left) / scale, (overlap.Top - pixels.Top) / scale,
                    overlap.Width / scale, overlap.Height / scale));
            }
        });
    }

    private static Rect PixelBounds(ScreenInfo screen)
    {
        var pixels = screen.PixelBounds;
        return new Rect(pixels.X, pixels.Y, pixels.Width, pixels.Height);
    }

    public void OverlayDidChangeSnapMode(OverlayWindowController controller)
    {
        foreach (var other in _overlayControllers)
            if (!ReferenceEquals(other, controller)) other.RefreshSnapMode();
    }

    private void RememberSelection(OverlayWindowController controller)
    {
        if (IsUsableSelection(controller.SelectionRect))
            SaveLastSelection(controller.Screen.LocalToGlobalPixel(controller.SelectionRect), controller.Screen);
    }

    private static string? AddToHistory(BitmapSource image, CaptureAnnotationData? data) =>
        ScreenshotHistory.Shared.Add(image, data?.RawImage, data?.Annotations, data?.EditState);
}
