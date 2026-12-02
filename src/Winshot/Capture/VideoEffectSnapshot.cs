namespace Winshot;

public static class VideoEffectTiming
{
    public static double EffectiveFade(double fade, double duration) =>
        double.IsFinite(duration) && duration > 0 && double.IsFinite(fade)
            ? Math.Clamp(fade, 0, Math.Max(0, duration / 2 - 0.001)) : 0;

    public static double Opacity(double time, double start, double end, double fadeIn, double fadeOut)
    {
        if (!double.IsFinite(time) || !double.IsFinite(start) || !double.IsFinite(end) ||
            time < start || time > end || end <= start) return 0;
        double incoming = EffectiveFade(fadeIn, end - start), outgoing = EffectiveFade(fadeOut, end - start);
        double x = 1;
        if (incoming > 0 && time - start < incoming) x = (time - start) / incoming;
        else if (outgoing > 0 && end - time < outgoing) x = (end - time) / outgoing;
        return x * x * (3 - 2 * x);
    }
}

public readonly record struct VideoZoomSnapshot(Guid Id, double StartTime, double EndTime, double ZoomLevel,
    Point Center, double FadeIn, double FadeOut)
{
    public VideoZoomSnapshot(VideoZoomSegment s) : this(s.Id, s.StartTime, s.EndTime, s.ZoomLevel, s.Center, s.FadeIn, s.FadeOut) { }
    public double ZoomLevelAt(double time) => 1 + (ZoomLevel - 1) * VideoEffectTiming.Opacity(time, StartTime, EndTime, FadeIn, FadeOut);

    public Point Translation(double zoom, Size videoSize)
    {
        if (zoom <= 1.0001) return default;
        double x = (zoom - 1) * videoSize.Width / (2 * zoom);
        double y = (zoom - 1) * videoSize.Height / (2 * zoom);
        return new Point(Math.Clamp(videoSize.Width * (0.5 - Center.X), -x, x),
            Math.Clamp(videoSize.Height * (0.5 - Center.Y), -y, y));
    }
}

public readonly record struct VideoCensorSnapshot(Guid Id, double StartTime, double EndTime, Rect Rect,
    VideoCensorStyle Style, double FadeIn, double FadeOut)
{
    public VideoCensorSnapshot(VideoCensorSegment s) : this(s.Id, s.StartTime, s.EndTime, s.Rect, s.Style, s.FadeIn, s.FadeOut) { }
    public double Opacity(double time) => VideoEffectTiming.Opacity(time, StartTime, EndTime, FadeIn, FadeOut);
}
