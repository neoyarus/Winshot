namespace Winshot;

public partial class Annotation
{
    public void Draw(DrawingContext dc) => Draw(dc, SourceImage is { } image ? BitmapUtil.ScaleOf(image) : null);

    // Pass the capture's pixel/DIP scale at composition time for ruler labels.
    public void Draw(DrawingContext dc, double? captureScale) => Draw(dc, captureScale, includeRotation: true);

    private void Draw(DrawingContext dc, double? captureScale, bool includeRotation)
    {
        bool rotated = includeRotation && SupportsRotation && Rotation != 0;
        if (rotated)
        {
            var center = Center(BoundingRect);
            dc.PushTransform(new RotateTransform(Rotation * 180 / Math.PI, center.X, center.Y));
        }

        switch (Tool)
        {
            case AnnotationTool.Pencil: DrawFreeform(dc, Color.AlphaComponent, StrokeWidth); break;
            case AnnotationTool.Marker: DrawFreeform(dc, .35, StrokeWidth * 6); break;
            case AnnotationTool.Line: DrawStraightLine(dc); break;
            case AnnotationTool.Arrow: DrawArrow(dc); break;
            case AnnotationTool.Rectangle:
            case AnnotationTool.FilledRectangle:
            case AnnotationTool.Ellipse: DrawShape(dc); break;
            case AnnotationTool.Text: DrawText(dc); break;
            case AnnotationTool.Number: DrawNumber(dc); break;
            case AnnotationTool.Stamp:
                if (StampImage is not null && !BoundingRect.IsZeroSize)
                    dc.DrawImage(StampImage, BoundingRect);
                break;
            case AnnotationTool.Pixelate:
            case AnnotationTool.Blur: DrawCensor(dc); break;
            case AnnotationTool.Loupe: DrawLoupe(dc); break;
            case AnnotationTool.Measure: DrawMeasure(dc, captureScale ?? ScreenInfo.All.FirstOrDefault()?.Scale ?? 1); break;
            case AnnotationTool.Highlight: DrawHighlight(dc); break;
            case AnnotationTool.TranslateOverlay: DrawTranslateOverlay(dc); break;
        }

        if (rotated)
            dc.Pop();
    }

    private static Pen Stroke(Color color, double width, LineStyle style = LineStyle.Solid, double? length = null,
        PenLineCap cap = PenLineCap.Round, PenLineJoin join = PenLineJoin.Round)
    {
        var pen = new Pen(color.ToBrush(), Math.Max(0, width)) { StartLineCap = cap, EndLineCap = cap, LineJoin = join };
        if (length is { } fitted)
            style.ApplyFitted(pen, fitted);
        else
            style.Apply(pen);
        pen.Freeze();
        return pen;
    }

    private static StreamGeometry Polyline(IReadOnlyList<Point> points, bool closed = false)
    {
        var geometry = new StreamGeometry { FillRule = FillRule.Nonzero };
        using (var path = geometry.Open())
        {
            path.BeginFigure(points[0], closed, closed);
            for (int i = 1; i < points.Count; i++)
                path.LineTo(points[i], true, false);
        }
        geometry.Freeze();
        return geometry;
    }

    private static StreamGeometry Curve(IReadOnlyList<Point> points, Point? control)
    {
        if (points.Count == 2 && control is null)
            return Polyline(points);
        var geometry = new StreamGeometry();
        using (var path = geometry.Open())
        {
            path.BeginFigure(points[0], false, false);
            if (points.Count == 2 && control is { } cp)
                path.BezierTo(cp, cp, points[1], true, false);
            else
            {
                for (int i = 0; i < points.Count - 1; i++)
                {
                    var segment = SplineSegment(points, i);
                    path.BezierTo(segment.Control1, segment.Control2, segment.End, true, true);
                }
            }
        }
        geometry.Freeze();
        return geometry;
    }

    private static double PathLength(IReadOnlyList<Point> points, Point? control)
    {
        if (points.Count == 2)
            return control is { } cp ? ApproxBezierLength(points[0], cp, cp, points[^1]) : (points[^1] - points[0]).Length;
        double length = 0;
        for (int i = 0; i < points.Count - 1; i++)
            length += SplineSegment(points, i).Length(20);
        return length;
    }

