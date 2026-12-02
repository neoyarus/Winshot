namespace Winshot;

public sealed class VideoFreezeSegment(double atTime, double holdDuration = VideoFreezeSegment.DefaultDuration, Guid? id = null)
{
    public const double MinHoldDuration = 0.1;
    public const double MaxHoldDuration = 30;
    public const double DefaultDuration = 1;
    public static IReadOnlyList<double> PresetDurations { get; } = [0.25, 0.5, 1, 2, 3, 5];

    public VideoFreezeSegment() : this(0) { }
    public Guid Id { get; set; } = id ?? Guid.NewGuid();
    public double AtTime { get; set; } = atTime;
    public double HoldDuration { get; set; } = ClampDuration(holdDuration);
    public static double ClampDuration(double duration) =>
        VideoProjectLimits.Clamp(duration, (MinHoldDuration, MaxHoldDuration), DefaultDuration);
    public double CompositionWidth() => HoldDuration;
}
