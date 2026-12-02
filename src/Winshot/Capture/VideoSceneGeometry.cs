namespace Winshot;

public sealed record VideoSceneLayout(Size ContentSize, Rect Crop, Size CanvasSize, Rect VideoRect,
    double CornerRadius, bool DrawsBackground)
{
    public double ContentScale => VideoRect.Width / (ContentSize.Width * Crop.Width);

    public Point CanvasPoint(Point content) => new(
        VideoRect.X + (content.X - Crop.X) / Crop.Width * VideoRect.Width,
        VideoRect.Y + (content.Y - Crop.Y) / Crop.Height * VideoRect.Height);

    public Point SceneNormalized(Point content)
    {
        var p = CanvasPoint(content);
        return new(p.X / CanvasSize.Width, p.Y / CanvasSize.Height);
    }

    public Point ContentNormalized(Point scene) => new(
        Crop.X + (scene.X * CanvasSize.Width - VideoRect.X) / VideoRect.Width * Crop.Width,
        Crop.Y + (scene.Y * CanvasSize.Height - VideoRect.Y) / VideoRect.Height * Crop.Height);

    public Rect CanvasRect(Rect content) => new(CanvasPoint(content.TopLeft), CanvasPoint(content.BottomRight));

    public VideoSceneLayout Scaled(double factor) => new(ContentSize, Crop,
        new(CanvasSize.Width * factor, CanvasSize.Height * factor),
        new(VideoRect.X * factor, VideoRect.Y * factor, VideoRect.Width * factor, VideoRect.Height * factor),
        CornerRadius * factor, DrawsBackground);
}

public static class VideoSceneGeometry
{
    public const double MaxDimension = 4096;

    public static VideoSceneLayout? Layout(Size contentSize, Rect crop, VideoFrameStyle frame, double scale = 1,
        double maxDimension = MaxDimension)
    {
        if (!double.IsFinite(contentSize.Width) || !double.IsFinite(contentSize.Height) ||
            contentSize.Width < 2 || contentSize.Height < 2 || !double.IsFinite(scale) || scale <= 0 ||
            !double.IsFinite(maxDimension) || maxDimension < 2) return null;
        crop = VideoProjectLimits.NormalizedRect(crop);
        double cw = contentSize.Width * crop.Width, ch = contentSize.Height * crop.Height;
        double margin = frame.Enabled ? frame.Padding * Math.Min(cw, ch) : 0;
        double width = cw + 2 * margin, height = ch + 2 * margin;
        if (frame.Aspect.Ratio() is double ratio)
        {
            if (width / height < ratio) width = height * ratio;
            else height = width / ratio;
        }
        double fit = scale * Math.Min(1, maxDimension / Math.Max(width, height));
        var output = new Size(EvenDimension(width * fit), EvenDimension(height * fit));
        var video = new Rect(new Point(), output);
        double radius = 0;
        if (frame.DrawsBackground)
        {
            double k = Math.Min(output.Width / width, output.Height / height);
            double vw = cw * k, vh = ch * k;
            video = new Rect((output.Width - vw) / 2, (output.Height - vh) / 2, vw, vh);
            if (frame.Enabled) radius = Math.Min(frame.CornerRadius * Math.Min(cw, ch) / 1080 * k, Math.Min(vw, vh) / 2);
        }
        return new(contentSize, crop, output, video, radius, frame.DrawsBackground);
    }

    internal static int EvenDimension(double dimension) => Math.Max(2, (int)Math.Round(dimension, MidpointRounding.AwayFromZero) / 2 * 2);
}

public readonly record struct CameraState(double Zoom, Point Focus)
{
    public static CameraState Identity => new(1, new(0.5, 0.5));
    public bool IsIdentity => Zoom <= 1.0001;
    public static Point ClampedFocus(Point focus, double zoom)
    {
        double half = 0.5 / Math.Max(zoom, 1);
        return new(Math.Clamp(focus.X, half, 1 - half), Math.Clamp(focus.Y, half, 1 - half));
    }

    public Matrix Transform(Size canvasSize)
    {
        if (IsIdentity) return Matrix.Identity;
        var focus = ClampedFocus(Focus, Zoom);
        return new(Zoom, 0, 0, Zoom, canvasSize.Width * (0.5 - focus.X * Zoom),
            canvasSize.Height * (0.5 - focus.Y * Zoom));
    }

    public Rect VisibleRect
    {
        get
        {
            var focus = ClampedFocus(Focus, Zoom);
            double side = 1 / Math.Max(Zoom, 1);
            return new(focus.X - side / 2, focus.Y - side / 2, side, side);
        }
    }
}

