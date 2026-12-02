namespace Winshot;

public sealed class VideoCensorSegment(double startTime, double endTime, Rect? rect = null,
    VideoCensorStyle style = VideoCensorStyle.Blur, double fadeIn = 0, double fadeOut = 0, Guid? id = null)
{
    public const double MinDuration = 0.3;
    public const double DefaultFade = 0;
    public const double PixelateBlockSize = 20;
    public const double BlurRadius = 30;
    public VideoCensorSegment() : this(0, 0) { }
    public Guid Id { get; set; } = id ?? Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public Rect Rect { get; set; } = ClampedRect(rect ?? new Rect(0.35, 0.35, 0.3, 0.3));
    public VideoCensorStyle Style { get; set; } = style;
    public double FadeIn { get; set; } = fadeIn;
    public double FadeOut { get; set; } = fadeOut;
    public double Duration => Math.Max(0, EndTime - StartTime);
    public double EffectiveFadeIn => VideoEffectTiming.EffectiveFade(FadeIn, Duration);
    public double EffectiveFadeOut => VideoEffectTiming.EffectiveFade(FadeOut, Duration);
    public double Opacity(double time) => VideoEffectTiming.Opacity(time, StartTime, EndTime, FadeIn, FadeOut);
    public static Rect ClampedRect(Rect rect) => VideoProjectLimits.NormalizedRect(rect, 0.02);
    public static double AutoFade(double duration) => DefaultFade;
    public bool Overlaps(double startTime, double endTime) => StartTime < endTime && EndTime > startTime;
}

public enum VideoCensorStyle { Solid, Pixelate, Blur }