    private void DrawFreeform(DrawingContext dc, double alpha, double width)
    {
        if (Points is not { Count: > 0 } points || width <= 0)
            return;
        var brush = Color.WithAlpha(1).ToBrush();
        if (points.Count == 1)
        {
            dc.DrawEllipse(Color.WithAlpha(alpha).ToBrush(), null, points[0], width / 2, width / 2);
            return;
        }

        dc.PushOpacity(alpha);
        if (LineStyle == LineStyle.Dotted)
            DrawFreeformDots(dc, points, brush, width);
        else if (Pressures is { } pressure && pressure.Count == points.Count && LineStyle == LineStyle.Solid)
        {
            double Radius(int i) => Math.Max(width * (.2 + .8 * Math.Pow(Math.Clamp(pressure[i], 0, 1), .6)), .5) / 2;
            double previousRadius = Radius(0);
            dc.DrawEllipse(brush, null, points[0], previousRadius, previousRadius);
            for (int i = 1; i < points.Count; i++)
            {
                double radius = Radius(i);
                var a = points[i - 1];
                var b = points[i];
                dc.DrawEllipse(brush, null, b, radius, radius);
                if ((b - a).Length > .1)
                {
                    var normal = Unit(Normal(b - a));
                    dc.DrawGeometry(brush, null,
                        Polyline([a + normal * previousRadius, b + normal * radius,
                            b - normal * radius, a - normal * previousRadius], true));
                }
                previousRadius = radius;
            }
        }
        else
            dc.DrawGeometry(null, Stroke(Color.WithAlpha(1), width, LineStyle), Polyline(points));
        dc.Pop();
    }

    private static void DrawFreeformDots(DrawingContext dc, List<Point> points, Brush brush, double width)
    {
        var lengths = new double[points.Count];
        for (int i = 1; i < points.Count; i++)
            lengths[i] = lengths[i - 1] + (points[i] - points[i - 1]).Length;
        if (lengths[^1] == 0)
            return;
        double count = Math.Max(1, Math.Round(lengths[^1] / Math.Max(width * 2, 6), MidpointRounding.AwayFromZero));
        double step = lengths[^1] / count;
        int segment = 0;
        for (int i = 0; i <= count; i++)
        {
            double distance = i * step;
            while (segment < points.Count - 2 && lengths[segment + 1] < distance)
                segment++;
            double segmentLength = lengths[segment + 1] - lengths[segment];
            var point = Lerp(points[segment], points[segment + 1],
                segmentLength > 0 ? (distance - lengths[segment]) / segmentLength : 0);
            dc.DrawEllipse(brush, null, point, width / 2, width / 2);
        }
    }

    private void DrawStraightLine(DrawingContext dc)
    {
        var points = HasMultiAnchor ? Waypoints : [StartPoint, EndPoint];
        var geometry = Curve(points, ControlPoint);
        double? length = LineStyle == LineStyle.Solid ? null : PathLength(points, ControlPoint);
        var pen = Stroke(Color, StrokeWidth, LineStyle, length);
        if (OutlineColor is { } outline)
            dc.DrawGeometry(null, WiderStroke(pen, outline), geometry);
        dc.DrawGeometry(null, pen, geometry);
    }

    private static Pen WiderStroke(Pen pen, Color outline)
    {
        var expanded = pen.Clone();
        expanded.Brush = outline.ToBrush();
        expanded.Thickness += 6;
        if (pen.DashStyle != DashStyles.Solid && pen.Thickness > 0)
        {
            double ratio = pen.Thickness / expanded.Thickness;
            expanded.DashStyle = new DashStyle(pen.DashStyle.Dashes.Select(v => v * ratio), pen.DashStyle.Offset * ratio);
        }
        expanded.Freeze();
        return expanded;
    }

