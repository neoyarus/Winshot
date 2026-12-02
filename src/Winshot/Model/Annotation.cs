namespace Winshot;

public partial class Annotation(AnnotationTool tool, Point startPoint, Point endPoint, Color color, double strokeWidth)
{
    public AnnotationTool Tool { get; } = tool;
    public Point StartPoint { get; set; } = startPoint;
    public Point EndPoint { get; set; } = endPoint;
    public Color Color { get; set; } = color;
    public double StrokeWidth { get; set; } = strokeWidth;
    public string? Text { get; set; }
    public AttributedText? AttributedText { get; set; }
    public int? Number { get; set; }
    public NumberFormat NumberFormat { get; set; }
    public List<Point>? Points { get; set; }
    public List<double>? Pressures { get; set; }
    public BitmapSource? SourceImage { get; set; }
    public Rect SourceImageBounds { get; set; }
    public BitmapSource? BakedBlurNSImage { get; set; }
    public BitmapSource? OutlineGlowImage { get; set; }
    public Rect OutlineGlowRect { get; set; }
    public BitmapSource? TextImage { get; set; }
    public Rect TextDrawRect { get; set; }
    public double FontSize { get; set; } = 20;
    public bool IsBold { get; set; }
    public bool IsItalic { get; set; }
    public Guid? GroupID { get; set; }
    public bool IsUnderline { get; set; }
    public bool IsStrikethrough { get; set; }
    // In the y-down canvas positive rotation is clockwise.
    public double Rotation { get; set; }
    public double DimOpacity { get; set; } = 0.55;
    public Point? ControlPoint { get; set; }
    public List<Point>? AnchorPoints { get; set; }
    public bool IsRounded { get; set; }
    public double RectCornerRadius { get; set; }
    public LineStyle LineStyle { get; set; }
    public ArrowStyle ArrowStyle { get; set; }
    public bool ArrowReversed { get; set; }
    public RectFillStyle RectFillStyle { get; set; }
    public BitmapSource? StampImage { get; set; }
    public bool IsCaptureStamp { get; set; }
    public bool MeasureInPoints { get; set; }
    public MeasureCalibration? MeasureCalibration { get; set; }
    public CensorMode CensorMode { get; set; }
    public Color? TextBgColor { get; set; }
    public Color? TextOutlineColor { get; set; }
    public Color? TextGlyphStrokeColor { get; set; }
    public TextAlignment TextAlignment { get; set; }
    public string? FontFamilyName { get; set; }
    public Color? OutlineColor { get; set; }
    public uint RandomSeed { get; set; } = (uint)Random.Shared.NextInt64(1, (long)uint.MaxValue + 1);
    public double LoupeMagnification { get; set; } = 2;
    public Rect? LoupeSourceRect { get; set; }
    public bool LoupeOutlineEnabled { get; set; }

    public bool SupportsRotation => Tool is AnnotationTool.Rectangle or AnnotationTool.FilledRectangle
        or AnnotationTool.Ellipse or AnnotationTool.Stamp or AnnotationTool.Text or AnnotationTool.Number;
    public IReadOnlyList<Point> Waypoints => AnchorPoints is { Count: >= 2 } ? AnchorPoints : [StartPoint, EndPoint];
    public bool HasMultiAnchor => AnchorPoints is { Count: >= 3 };
    public bool IsMovable => Tool is not (AnnotationTool.Select or AnnotationTool.TranslateOverlay);

    public Annotation Clone()
    {
        var copy = (Annotation)MemberwiseClone();
        copy.Points = Points?.ToList();
        copy.Pressures = Pressures?.ToList();
        copy.AnchorPoints = AnchorPoints?.ToList();
        copy.AttributedText = AttributedText?.Clone();
        copy.SourceImage = null;
        copy.SourceImageBounds = default;
        copy.OutlineGlowImage = null;
        copy.OutlineGlowRect = default;
        return copy;
    }

