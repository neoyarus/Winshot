namespace Winshot;

public partial class OverlayView
{
    public void FlipImageHorizontally() => FlipImage(horizontal: true);
    public void FlipImageVertically() => FlipImage(horizontal: false);

    private void FlipImage(bool horizontal)
    {
        if (ScreenshotImage is not { } image)
            return;
        CommitTextFieldIfNeeded();
        var oldWindow = SnappedWindowImage;
        PushUndo(new UndoEntry.ImageTransform(image, oldWindow, TakeSnapshots(Annotations)));
        var drawRect = CaptureDrawRect;
        foreach (var annotation in Annotations)
        {
            annotation.StartPoint = Flip(annotation.StartPoint);
            annotation.EndPoint = Flip(annotation.EndPoint);
            if (annotation.Points is { } points)
                annotation.Points = points.Select(Flip).ToList();
            if (annotation.AnchorPoints is { } anchors)
                annotation.AnchorPoints = anchors.Select(Flip).ToList();
            if (annotation.ControlPoint is { } control)
                annotation.ControlPoint = Flip(control);
            if (annotation.LoupeSourceRect is { } source)
                annotation.LoupeSourceRect = new Rect(Flip(source.TopLeft), Flip(source.BottomRight));
            if (HasArea(annotation.TextDrawRect))
                annotation.TextDrawRect = new Rect(Flip(annotation.TextDrawRect.TopLeft), Flip(annotation.TextDrawRect.BottomRight));
            annotation.Rotation = -annotation.Rotation;
        }

        ApplyTransformedImage(FlipBitmap(image, horizontal));
        SnappedWindowImage = oldWindow == null ? null : FlipBitmap(oldWindow, horizontal);
        RebindEffectSourcesToCanvas();
        RefreshAnnotations(rebuildToolbar: true);

        Point Flip(Point point) => horizontal ? new Point(drawRect.Left + drawRect.Right - point.X, point.Y)
            : new Point(point.X, drawRect.Top + drawRect.Bottom - point.Y);
    }

    private static BitmapSource FlipBitmap(BitmapSource image, bool horizontal)
    {
        var bitmap = new TransformedBitmap(image, new ScaleTransform(horizontal ? -1 : 1, horizontal ? 1 : -1));
        return BitmapUtil.Materialize(bitmap);
    }

    public static BitmapSource? InvertedCopy(BitmapSource image)
    {
        var pixels = BitmapUtil.GetBgraPixels(image, out _);
        for (int i = 0; i < pixels.Length; i += 4)
        {
            pixels[i] = (byte)(255 - pixels[i]);
            pixels[i + 1] = (byte)(255 - pixels[i + 1]);
            pixels[i + 2] = (byte)(255 - pixels[i + 2]);
        }

        return BitmapUtil.FromBgraPixels(pixels, image.PixelWidth, image.PixelHeight, image.DpiX);
    }

    private void InvertImageColors()
    {
        if (ScreenshotImage is not { } image || InvertedCopy(image) is not { } inverted)
            return;

        var oldWindow = SnappedWindowImage;
        PushUndo(new UndoEntry.ImageTransform(image, oldWindow, []));
        ApplyTransformedImage(inverted);
        SnappedWindowImage = oldWindow == null ? null : InvertedCopy(oldWindow);
        RebindEffectSourcesToCanvas();
        RefreshAnnotations(rebuildToolbar: false);
    }

    public void AddCaptureImage(BitmapSource newImage)
    {
        if (ScreenshotImage == null || !HasArea(CaptureDrawRect))
        {
            ApplyTransformedImage(newImage);
            return;
        }
        var pointSize = BitmapUtil.PointSize(newImage);
        var center = Center(CaptureDrawRect);
        var half = new Vector(pointSize.Width / 2, pointSize.Height / 2);
        var stamp = new Annotation(AnnotationTool.Stamp, center - half, center + half, Colors.White, 0)
        {
            StampImage = newImage,
            IsCaptureStamp = true
        };
        CommitAnnotation(stamp);
        CurrentTool = AnnotationTool.Select;
        SelectAnnotations([stamp]);
        ExpandCanvasToFitAnnotations();
    }

    public void ExpandCanvasToFitAnnotations()
    {
        if (!IsEditorMode || ScreenshotImage is not { } image || !HasArea(CaptureDrawRect))
            return;
        var original = CaptureDrawRect;
        var expanded = original;
        foreach (var annotation in Annotations)
        {
            if (annotation.IsMovable)
                expanded.Union(annotation.BoundingRect);
        }
        if (expanded == original)
            return;
        double scale = CaptureRenderScale;
        var region = new Rect(new Point(Math.Floor(expanded.Left * scale) / scale, Math.Floor(expanded.Top * scale) / scale),
            new Point(Math.Ceiling(expanded.Right * scale) / scale, Math.Ceiling(expanded.Bottom * scale) / scale));
        var snapshots = TakeSnapshots(Annotations);
        var newImage = RenderCapture(region, includeAnnotations: false);
        if (newImage == null)
            return;
        PushUndo(new UndoEntry.ImageTransform(image, SnappedWindowImage, snapshots));
        OffsetAnnotations(-region.Left, -region.Top);
        ApplyTransformedImage(newImage);
        RebindEffectSourcesToCanvas(keepBaked: true);
        RefreshAnnotations(rebuildToolbar: true);
    }

    private void CommitCrop(Rect viewRect)
    {
        if (!IsEditorMode || ScreenshotImage is not { } image)
            return;
        var rect = Rect.Intersect(ToCanvasRect(viewRect), CaptureDrawRect);
        if (!HasArea(rect))
            return;
        var snapped = PixelSnapped(rect, CaptureRenderScale);
        var cropped = RenderCapture(snapped, includeAnnotations: false);
        if (cropped == null)
            return;
        PushUndo(new UndoEntry.ImageTransform(image, SnappedWindowImage, TakeSnapshots(Annotations)));
        OffsetAnnotations(-snapped.Left, -snapped.Top);
        ApplyTransformedImage(cropped);
        RebindEffectSourcesToCanvas(keepBaked: true);
        ResetZoom();
        RefreshAnnotations(rebuildToolbar: true);
    }

    private void OffsetAnnotations(double x, double y)
    {
        foreach (var annotation in Annotations)
            annotation.Move(x, y);
    }

    private void ApplyTransformedImage(BitmapSource image)
    {
        if (IsEditorMode)
        {
            var size = BitmapUtil.PointSize(image);
            SelectionRect = new Rect(SelectionRect.Location, size);
            LayoutEditorDocument(size);
        }
        ScreenshotImage = image;
        DrawAllSelectionDependentLayers();
        RefreshEffectsPreview();
    }
}
