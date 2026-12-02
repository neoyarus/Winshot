namespace Winshot;

public sealed class PencilToolHandler : AnnotationToolHandler
{
    private const int SmoothWindowSize = 8;
    private readonly ModelFreeformConstraint constraint = new();
    private readonly List<Point> rawPoints = [];
    private readonly List<double> rawPressures = [];

    public AnnotationTool Tool => AnnotationTool.Pencil;

    public Annotation Start(Point point, AnnotationCanvas canvas)
    {
        constraint.Reset();
        rawPoints.Clear();
        rawPoints.Add(point);
        rawPressures.Clear();
        rawPressures.Add(canvas.CurrentPressure);
        return new Annotation(Tool, point, point, canvas.OpacityAppliedColor(Tool), canvas.CurrentStrokeWidth)
        {
            Points = [point],
            Pressures = canvas.PencilPressureEnabled ? [canvas.CurrentPressure] : null,
            LineStyle = canvas.CurrentLineStyle
        };
    }

    public void Update(Point point, bool shiftHeld, AnnotationCanvas canvas)
    {
        if (canvas.ActiveAnnotation is not { } annotation)
            return;
        point = constraint.Update(point, shiftHeld, annotation);
        if (canvas.PencilSmoothMode == 2)
        {
            rawPoints.Add(point);
            rawPressures.Add(canvas.CurrentPressure);
        }
        AnnotationToolHandlerExtensions.ClearGuides(canvas);
        annotation.EndPoint = point;
        annotation.Points?.Add(point);
        annotation.Pressures?.Add(canvas.CurrentPressure);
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
            if (annotation.Pressures is { Count: > 0 } pressure)
                annotation.Pressures = [pressure[0], pressure[0], pressure[0]];
        }
        else if (canvas.PencilSmoothMode == 2 && rawPoints.Count > 1)
        {
            int padding = SmoothWindowSize - 1;
            rawPoints.AddRange(Enumerable.Repeat(rawPoints[^1], padding));
            annotation.Points = ChaikinSmooth(MovingAverageSmooth(rawPoints, SmoothWindowSize), 2);
            if (annotation.Pressures is not null)
            {
                rawPressures.AddRange(Enumerable.Repeat(rawPressures[^1], padding));
                annotation.Pressures = InterpolateToCount(MovingAverageSmoothValues(rawPressures, SmoothWindowSize / 2),
                    annotation.Points.Count);
            }
        }
        else if (canvas.PencilSmoothMode >= 1)
        {
            annotation.Points = ChaikinSmooth(points, 2);
            if (annotation.Pressures is { } pressures)
                annotation.Pressures = InterpolateToCount(pressures, annotation.Points.Count);
        }

        canvas.DrawingCursorPoint = annotation.Points![^1];
        AnnotationToolHandlerExtensions.Commit(annotation, canvas);
        constraint.Reset();
        rawPoints.Clear();
        rawPressures.Clear();
    }

    public static List<Point> MovingAverageSmooth(IReadOnlyList<Point> points, int windowSize)
    {
        if (points.Count <= 2 || windowSize <= 1)
            return points.ToList();
        var result = new List<Point>(points.Count);
        Vector sum = default;
        for (int i = 0; i < points.Count; i++)
        {
            sum += (Vector)points[i];
            if (i >= windowSize)
                sum -= (Vector)points[i - windowSize];
            result.Add((Point)(sum / Math.Min(i + 1, windowSize)));
        }
        return result;
    }

    public static List<double> MovingAverageSmoothValues(IReadOnlyList<double> values, int windowSize)
    {
        if (values.Count <= 2 || windowSize <= 1)
            return values.ToList();
        var result = new List<double>(values.Count);
        double sum = 0;
        for (int i = 0; i < values.Count; i++)
        {
            sum += values[i];
            if (i >= windowSize)
                sum -= values[i - windowSize];
            result.Add(sum / Math.Min(i + 1, windowSize));
        }
        return result;
    }

    public static List<Point> ChaikinSmooth(IReadOnlyList<Point> points, int iterations)
    {
        if (points.Count <= 2)
            return points.ToList();
        for (int i = 0; i < iterations; i++)
        {
            var next = new List<Point>(points.Count * 2) { points[0] };
            for (int j = 1; j < points.Count; j++)
            {
                var start = points[j - 1];
                var delta = points[j] - start;
                next.Add(start + delta * .25);
                next.Add(start + delta * .75);
            }
            next.Add(points[^1]);
            points = next;
        }
        return points as List<Point> ?? points.ToList();
    }

    public static List<double> InterpolateToCount(IReadOnlyList<double> values, int targetCount)
    {
        if (values.Count < 2 || targetCount < 2 || targetCount == values.Count)
            return values.ToList();
        var result = new List<double>(targetCount) { values[0] };
        for (int i = 1; i < targetCount - 1; i++)
        {
            double index = (double)i * (values.Count - 1) / (targetCount - 1);
            int lower = (int)index;
            double fraction = index - lower;
            result.Add(values[lower] * (1 - fraction) + values[lower + 1] * fraction);
        }
        result.Add(values[^1]);
        return result;
    }
}