    public void CopyProperties(Annotation source)
    {
        Color = source.Color;
        StrokeWidth = source.StrokeWidth;
        LineStyle = source.LineStyle;
        ArrowStyle = source.ArrowStyle;
        ArrowReversed = source.ArrowReversed;
        RectFillStyle = source.RectFillStyle;
        RectCornerRadius = source.RectCornerRadius;
        IsRounded = source.IsRounded;
        FontSize = source.FontSize;
        IsBold = source.IsBold;
        IsItalic = source.IsItalic;
        IsUnderline = source.IsUnderline;
        IsStrikethrough = source.IsStrikethrough;
        TextBgColor = source.TextBgColor;
        TextOutlineColor = source.TextOutlineColor;
        TextGlyphStrokeColor = source.TextGlyphStrokeColor;
        TextAlignment = source.TextAlignment;
        FontFamilyName = source.FontFamilyName;
        NumberFormat = source.NumberFormat;
        LoupeMagnification = source.LoupeMagnification;
        OutlineColor = source.OutlineColor;
        LoupeOutlineEnabled = source.LoupeOutlineEnabled;
        StartPoint = source.StartPoint;
        EndPoint = source.EndPoint;
        Points = source.Points?.ToList();
        Pressures = source.Pressures?.ToList();
        ControlPoint = source.ControlPoint;
        AnchorPoints = source.AnchorPoints?.ToList();
        TextDrawRect = source.TextDrawRect;
        if (Tool == AnnotationTool.Text)
        {
            AttributedText = source.AttributedText?.Clone();
            TextImage = source.TextImage;
            Text = source.Text;
        }
        Rotation = source.Rotation;
        CensorMode = source.CensorMode;
        if (Tool is AnnotationTool.Loupe or AnnotationTool.Pixelate or AnnotationTool.Blur)
        {
            BakedBlurNSImage = source.BakedBlurNSImage;
            if (Tool == AnnotationTool.Loupe)
            {
                LoupeSourceRect = source.LoupeSourceRect;
                if (BakedBlurNSImage is null)
                    BakeLoupe();
            }
            else if (BakedBlurNSImage is null)
                BakePixelate();
        }
        MeasureInPoints = source.MeasureInPoints;
        MeasureCalibration = source.MeasureCalibration;
        DimOpacity = source.DimOpacity;
        OutlineGlowImage = null;
        OutlineGlowRect = default;
    }

    public Rect BoundingRect
    {
        get
        {
            if (Tool == AnnotationTool.Number)
            {
                double radius = 8 + StrokeWidth * 3;
                Rect numberBounds = Around(StartPoint, radius);
                numberBounds.Union(Around(EndPoint, Math.Max(2, StrokeWidth)));
                return numberBounds;
            }
            var result = new Rect(StartPoint, EndPoint);
            if (AnchorPoints is not null)
                foreach (var anchor in AnchorPoints)
                    result.Union(anchor);
            if (ControlPoint is { } control)
                result.Union(control);
            return result;
        }
    }

    public void Move(double dx, double dy)
    {
        Vector delta = new(dx, dy);
        StartPoint += delta;
        EndPoint += delta;
        if (TextDrawRect != default && !TextDrawRect.IsEmpty)
            TextDrawRect = TextDrawRect.OffsetBy(dx, dy);

        ShiftPoints(Points, delta);
        ShiftPoints(AnchorPoints, delta);
        if (ControlPoint is { } control)
            ControlPoint = control + delta;

        // A rooted loupe keeps sampling the same place as the lens moves.
        if (Tool == AnnotationTool.Loupe && LoupeSourceRect is null && SourceImage is not null)
            BakedBlurNSImage = null;
        if (Tool == AnnotationTool.Pixelate && SourceImage is not null)
            BakedBlurNSImage = null;
        if (OutlineGlowImage is not null)
            OutlineGlowRect = OutlineGlowRect.OffsetBy(dx, dy);
    }

    private static void ShiftPoints(List<Point>? points, Vector delta)
    {
        if (points is null)
            return;
        for (int i = 0; i < points.Count; i++)
            points[i] += delta;
    }

