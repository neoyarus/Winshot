namespace Winshot;

public sealed class VideoZoomSegment(double startTime, double endTime, double zoomLevel = 2, Point? center = null,
    double fadeIn = VideoZoomSegment.DefaultFade, double fadeOut = VideoZoomSegment.DefaultFade,
    bool followsCursor = false, bool isAutomatic = false, Guid? id = null)
{
    public const double MinDuration = 0.3;
    public const double DefaultFade = 0.35;
    public const double MinZoom = 1.2;
    public const double MaxZoom = 5;
    public VideoZoomSegment() : this(0, 0) { }
    public Guid Id { get; set; } = id ?? Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public double ZoomLevel { get; set; } = zoomLevel;
    public Point Center { get; set; } = center ?? new Point(0.5, 0.5);
    public double FadeIn { get; set; } = fadeIn;
    public double FadeOut { get; set; } = fadeOut;
    public bool FollowsCursor { get; set; } = followsCursor;
    public bool IsAutomatic { get; set; } = isAutomatic;
    public double Duration => Math.Max(0, EndTime - StartTime);
    public double EffectiveFadeIn => VideoEffectTiming.EffectiveFade(FadeIn, Duration);
    public double EffectiveFadeOut => VideoEffectTiming.EffectiveFade(FadeOut, Duration);
    public double ZoomLevelAt(double time) => new VideoZoomSnapshot(this).ZoomLevelAt(time);
    public Point Translation(double zoom, Size videoSize) => new VideoZoomSnapshot(this).Translation(zoom, videoSize);
    public bool Overlaps(VideoZoomSegment other) => StartTime < other.EndTime && EndTime > other.StartTime;

    public static Point ClampedCenter(Point center, double zoom)
    {
        double half = 1 / (2 * Math.Max(zoom, 1.0001));
        return new Point(Math.Clamp(center.X, half, 1 - half), Math.Clamp(center.Y, half, 1 - half));
    }
}
