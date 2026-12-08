using Microsoft.Win32.SafeHandles;
using System.Runtime.InteropServices;
using System.Runtime.CompilerServices;
using System.Windows.Interop;

namespace Winshot;

public sealed class MarkerToolHandler : AnnotationToolHandler
{
    private readonly ModelFreeformConstraint constraint = new();
    private readonly ConditionalWeakTable<BitmapSource, Dictionary<(Rect, Rect), Task<IReadOnlyList<Rect>>>> ocrCache = new();
    private static readonly Lazy<Cursor> SmartCursor = new(CreateSmartCursor);

    public AnnotationTool Tool => AnnotationTool.Marker;

    public Cursor? CursorForCanvas(AnnotationCanvas canvas) => canvas.SmartMarkerEnabled ? SmartCursor.Value : null;

    public Annotation Start(Point point, AnnotationCanvas canvas)
    {
        constraint.Reset();
        double width = canvas.SmartMarkerEnabled && TextLineHeight(point, canvas) is { } lineHeight
            ? (lineHeight + 4) / 6 : canvas.CurrentMarkerSize;
        return new Annotation(Tool, point, point, canvas.OpacityAppliedColor(Tool), width) { Points = [point] };
    }

    public void Update(Point point, bool shiftHeld, AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        point = canvas.SmartMarkerEnabled ? new Point(point.X, annotation.StartPoint.Y)
            : constraint.Update(point, shiftHeld, annotation);
        AnnotationToolHandlerExtensions.ClearGuides(canvas);
        annotation.EndPoint = point;
        annotation.Points?.Add(point);
    }

    public void Finish(AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        if (annotation.Points is not { Count: > 0 } points)
        {
            AnnotationToolHandlerExtensions.CancelDrag(canvas);
            return;
        }

        if (points.Count < 3)
        {
            var dot = points[0] + new Vector(.5, 0);
            annotation.Points = [points[0], dot, dot];
        }
        constraint.Reset();

        if (!canvas.SmartMarkerEnabled || canvas.ScreenshotImage is not { } screenshot ||
            !SavedCaptureValidation.CanRenderText(canvas.SelectionRect.Size))
        {
            Commit(canvas, annotation, resetActive: true);
            return;
        }

        var selection = canvas.SelectionRect;
        var observations = GetObservations(screenshot, selection, canvas.CaptureDrawRect);
        if (observations.IsCompletedSuccessfully)
        {
            SnapToTextLines(annotation, observations.Result, selection);
            Commit(canvas, annotation, resetActive: true);
            return;
        }

        // The stroke snaps once text recognition finishes; the cursor preview moves to its end now, not then.
        canvas.DrawingCursorPoint = annotation.Points![^1];
        AnnotationToolHandlerExtensions.CancelDrag(canvas);
        var weakCanvas = new WeakReference<AnnotationCanvas>(canvas);
        var dispatcher = Dispatcher.CurrentDispatcher;
        _ = CompleteSmartStroke(observations, dispatcher, weakCanvas, screenshot, selection, annotation);
    }

    private static async Task CompleteSmartStroke(Task<IReadOnlyList<Rect>> observations, Dispatcher dispatcher,
        WeakReference<AnnotationCanvas> weakCanvas, BitmapSource screenshot, Rect selection, Annotation annotation)
    {
        var result = await observations.ConfigureAwait(false);
        if (dispatcher.HasShutdownStarted)
            return;
        await dispatcher.InvokeAsync(() =>
        {
            if (!weakCanvas.TryGetTarget(out var canvas) || !ReferenceEquals(screenshot, canvas.ScreenshotImage) ||
                canvas.SelectionRect != selection)
                return;
            SnapToTextLines(annotation, result, selection);
            Commit(canvas, annotation, resetActive: false);
        });
    }

    public void EnsureOCRCache(AnnotationCanvas canvas)
    {
        if (canvas.ScreenshotImage is { } screenshot && SavedCaptureValidation.CanRenderText(canvas.SelectionRect.Size))
            _ = GetObservations(screenshot, canvas.SelectionRect, canvas.CaptureDrawRect);
    }