public sealed record CameraPath(IReadOnlyList<CameraPath.Span> Spans)
{
    public sealed record Span(double Start, double Interval, IReadOnlyList<CameraState> Samples)
    {
        public double End => Start + (Samples.Count - 1) * Interval;
    }

    public static CameraPath Empty { get; } = new([]);
    public CameraState State(double time)
    {
        if (!double.IsFinite(time)) return CameraState.Identity;
        for (int k = Spans.Count - 1; k >= 0; k--)
        {
            var span = Spans[k];
            if (time < span.Start) continue;
            if (time > span.End || span.Samples.Count == 0) break;
            double f = (time - span.Start) / span.Interval;
            int i = Math.Min(span.Samples.Count - 1, (int)f);
            var a = span.Samples[i];
            var b = span.Samples[Math.Min(span.Samples.Count - 1, i + 1)];
            double w = Math.Clamp(f - i, 0, 1);
            return new(a.Zoom + (b.Zoom - a.Zoom) * w, a.Focus + (b.Focus - a.Focus) * w);
        }
        return CameraState.Identity;
    }
}

public static class CameraPathBuilder
{
    public readonly record struct Zoom(double Start, double End, double Level, Point Center, bool Follows, double RampIn, double RampOut);
    public const double SampleRate = 60;
    public const double PanOmega = 5.5;
    public const double FollowOmega = 4.2;
    public const double MinimumBlend = 0.6;

    public static CameraPath Build(IEnumerable<Zoom> zooms, VideoSceneLayout layout, CursorTrack? cursor, bool connect,
        double connectGap = VideoZoomStyle.ConnectGap, double deadZone = 0.45, CancellationToken cancellationToken = default)
    {
        var chains = new List<List<Zoom>>();
        foreach (var zoom in zooms.Where(z => double.IsFinite(z.Start) && double.IsFinite(z.End) &&
                     z.End > z.Start && double.IsFinite(z.Level)).OrderBy(z => z.Start))
        {
            if (chains.Count == 0) { chains.Add([zoom]); continue; }
            var last = chains[^1][^1];
            if (connect && zoom.Start - last.End <= connectGap) chains[^1].Add(zoom);
            else if (zoom.End > last.End) chains.Add([zoom with { Start = Math.Max(last.End, zoom.Start) }]);
        }
        return new CameraPath(chains.Select(chain => BuildSpan(chain, layout, cursor, deadZone, cancellationToken)).ToArray());
    }

    private static CameraPath.Span BuildSpan(List<Zoom> chain, VideoSceneLayout layout, CursorTrack? cursor,
        double deadZone, CancellationToken cancellationToken)
    {
        double start = chain[0].Start, end = chain[^1].End;
        double interval = Math.Max(1 / SampleRate, (end - start) / 1_500_000);
        int count = Math.Max(2, (int)Math.Ceiling((end - start) / interval) + 1);
        var states = new CameraState[count];
        Point focus = layout.SceneNormalized(chain[0].Center), followTarget = focus;
        Vector velocity = default;
        for (int n = 0; n < count; n++)
        {
            if ((n & 0xFFF) == 0) cancellationToken.ThrowIfCancellationRequested();
            double t = Math.Min(end, start + n * interval);
            var (level, index, gap) = Level(t, chain);
            var active = chain[gap ? Math.Min(index + 1, chain.Count - 1) : index];
            double zoom = Math.Max(1, level), omega = PanOmega;
            Point target;
            if (active.Follows && cursor?.Position(t) is Point content)
            {
                Point scene = layout.SceneNormalized(content);
                double zone = 0.5 / zoom * deadZone;
                if (n == 0 || Math.Abs(scene.X - followTarget.X) > zone) followTarget.X = scene.X;
                if (n == 0 || Math.Abs(scene.Y - followTarget.Y) > zone) followTarget.Y = scene.Y;
                target = followTarget;
                omega = FollowOmega;
            }
            else target = followTarget = layout.SceneNormalized(active.Center);
            if (n == 0) focus = target;
            else
            {
                (focus.X, velocity.X) = CursorMotion.CriticallyDamped(focus.X, velocity.X, target.X, omega, interval);
                (focus.Y, velocity.Y) = CursorMotion.CriticallyDamped(focus.Y, velocity.Y, target.Y, omega, interval);
            }
            Point clamped = CameraState.ClampedFocus(focus, zoom);
            if (clamped.X != focus.X) velocity.X = 0;
            if (clamped.Y != focus.Y) velocity.Y = 0;
            focus = clamped;
            states[n] = new((float)zoom, new((float)focus.X, (float)focus.Y));
        }
        return new(start, interval, states);
    }

