namespace Winshot;

public sealed class MeasureToolHandler : ModelDragToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Measure;

    public override Annotation Start(Point point, AnnotationCanvas canvas)
    {
        if (canvas.CurrentMeasureClampToSelection)
            point = point.ClampedToRect(canvas.SelectionRect);
        var annotation = base.Start(point, canvas);
        annotation.MeasureInPoints = canvas.CurrentMeasureInPoints;
        annotation.MeasureCalibration = canvas.MeasureCalibration;
        return annotation;
    }

    public override void Update(Point point, bool shiftHeld, AnnotationCanvas canvas)
    {
        base.Update(point, shiftHeld, canvas);
        if (canvas.CurrentMeasureClampToSelection && canvas.ActiveAnnotation is { } annotation)
        {
            var end = annotation.EndPoint;
            annotation.EndPoint = shiftHeld ? end.ClampedAlongRay(annotation.StartPoint, canvas.SelectionRect)
                : end.ClampedToRect(canvas.SelectionRect);
        }
    }

    protected override void Commit(Annotation annotation, AnnotationCanvas canvas)
    {
        base.Commit(annotation, canvas);
        canvas.MeasureLineCommitted(annotation);
    }
}

public static class MeasurePointExtensions
{
    extension(Point point)
    {
        public Point ClampedToRect(Rect rect) => rect.IsEmpty ? point
            : new Point(Math.Clamp(point.X, rect.Left, rect.Right), Math.Clamp(point.Y, rect.Top, rect.Bottom));

        public Point ClampedAlongRay(Point from, Rect rect)
        {
            if (rect.IsEmpty)
                return point;

            var delta = point - from;
            double t = 1;
            if (delta.X != 0)
                t = Math.Min(t, ((delta.X > 0 ? rect.Right : rect.Left) - from.X) / delta.X);
            if (delta.Y != 0)
                t = Math.Min(t, ((delta.Y > 0 ? rect.Bottom : rect.Top) - from.Y) / delta.Y);
            return from + delta * Math.Max(0, t);
        }
    }
}