    private void DrawShape(DrawingContext dc)
    {
        Rect bounds = BoundingRect;
        if (bounds.IsZeroSize)
            return;

        var fill = Tool == AnnotationTool.FilledRectangle ? RectFillStyle.Fill : RectFillStyle;
        var style = OutlineColor is null ? LineStyle : LineStyle.Solid;
        double a = bounds.Width / 2, b = bounds.Height / 2;
        double corner = Math.Min(Math.Min(a, b), RectCornerRadius > 0 ? RectCornerRadius : IsRounded ? Math.Min(a, b) * .4 : 0);
        bool ellipse = Tool == AnnotationTool.Ellipse;
        if (!ellipse && corner < 1 && fill == RectFillStyle.Stroke && style != LineStyle.Solid)
        {
            DrawPatternedRect(dc, bounds, style);
            return;
        }

        Geometry shape = ellipse ? new EllipseGeometry(bounds) : new RectangleGeometry(bounds, corner, corner);
        var join = ellipse || corner > 0 ? PenLineJoin.Round : PenLineJoin.Miter;
        double perimeter = ellipse ? Math.PI * (3 * (a + b) - Math.Sqrt((3 * a + b) * (a + 3 * b)))
            : 2 * (bounds.Width + bounds.Height - 4 * corner) + 2 * Math.PI * corner;

        if (fill == RectFillStyle.StrokeAndFill)
            dc.DrawGeometry(Color.WithAlpha(Color.AlphaComponent * .5).ToBrush(), null, shape);
        if (OutlineColor is { } outline)
            dc.DrawGeometry(null, Stroke(outline, StrokeWidth + 6, join: join), shape);
        if (fill == RectFillStyle.Fill)
            dc.DrawGeometry(Color.ToBrush(), null, shape);
        else
            dc.DrawGeometry(null, Stroke(Color, StrokeWidth, style, perimeter, join: join), shape);
    }

    private void DrawPatternedRect(DrawingContext dc, Rect bounds, LineStyle style)
    {
        if (StrokeWidth <= 0)
            return;
        Point[] corners = [bounds.BottomLeft, bounds.TopLeft, bounds.TopRight, bounds.BottomRight];
        var brush = Color.ToBrush();
        for (int i = 0; i < corners.Length; i++)
        {
            var start = corners[i];
            var end = corners[(i + 1) % corners.Length];
            double length = (end - start).Length;
            if (style == LineStyle.Dotted)
            {
                int count = Math.Max(1, (int)Math.Round(length / Math.Max(StrokeWidth * 2, 6), MidpointRounding.AwayFromZero));
                for (int j = 0; j < count; j++)
                    dc.DrawEllipse(brush, null, Lerp(start, end, (double)j / count), StrokeWidth / 2, StrokeWidth / 2);
            }
            else if (length > StrokeWidth)
            {
                var inset = Unit(end - start) * (StrokeWidth / 2);
                dc.DrawLine(Stroke(Color, StrokeWidth, style, length - StrokeWidth, PenLineCap.Flat), start + inset, end - inset);
            }
        }
    }

    private void DrawNumber(DrawingContext dc)
    {
        if (Number is not { } number)
            return;
        double radius = 8 + StrokeWidth * 3;
        var center = StartPoint;
        var delta = EndPoint - center;
        if (OutlineColor is { } outline)
            dc.DrawEllipse(outline.ToBrush(), null, center, radius + 3, radius + 3);

        var fill = Color.ToBrush();
        dc.DrawEllipse(fill, null, center, radius, radius);
        if (delta.Length > radius + 3)
        {
            var side = Unit(Normal(delta)) * (radius * .55);
            var left = center + side;
            var right = center - side;
            if (OutlineColor is { } coneOutline)
            {
                Point Intersection(Point inner)
                {
                    var v = inner - EndPoint;
                    double a = v.LengthSquared, b = 2 * (delta * v);
                    double c = delta.LengthSquared - Math.Pow(radius + 3, 2);
                    double discriminant = b * b - 4 * a * c;
                    double t = discriminant >= 0 ? (-b - Math.Sqrt(discriminant)) / (2 * a) : 1;
                    return Lerp(EndPoint, inner, Math.Clamp(t, 0, 1));
                }
                dc.DrawGeometry(null, Stroke(coneOutline, 6), Polyline([Intersection(left), EndPoint, Intersection(right)]));
            }
            dc.DrawGeometry(fill, null, Polyline([left, EndPoint, right], true));
        }

        var text = UIFonts.Text(NumberFormat.Format(number), radius * 1.1, Contrast(Color, .6), UIFonts.Weight.Bold);
        dc.DrawText(text, center - new Vector(text.Width / 2, text.Height / 2));
    }