    public static (double Level, int Index, bool InGap) Level(double time, IReadOnlyList<Zoom> chain)
    {
        for (int i = 1; i < chain.Count; i++)
        {
            var previous = chain[i - 1];
            var next = chain[i];
            double gap = Math.Max(0, next.Start - previous.End);
            double pad = Math.Max(0, (MinimumBlend - gap) / 2);
            double from = previous.End - pad, to = next.Start + pad;
            if (time < from || time >= to) continue;
            double p = (time - from) / Math.Max(to - from, 0.0001);
            return (previous.Level + (next.Level - previous.Level) * Smootherstep(p), i - 1, time >= previous.End || p >= 0.5);
        }
        for (int i = 0; i < chain.Count; i++)
        {
            var zoom = chain[i];
            if (time > zoom.End && i < chain.Count - 1) continue;
            if (time < zoom.Start && i > 0) return (chain[i - 1].Level, i - 1, true);
            double duration = zoom.End - zoom.Start, amount = 1;
            double rampIn = Math.Min(zoom.RampIn, duration / 2), rampOut = Math.Min(zoom.RampOut, duration / 2);
            if (i == 0 && rampIn > 0 && time - zoom.Start < rampIn)
                amount = Math.Min(amount, Smootherstep((time - zoom.Start) / rampIn));
            if (i == chain.Count - 1 && rampOut > 0 && zoom.End - time < rampOut)
                amount = Math.Min(amount, Smootherstep((zoom.End - time) / rampOut));
            return (1 + (zoom.Level - 1) * amount, i, false);
        }
        return (1, chain.Count - 1, false);
    }

    public static double Smootherstep(double value)
    {
        double t = Math.Clamp(value, 0, 1);
        return t * t * t * (t * (6 * t - 15) + 10);
    }
}

public static class AutoZoomPlanner
{
    public readonly record struct Suggestion(double Start, double End, Point Center, double Level);
    public const double ClusterGap = 2.4;
    public const double LeadIn = 0.7;
    public const double Tail = 1.5;
    public const double MinDuration = 2;

    public static List<Suggestion> Suggestions(CursorRecording recording, CursorTrack? track, (double Start, double End) range,
        double level, IEnumerable<(double Start, double End)>? avoiding = null)
    {
        static bool Visible(Point p) => p.X is >= 0 and <= 1 && p.Y is >= 0 and <= 1;
        var events = recording.Clicks.Where(c => c.Time >= range.Start && c.Time <= range.End && Visible(c.Position))
            .Select(c => (c.Time, Point: c.Position)).ToList();
        double lastKey = double.NegativeInfinity;
        foreach (var key in recording.Keys.Where(k => k.Time >= range.Start && k.Time <= range.End))
        {
            if (key.Time - lastKey > 0.8 && (track?.Position(key.Time) ?? recording.RawPosition(key.Time)) is Point p && Visible(p))
                events.Add((key.Time, p));
            lastKey = key.Time;
        }
        var ordered = events.OrderBy(e => e.Time).ToArray();
        var suggestions = new List<Suggestion>();
        for (int i = 0; i < ordered.Length;)
        {
            int first = i++;
            var point = ordered[first].Point;
            double minX = point.X, maxX = point.X, minY = point.Y, maxY = point.Y;
            while (i < ordered.Length && ordered[i].Time - ordered[i - 1].Time <= ClusterGap)
            {
                Point p = ordered[i++].Point;
                minX = Math.Min(minX, p.X);
                minY = Math.Min(minY, p.Y);
                maxX = Math.Max(maxX, p.X);
                maxY = Math.Max(maxY, p.Y);
            }
            double start = ordered[first].Time - LeadIn;
            double end = Math.Min(range.End, Math.Max(start + MinDuration, ordered[i - 1].Time + Tail));
            start = Math.Max(range.Start, start);
            if (end - start < 0.6) continue;
            if (suggestions.Count > 0 && start < suggestions[^1].End)
            {
                suggestions[^1] = suggestions[^1] with { End = Math.Max(suggestions[^1].End, end) };
                continue;
            }
            double spread = Math.Max(maxX - minX, maxY - minY) + 0.18;
            suggestions.Add(new(start, end, point, Math.Min(level, Math.Max(1.25, 1 / spread))));
        }
        var occupied = (avoiding ?? []).ToArray();
        suggestions.RemoveAll(s => occupied.Any(r => r.Start < s.End && r.End > s.Start));
        return suggestions;
    }
}