    public bool HitTest(Point point, double threshold = 8)
    {
        if (Rotation != 0 && SupportsRotation)
        {
            var center = Center(BoundingRect);
            var matrix = Matrix.Identity;
            matrix.RotateAt(-Rotation * 180 / Math.PI, center.X, center.Y);
            point = matrix.Transform(point);
        }

        var bounds = BoundingRect;
        switch (Tool)
        {
            case AnnotationTool.Pencil:
            case AnnotationTool.Marker:
                double strokeRadius = (Tool == AnnotationTool.Marker ? StrokeWidth * 6 : StrokeWidth) / 2;
                return Points?.Any(p => (p - point).Length < Math.Max(threshold, strokeRadius)) ?? false;
            case AnnotationTool.Arrow:
                if (ArrowStyle == ArrowStyle.Thick)
                {
                    double scale = Math.Clamp((EndPoint - StartPoint).Length / 120, .2, 1);
                    threshold = Math.Max(threshold, Math.Max(4, StrokeWidth * 1.5) * scale + 4);
                }
                return DistanceToPath(point) < threshold;
            case AnnotationTool.Line:
            case AnnotationTool.Measure:
                return DistanceToPath(point) < threshold;
            case AnnotationTool.Rectangle:
            case AnnotationTool.FilledRectangle:
                if (!bounds.InsetBy(-threshold, -threshold).Contains(point))
                    return false;
                return Tool == AnnotationTool.FilledRectangle || RectFillStyle != RectFillStyle.Stroke ||
                    bounds.Width < 2 * threshold || bounds.Height < 2 * threshold ||
                    !bounds.InsetBy(threshold, threshold).Contains(point);
            case AnnotationTool.Ellipse:
            case AnnotationTool.Loupe:
                if (bounds.Width <= 0 || bounds.Height <= 0)
                    return false;
                var delta = point - Center(bounds);
                double rx = bounds.Width / 2, ry = bounds.Height / 2;
                double normalized = Math.Pow(delta.X / rx, 2) + Math.Pow(delta.Y / ry, 2);
                double tolerance = threshold / Math.Min(rx, ry);
                if (Tool == AnnotationTool.Ellipse)
                    return RectFillStyle != RectFillStyle.Stroke ? normalized <= 1 + tolerance
                        : Math.Abs(normalized - 1) < tolerance * 2;

                return normalized <= Math.Pow(1 + tolerance, 2) || LoupeSourceRect is { Width: > 0, Height: > 0 } origin &&
                    (point - Center(origin)).Length <= Math.Min(origin.Width, origin.Height) / 2 + threshold;
            case AnnotationTool.Text:
                return TextDrawRect.InsetBy(-threshold, -threshold).Contains(point);
            case AnnotationTool.Number:
                return (point - StartPoint).Length < 8 + StrokeWidth * 3 + threshold ||
                    (EndPoint - StartPoint).Length > 4 &&
                    DistanceToSegment(point, StartPoint, EndPoint) < Math.Max(threshold, StrokeWidth * 2);
            case AnnotationTool.Stamp:
            case AnnotationTool.Pixelate:
            case AnnotationTool.Blur:
            case AnnotationTool.Highlight:
                return bounds.InsetBy(-threshold, -threshold).Contains(point);
            default:
                return false;
        }
    }

    public static double ApproxBezierLength(Point p0, Point cp1, Point cp2, Point p3, int steps = 30) =>
        new CurveSegment(p0, cp1, cp2, p3).Length(steps);

    private double DistanceToPath(Point point)
    {
        if (HasMultiAnchor)
        {
            var points = Waypoints;
            double best = double.MaxValue;
            for (int i = 0; i < points.Count - 1; i++)
            {
                var segment = SplineSegment(points, i);
                var previous = segment.Start;
                for (int step = 1; step <= 15; step++)
                {
                    var sample = segment.Sample((double)step / 15);
                    best = Math.Min(best, DistanceToSegment(point, previous, sample));
                    previous = sample;
                }
            }
            return best;
        }
        if (ControlPoint is { } control)
        {
            var curve = new CurveSegment(StartPoint, control, control, EndPoint);
            double best = double.MaxValue;
            for (int i = 0; i <= 40; i++)
                best = Math.Min(best, (curve.Sample(i / 40d) - point).Length);
            return best;
        }
        return DistanceToSegment(point, StartPoint, EndPoint);
    }

    private static double DistanceToSegment(Point point, Point a, Point b)
    {
        Vector edge = b - a, delta = point - a;
        return edge.LengthSquared < .001 ? delta.Length
            : (delta - edge * Math.Clamp(delta * edge / edge.LengthSquared, 0, 1)).Length;
    }

    private static Point Center(Rect rect) => rect.Center;
    private static Rect Around(Point center, double radius) => new(center.X - radius, center.Y - radius, radius * 2, radius * 2);
    private static Point Lerp(Point a, Point b, double t) => a + (b - a) * t;
    private static Vector Normal(Vector direction) => new(direction.Y, -direction.X);
    private static Vector Unit(Vector direction) => direction / Math.Max(direction.Length, .001);

    private static CurveSegment SplineSegment(IReadOnlyList<Point> points, int i)
    {
        var start = points[i];
        var end = points[i + 1];
        var before = points[Math.Max(0, i - 1)];
        var after = points[Math.Min(i + 2, points.Count - 1)];
        return new CurveSegment(start, start + (end - before) / 6, end - (after - start) / 6, end);
    }

    private readonly record struct CurveSegment(Point Start, Point Control1, Point Control2, Point End)
    {
        public Point Sample(double t)
        {
            double u = 1 - t;
            return (Point)((Vector)Start * (u * u * u) + (Vector)Control1 * (3 * u * u * t)
                + (Vector)Control2 * (3 * u * t * t) + (Vector)End * (t * t * t));
        }

        public Vector Tangent(double t)
        {
            double u = 1 - t;
            return (Control1 - Start) * (3 * u * u) + (Control2 - Control1) * (6 * u * t) + (End - Control2) * (3 * t * t);
        }

        public double Length(int steps)
        {
            var previous = Start;
            double length = 0;
            for (int i = 1; i <= steps; i++)
            {
                var point = Sample((double)i / steps);
                length += (point - previous).Length;
                previous = point;
            }
            return length;
        }
    }
}