    private void DrawMeasure(DrawingContext dc, double scale)
    {
        var delta = EndPoint - StartPoint;
        double distance = delta.Length;
        if (distance <= 1)
            return;
        var normal = Unit(Normal(delta));
        var pen = Stroke(Color, 1.5);
        dc.DrawLine(pen, StartPoint, EndPoint);
        dc.DrawLine(pen, StartPoint - normal * 6, StartPoint + normal * 6);
        dc.DrawLine(pen, EndPoint - normal * 6, EndPoint + normal * 6);

        double width = Math.Abs(delta.X), height = Math.Abs(delta.Y);
        string label;
        if (MeasureCalibration is { IsValid: true } calibration)
            label = width * scale < 3 ? calibration.Format(height) : height * scale < 3 ? calibration.Format(width)
                : $"{calibration.Format(distance)} ({calibration.Format(width)} × {calibration.Format(height)})";
        else
        {
            string unit = MeasureInPoints ? "pt" : "px";
            double s = MeasureInPoints ? 1 : scale;
            long w = (long)(width * s), h = (long)(height * s);
            label = w < 3 ? $"{h}{unit}" : h < 3 ? $"{w}{unit}" : $"{(long)(distance * s)}{unit} ({w} × {h})";
        }

        var text = UIFonts.Text(label, 11, Colors.White, UIFonts.Weight.Semibold, mono: true);
        var origin = Lerp(StartPoint, EndPoint, .5) + normal * 12 - new Vector(text.Width / 2, text.Height / 2);
        dc.DrawRoundedRectangle(Colors.Black.WithAlpha(.75).ToBrush(), null,
            new Rect(origin.X - 4, origin.Y - 2, text.Width + 8, text.Height + 4), 4, 4);
        dc.DrawText(text, origin);
    }

    private void DrawTranslateOverlay(DrawingContext dc)
    {
        var bounds = BoundingRect;
        if (string.IsNullOrEmpty(Text) || bounds.Width <= 2 || bounds.Height <= 2)
            return;
        dc.DrawRoundedRectangle(Color.ToBrush(), null, bounds, 3, 3);
        var labelRect = bounds.InsetBy(3, 2);
        if (labelRect.IsZeroSize)
            return;
        var ink = Contrast(Color, .55);
        FormattedText text;
        double size = Math.Max(8, FontSize);
        do
        {
            text = UIFonts.Text(Text, size, ink, UIFonts.Weight.Medium);
            text.MaxTextWidth = labelRect.Width;
            if (text.Height <= labelRect.Height || size <= 8)
                break;
            size = Math.Max(8, size - 1);
        } while (true);

        dc.PushClip(new RectangleGeometry(labelRect));
        dc.DrawText(text, labelRect.TopLeft);
        dc.Pop();
    }

    private static Color Contrast(Color color, double cutoff) =>
        .299 * color.RedComponent + .587 * color.GreenComponent + .114 * color.BlueComponent > cutoff ? Colors.Black : Colors.White;

    private void DrawHighlight(DrawingContext dc)
    {
        var rect = BoundingRect;
        if (rect.Width > 1 && rect.Height > 1)
            dc.DrawRectangle(null, PreviewBorder(.6, LineStyle == LineStyle.Dashed), rect);
    }

    private static Pen PreviewBorder(double alpha, bool dashed)
    {
        var pen = new Pen(Colors.White.WithAlpha(alpha).ToBrush(), 1.5);
        if (dashed)
            pen.DashStyle = new DashStyle([4 / 1.5, 4 / 1.5], 0);
        pen.Freeze();
        return pen;
    }

    public static void DrawHighlightDim(DrawingContext dc, IEnumerable<Annotation> list, Rect bounds, Annotation? extra = null)
    {
        List<Rect> rects = [];
        double opacity = 0;
        foreach (var annotation in list)
        {
            if (annotation.Tool != AnnotationTool.Highlight)
                continue;
            rects.Add(annotation.BoundingRect);
            opacity = Math.Max(opacity, annotation.DimOpacity);
        }
        if (extra?.Tool == AnnotationTool.Highlight)
        {
            rects.Add(extra.BoundingRect);
            opacity = Math.Max(opacity, extra.DimOpacity);
        }
        DrawHighlightDim(dc, rects, bounds, opacity);
    }

    public static void DrawHighlightDim(DrawingContext dc, IEnumerable<Rect> highlightRects, Rect bounds, double opacity)
    {
        if (opacity <= 0 || bounds.IsZeroSize)
            return;
        // Nonzero fill forms the union of the overlapping rectangles before subtraction.
        var holes = new GeometryGroup { FillRule = FillRule.Nonzero };
        foreach (var rect in highlightRects)
        {
            var overlap = Rect.Intersect(rect, bounds);
            if (!overlap.IsEmpty && overlap.Width > 1 && overlap.Height > 1)
                holes.Children.Add(new RectangleGeometry(overlap));
        }
        if (holes.Children.Count > 0)
            dc.DrawGeometry(Colors.Black.WithAlpha(Math.Min(1, opacity)).ToBrush(), null,
                new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(bounds), holes));
    }
}