    private Task<IReadOnlyList<Rect>> GetObservations(BitmapSource screenshot, Rect selection, Rect capture)
    {
        var results = ocrCache.GetOrCreateValue(screenshot);
        var key = (selection, capture);
        if (results.TryGetValue(key, out var existing))
            return existing;
        if (results.Count >= 4)
            results.Clear();

        var region = BitmapUtil.Render(selection.Size, BitmapUtil.ScaleOf(screenshot), dc =>
            dc.DrawImage(screenshot, capture.OffsetBy(-selection.X, -selection.Y)));
        var response = new TaskCompletionSource<IReadOnlyList<Rect>>(TaskCreationOptions.RunContinuationsAsynchronously);
        results.Add(key, response.Task);
        _ = Task.Run(() =>
        {
            try
            {
                VisionOCR.PerformTextRecognition(region, (lines, _) =>
                {
                    // OCR line rectangles are in pixels of the submitted crop.
                    var normalized = lines.Select(line => line.BoundingBox).Where(box => !box.IsZeroSize)
                        .Select(box => new Rect(box.X / region.PixelWidth, box.Y / region.PixelHeight,
                            box.Width / region.PixelWidth, box.Height / region.PixelHeight)).ToList();
                    response.TrySetResult(normalized);
                });
            }
            catch (Exception e)
            {
                Log.Error("Smart marker text recognition failed", e);
                response.TrySetResult([]);
            }
        });
        return response.Task;
    }

    public double? TextLineHeight(Point point, AnnotationCanvas canvas)
    {
        if (canvas.ScreenshotImage is not { } screenshot || !ocrCache.TryGetValue(screenshot, out var results) ||
            !results.TryGetValue((canvas.SelectionRect, canvas.CaptureDrawRect), out var observations) ||
            !observations.IsCompletedSuccessfully)
            return null;

        double bestDistance = double.MaxValue;
        double? bestHeight = null;
        foreach (var item in observations.Result)
        {
            var line = CanvasBounds(item, canvas.SelectionRect);
            if (!line.InsetBy(-10, -line.Height * .5).Contains(point))
                continue;
            double distance = Math.Abs(point.Y - line.MidY);
            if (distance < bestDistance)
            {
                bestDistance = distance;
                bestHeight = line.Height;
            }
        }
        return bestHeight;
    }

    private static void SnapToTextLines(Annotation annotation, IReadOnlyList<Rect> observations, Rect selection)
    {
        if (annotation.Points is not { Count: > 0 } points)
            return;

        double min = points.Min(p => p.X), max = points.Max(p => p.X), strokeY = points[0].Y;
        double best = 10;
        Rect? winner = null;
        foreach (var item in observations)
        {
            var line = CanvasBounds(item, selection);
            if (strokeY < line.Top - 8 || strokeY > line.Bottom + 8)
                continue;
            double overlap = Math.Min(max, line.Right) - Math.Max(min, line.Left);
            if (overlap > best)
            {
                best = overlap;
                winner = line;
            }
        }

        if (winner is { } box)
        {
            double middle = box.Top + box.Height * .45;
            annotation.StartPoint = new Point(min, middle);
            annotation.EndPoint = new Point(max, middle);
            annotation.Points = [annotation.StartPoint, annotation.EndPoint];
            annotation.StrokeWidth = (box.Height + 4) / 6;
        }
    }

    private static Rect CanvasBounds(Rect box, Rect selection) => box.IsEmpty ? Rect.Empty : new Rect(
        selection.X + box.X * selection.Width, selection.Y + box.Y * selection.Height,
        box.Width * selection.Width, box.Height * selection.Height);

    private static void Commit(AnnotationCanvas canvas, Annotation annotation, bool resetActive)
    {
        // A stroke committed when the button is released moves the cursor preview to its end, as in macshot. One
        // committed later (after text recognition) leaves the preview where the pointer has gone since.
        if (resetActive && annotation.Points is { Count: > 0 } points)
            canvas.DrawingCursorPoint = points[^1];
        AnnotationToolHandlerExtensions.Commit(annotation, canvas, resetActive: resetActive);
    }

    private static Cursor CreateSmartCursor()
    {
        const int width = 12, height = 22;
        var image = BitmapUtil.Render(new Size(width, height), 1, dc => dc.DrawRoundedRectangle(
            Colors.Yellow.WithAlpha(.5).ToBrush(), new Pen(Colors.Yellow.WithAlpha(.9).ToBrush(), 1),
            new Rect(1, 1, width - 2, height - 2), (width - 2) / 2, (width - 2) / 2));
        IntPtr color = HBitmapFactory.CreatePremultiplied(image);
        IntPtr mask = Native.CreateBitmap(width, height, 1, 1, IntPtr.Zero);
        try
        {
            var info = new Native.ICONINFO { xHotspot = width / 2, yHotspot = height / 2, hbmColor = color, hbmMask = mask };
            var handle = Native.CreateIconIndirect(ref info);
            return handle == IntPtr.Zero ? Cursors.Cross : CursorInteropHelper.Create(new ModelCursorHandle(handle));
        }
        finally
        {
            Native.DeleteObject(color);
            Native.DeleteObject(mask);
        }
    }
}

internal sealed class ModelCursorHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    public ModelCursorHandle(IntPtr handle) : base(true) => SetHandle(handle);
    protected override bool ReleaseHandle() => ModelNative.DestroyCursor(handle);
}

internal static partial class ModelNative
{
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool DestroyCursor(IntPtr handle);
}
