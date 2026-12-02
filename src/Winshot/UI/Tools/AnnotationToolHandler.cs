namespace Winshot;

public interface AnnotationCanvas
{
    Color CurrentColor { get; }
    double CurrentStrokeWidth { get; }
    double CurrentMarkerSize { get; }
    LineStyle CurrentLineStyle { get; }
    ArrowStyle CurrentArrowStyle { get; }
    bool ArrowReversed { get; }
    RectFillStyle CurrentRectFillStyle { get; }
    double CurrentRectCornerRadius { get; }
    bool CurrentMeasureInPoints { get; }
    bool CurrentMeasureClampToSelection { get; }
    MeasureCalibration? MeasureCalibration { get; }
    void MeasureLineCommitted(Annotation annotation);
    double CurrentLoupeSize { get; }
    double CurrentLoupeMagnification { get; }
    Color CurrentLoupeOutlineColor { get; }
    bool CurrentLoupeOutlineEnabled { get; }
    int PencilSmoothMode { get; }
    bool PencilPressureEnabled { get; }
    double CurrentPressure { get; }
    bool SmartMarkerEnabled { get; }
    double CurrentNumberSize { get; }
    int NumberCounter { get; set; }
    int NumberStartAt { get; }
    NumberFormat CurrentNumberFormat { get; }
    int NextNumberValue { get; }
    BitmapSource? CurrentStampImage { get; set; }
    string? CurrentStampEmoji { get; set; }
    double CurrentStampSize { get; }
    Color OpacityAppliedColor(AnnotationTool tool);
    List<Annotation> Annotations { get; set; }
    List<UndoEntry> UndoStack { get; set; }
    List<UndoEntry> RedoStack { get; set; }
    Annotation? ActiveAnnotation { get; set; }
    Rect SelectionRect { get; }
    Rect CaptureDrawRect { get; }
    BitmapSource? ScreenshotImage { get; }
    BitmapSource? CompositedImage();
    void SetNeedsDisplay();
    double? SnapGuideX { get; set; }
    double? SnapGuideY { get; set; }
    Point SnapPoint(Point point, Annotation? excluding);
    Point DrawingCursorPoint { get; set; }
    BitmapSource? AnnotationLayerCache { get; }
    void AppendToAnnotationCache(Annotation annotation, BitmapSource previousCache);
}

public interface AnnotationToolHandler
{
    AnnotationTool Tool { get; }
    Annotation? Start(Point point, AnnotationCanvas canvas);
    void Update(Point point, bool shiftHeld, AnnotationCanvas canvas);
    void Finish(AnnotationCanvas canvas);
    Cursor? Cursor => null;
    Cursor? CursorForCanvas(AnnotationCanvas canvas) => Cursor;

    void CommitAnnotation(Annotation annotation, AnnotationCanvas canvas) =>
        AnnotationToolHandlerExtensions.Commit(annotation, canvas);
}

public static class AnnotationToolHandlerExtensions
{
    public static Point Snap45(Point point, Point from)
    {
        var delta = point - from;
        double angle = Math.Round(Math.Atan2(delta.Y, delta.X) / (Math.PI / 4), MidpointRounding.AwayFromZero) * (Math.PI / 4);
        return from + new Vector(Math.Cos(angle), Math.Sin(angle)) * delta.Length;
    }

    public static Point SnapSquare(Point point, Point from)
    {
        var delta = point - from;
        double side = Math.Max(Math.Abs(delta.X), Math.Abs(delta.Y));
        return from + new Vector(delta.X >= 0 ? side : -side, delta.Y >= 0 ? side : -side);
    }

    internal static void Commit(Annotation annotation, AnnotationCanvas canvas, bool appendToCache = true,
        bool resetActive = true)
    {
        annotation.BakePixelate();
        var cache = appendToCache ? canvas.AnnotationLayerCache : null;
        canvas.UndoStack.Add(new UndoEntry.Added(annotation));
        canvas.RedoStack.Clear();
        canvas.Annotations = [.. canvas.Annotations, annotation];
        if (resetActive)
        {
            canvas.ActiveAnnotation = null;
            ClearGuides(canvas);
        }
        if (cache is not null)
            canvas.AppendToAnnotationCache(annotation, cache);
        canvas.SetNeedsDisplay();
    }

    internal static void ClearGuides(AnnotationCanvas canvas)
    {
        canvas.SnapGuideX = null;
        canvas.SnapGuideY = null;
    }

    internal static bool HasDrag(Annotation annotation)
    {
        var delta = annotation.EndPoint - annotation.StartPoint;
        return Math.Abs(delta.X) > 2 || Math.Abs(delta.Y) > 2;
    }

    internal static void CancelDrag(AnnotationCanvas canvas)
    {
        canvas.ActiveAnnotation = null;
        ClearGuides(canvas);
        canvas.SetNeedsDisplay();
    }
}

public abstract class ModelDragToolHandler : AnnotationToolHandler
{
    public abstract AnnotationTool Tool { get; }
    public virtual Cursor? Cursor => null;
    protected virtual bool SnapToSquare => false;

    public virtual Annotation Start(Point point, AnnotationCanvas canvas) =>
        new(Tool, point, point, canvas.OpacityAppliedColor(Tool), canvas.CurrentStrokeWidth);

    public virtual void Update(Point point, bool shiftHeld, AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        if (shiftHeld)
        {
            point = SnapToSquare ? AnnotationToolHandlerExtensions.SnapSquare(point, annotation.StartPoint)
                : AnnotationToolHandlerExtensions.Snap45(point, annotation.StartPoint);
            AnnotationToolHandlerExtensions.ClearGuides(canvas);
        }
        else
            point = canvas.SnapPoint(point, annotation);
        annotation.EndPoint = point;
    }

    public virtual void Finish(AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        if (AnnotationToolHandlerExtensions.HasDrag(annotation))
            Commit(annotation, canvas);
        else
            AnnotationToolHandlerExtensions.CancelDrag(canvas);
    }

    protected virtual void Commit(Annotation annotation, AnnotationCanvas canvas) =>
        AnnotationToolHandlerExtensions.Commit(annotation, canvas);
}

internal sealed class ModelFreeformConstraint
{
    private Point? anchor;
    private bool? horizontal;

    public Point Update(Point point, bool shiftHeld, Annotation annotation)
    {
        if (!shiftHeld)
        {
            Reset();
            return point;
        }

        anchor ??= annotation.Points is { Count: > 0 } points ? points[^1] : annotation.StartPoint;
        var delta = point - anchor.Value;
        if (horizontal is null && delta.Length > 5)
            horizontal = Math.Abs(delta.X) >= Math.Abs(delta.Y);

        return horizontal switch
        {
            true => new Point(point.X, anchor.Value.Y),
            false => new Point(anchor.Value.X, point.Y),
            null => anchor.Value
        };
    }

    public void Reset()
    {
        anchor = null;
        horizontal = null;
    }
}
