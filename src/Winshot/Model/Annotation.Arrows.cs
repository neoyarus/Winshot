namespace Winshot;

public partial class Annotation
{
    private void DrawArrow(DrawingContext dc)
    {
        Point[] points = Waypoints.ToArray();
        if (ArrowReversed)
            Array.Reverse(points);
        double distance = (points[^1] - points[0]).Length;
        switch (ArrowStyle)
        {
            case ArrowStyle.Thick:
                DrawThickArrow(dc, points, points.Length > 2 ? PathLength(points, null) : distance);
                return;
            case ArrowStyle.Sketchy:
                DrawSketchyArrow(dc, points, PathLength(points, ControlPoint));
                return;
        }

        double length = Math.Min(Math.Max(14, StrokeWidth * 5), Math.Max(4, distance * .45));
        Point first = points[0], last = points[^1];
        (Point Left, Point Right, Point Base) Head(Point tip, Point previous)
        {
            var delta = tip - previous;
            var direction = new Vector(Math.Cos(Math.Atan2(delta.Y, delta.X)), Math.Sin(Math.Atan2(delta.Y, delta.X)));
            var middle = tip - direction * (length * Math.Cos(Math.PI / 6));
            var offset = Normal(direction) * (length * Math.Sin(Math.PI / 6));
            return (middle + offset, middle - offset, middle);
        }

        var endHead = Head(last, points.Length > 2 ? points[^2] : ControlPoint ?? first);
        var startHead = Head(first, points.Length > 2 ? points[1] : ControlPoint ?? last);
        bool twoHeads = ArrowStyle == ArrowStyle.Double;
        bool open = ArrowStyle == ArrowStyle.Open;
        bool tail = ArrowStyle == ArrowStyle.Tail;
        double tailRadius = Math.Max(4, StrokeWidth * 2);
        double? fittedLength = LineStyle != LineStyle.Solid && points.Length > 2 ? PathLength(points, null) : null;
        points[0] = twoHeads ? startHead.Base : first;
        points[^1] = endHead.Base;
        if (LineStyle != LineStyle.Solid && fittedLength is null)
            fittedLength = PathLength(points, ControlPoint);
        var shaft = Curve(points, ControlPoint);
        var end = open ? Polyline([endHead.Left, last, endHead.Right]) : Polyline([last, endHead.Left, endHead.Right], true);
        var start = twoHeads ? Polyline([first, startHead.Left, startHead.Right], true) : null;
        var pen = Stroke(Color, StrokeWidth, LineStyle, fittedLength);

        if (OutlineColor is { } outline)
        {
            var brush = outline.ToBrush();
            dc.DrawGeometry(null, WiderStroke(pen, outline), shaft);
            var outlinePen = Stroke(outline, open ? StrokeWidth + 6 : 6);
            dc.DrawGeometry(open ? null : brush, outlinePen, end);
            if (start is not null)
                dc.DrawGeometry(brush, outlinePen, start);
            if (tail)
                dc.DrawEllipse(brush, null, first, tailRadius + 3, tailRadius + 3);
        }

        var fill = Color.ToBrush();
        dc.DrawGeometry(null, pen, shaft);
        dc.DrawGeometry(open ? null : fill, open ? Stroke(Color, StrokeWidth) : null, end);
        if (start is not null)
            dc.DrawGeometry(fill, null, start);
        if (tail)
            dc.DrawEllipse(fill, null, first, tailRadius, tailRadius);
    }

    private (Point Point, Vector Tangent) SampleArrowPath(Point[] points, double t)
    {
        double position = t * (points.Length - 1);
        if (points.Length > 2)
        {
            int index = Math.Min((int)position, points.Length - 2);
            double fraction = position - index;
            var segment = SplineSegment(points, index);
            return (segment.Sample(fraction), segment.Tangent(fraction));
        }

        Point first = points[0], last = points[^1];
        if (ControlPoint is { } control)
        {
            Point a = Lerp(first, control, t), b = Lerp(control, last, t);
            return (Lerp(a, b, t), (b - a) * 2);
        }
        return (Lerp(first, last, t), last - first);
    }

    private void DrawThickArrow(DrawingContext dc, Point[] points, double total)
    {
        if (total <= 1)
            return;
        Point tip = points[^1];
        var direction = Unit(tip - (points.Length > 2 ? points[^2] : ControlPoint ?? points[0]));
        var perpendicular = Normal(direction);
        double rawShaft = Math.Max(4, StrokeWidth * 1.5);
        double scale = Math.Min(1, total / (rawShaft * 6));
        double tail = Math.Max(2, StrokeWidth * .5) * scale;
        double shaft = rawShaft * scale;
        double head = shaft * 2;
        double length = Math.Min(total * .35, head * 1.8);
        double rounding = Math.Min(length * .22, head * .3);
        var headBase = tip - direction * length;
        points[^1] = headBase;

        int steps = points.Length > 2 ? Math.Max(64, points.Length * 32) : 64;
        var left = new Point[steps + 1];
        var right = new Point[steps + 1];
        for (int i = 0; i <= steps; i++)
        {
            double t = (double)i / steps;
            var (center, tangent) = SampleArrowPath(points, t);
            var offset = Unit(Normal(tangent)) * (tail + (shaft - tail) * t);
            left[i] = center + offset;
            right[i] = center - offset;
        }

        Point wingLeft = headBase + perpendicular * head, wingRight = headBase - perpendicular * head;
        Point Along(Point a, Point b) => Lerp(a, b, Math.Min(rounding / Math.Max((b - a).Length, .001), .45));
        var geometry = new StreamGeometry { FillRule = FillRule.Nonzero };
        using (var path = geometry.Open())
        {
            path.BeginFigure(left[0], true, true);
            for (int i = 1; i <= steps; i++)
                path.LineTo(left[i], true, false);

            void RoundCorner(Point before, Point corner, Point after)
            {
                path.LineTo(Along(corner, before), true, false);
                path.BezierTo(corner, corner, Along(corner, after), true, true);
            }

            RoundCorner(left[^1], wingLeft, tip);
            RoundCorner(wingLeft, tip, wingRight);
            RoundCorner(tip, wingRight, right[^1]);
            for (int i = steps; i >= 0; i--)
                path.LineTo(right[i], true, false);
        }
        geometry.Freeze();
        if (OutlineColor is { } outline)
            dc.DrawGeometry(null, Stroke(outline, 6), geometry);
        dc.DrawGeometry(Color.ToBrush(), null, geometry);
    }

    private void DrawSketchyArrow(DrawingContext dc, Point[] points, double total)
    {
        if (total <= 4)
            return;

        uint seed = RandomSeed;
        uint Next()
        {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            return seed;
        }
        double RandomBetween(double a, double b) => a + Next() / (double)uint.MaxValue * (b - a);

        double phaseA = RandomBetween(0, Math.Tau), phaseB = RandomBetween(0, Math.Tau), pressure = RandomBetween(0, Math.Tau);
        double amplitude = Math.Clamp(StrokeWidth * .18, .45, 1.8), width = Math.Max(1.2, StrokeWidth);
        double head = Math.Min(Math.Max(width * 4.3, 13), total * .27);
        double gap = Math.Min(Math.Max(width * .28, 1.5), Math.Max(2, total * .025));
        double shaft = Math.Max(0, total - head - gap);
        int steps = Math.Clamp((int)(total / 6), 12, 140);
        var samples = new Point[steps + 1];
        for (int i = 0; i <= steps; i++)
        {
            double progress = shaft * i / (steps * total);
            var (point, tangent) = SampleArrowPath(points, progress);
            double wobble = Math.Sin(progress * 8.5 + phaseA) + Math.Sin(progress * 19 + phaseB) * .24;
            samples[i] = point + Unit(Normal(tangent)) * (wobble * amplitude * Math.Pow(Math.Sin(progress * Math.PI), .85));
        }

        void DrawShaft(Color ink, double extraWidth)
        {
            if (shaft <= 2)
                return;
            for (int i = 1; i <= steps; i++)
            {
                double progress = (double)i / steps;
                double taper = (.92 + .08 * Math.Sin(progress * Math.PI))
                    * (.91 + .16 * Math.Sin(progress * 2.15 * Math.PI + pressure));
                dc.DrawLine(Stroke(ink, width * taper + extraWidth), samples[i - 1], samples[i]);
            }
        }
        if (OutlineColor is { } outline)
            DrawShaft(outline, 6);
        DrawShaft(Color, 0);

        var direction = Unit(SampleArrowPath(points, 1).Tangent);
        var normal = Normal(direction);
        var nose = points[^1] + direction * RandomBetween(head * .04, head * .14) + normal * RandomBetween(-head * .05, head * .05);
        double spread = Math.Max(width * 2.6, 8);
        double leftLength = head * RandomBetween(.92, 1.18), rightLength = head * RandomBetween(.78, 1.08);
        double leftSpread = spread * RandomBetween(.95, 1.25), rightSpread = spread * RandomBetween(.85, 1.15);
        var left = nose - direction * leftLength + normal * leftSpread + direction * (RandomBetween(-.18, .18) * leftSpread);
        var right = nose - direction * rightLength - normal * rightSpread + direction * (RandomBetween(-.18, .18) * rightSpread);
        double leftBow = RandomBetween(.10, .22) * leftLength * ((Next() & 1) == 0 ? 1 : -1);
        double rightBow = RandomBetween(.10, .22) * rightLength * ((Next() & 1) == 0 ? 1 : -1);
        double leftPosition = RandomBetween(.40, .62), rightPosition = RandomBetween(.40, .62);
        double leftNudge = RandomBetween(-.08, .08) * leftLength, rightNudge = RandomBetween(-.08, .08) * rightLength;
        var leftCurve = Curve([nose, left], Lerp(nose, left, leftPosition) + normal * leftBow + direction * leftNudge);
        var rightCurve = Curve([nose, right], Lerp(nose, right, rightPosition) + normal * rightBow + direction * rightNudge);

        void DrawChevron(Color ink, double strokeWidth)
        {
            var pen = Stroke(ink, strokeWidth);
            dc.DrawGeometry(null, pen, leftCurve);
            dc.DrawGeometry(null, pen, rightCurve);
        }
        if (OutlineColor is { } headOutline)
            DrawChevron(headOutline, width + 6);
        DrawChevron(Color, width);
    }
}
