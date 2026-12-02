namespace Winshot;

public sealed class VideoTextSegment(double startTime, double endTime, Rect? rect = null,
    string? text = null, double fontSize = 48, bool bold = true, bool italic = false, string fontFamily = "System",
    VideoRGBA? textColor = null, VideoTextSegment.BackgroundStyle bgStyle = VideoTextSegment.BackgroundStyle.Rounded,
    VideoRGBA? bgColor = null, bool outlineEnabled = false, VideoRGBA? outlineColor = null, double outlineWidth = 2,
    VideoTextAlignment alignment = VideoTextAlignment.Center, double fadeIn = VideoTextSegment.DefaultFade,
    double fadeOut = VideoTextSegment.DefaultFade, Guid? id = null)
{
    public enum BackgroundStyle { None, Solid, Rounded }
    public const double MinDuration = 0.3;
    public const double DefaultFade = 0.25;
    private const string LastStyleKey = "videoTextLastUsedStyle";
    private static readonly object StyleLock = new();
    private static RememberedStyle? cachedStyle;
    private static CancellationTokenSource? pendingStyleWrite;

    public VideoTextSegment() : this(0, 0) { }
    public Guid Id { get; set; } = id ?? Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public Rect Rect { get; set; } = ClampedRect(rect ?? new Rect(0.1, 0.78, 0.8, 0.14));
    public string Text { get; set; } = text ?? L("Text");
    public double FontSize { get; set; } = fontSize;
    public bool Bold { get; set; } = bold;
    public bool Italic { get; set; } = italic;
    public string FontFamily { get; set; } = fontFamily;
    public VideoRGBA TextColor { get; set; } = textColor ?? VideoRGBA.White;
    public BackgroundStyle BgStyle { get; set; } = bgStyle;
    public VideoRGBA BgColor { get; set; } = bgColor ?? VideoRGBA.BlackTransparent;
    public bool OutlineEnabled { get; set; } = outlineEnabled;
    public VideoRGBA OutlineColor { get; set; } = outlineColor ?? VideoRGBA.Black;
    public double OutlineWidth { get; set; } = outlineWidth;
    public VideoTextAlignment Alignment { get; set; } = alignment;
    public double FadeIn { get; set; } = fadeIn;
    public double FadeOut { get; set; } = fadeOut;
    public double Duration => Math.Max(0, EndTime - StartTime);
    public double EffectiveFadeIn => VideoEffectTiming.EffectiveFade(FadeIn, Duration);
    public double EffectiveFadeOut => VideoEffectTiming.EffectiveFade(FadeOut, Duration);
    public double Opacity(double time) => VideoEffectTiming.Opacity(time, StartTime, EndTime, FadeIn, FadeOut);
    public static Rect ClampedRect(Rect rect) => VideoProjectLimits.NormalizedRect(rect, 0.04);
    public static double AutoFade(double duration) => Math.Min(DefaultFade, Math.Max(0.05, duration * 0.2));

    internal sealed record RememberedStyle
    {
        public double FontSize { get; init; } = 48;
        public bool Bold { get; init; } = true;
        public bool Italic { get; init; }
        public string FontFamily { get; init; } = "System";
        public VideoRGBA TextColor { get; init; } = VideoRGBA.White;
        public BackgroundStyle BgStyle { get; init; } = BackgroundStyle.Rounded;
        public VideoRGBA BgColor { get; init; } = VideoRGBA.BlackTransparent;
        public bool OutlineEnabled { get; init; }
        public VideoRGBA OutlineColor { get; init; } = VideoRGBA.Black;
        public double OutlineWidth { get; init; } = 2;
        public VideoTextAlignment Alignment { get; init; } = VideoTextAlignment.Center;
    }

    public static VideoTextSegment WithLastUsedStyle(double startTime, double endTime)
    {
        RememberedStyle? style;
        lock (StyleLock)
        {
            if (cachedStyle is null && Defaults.Data(LastStyleKey) is { } data)
            {
                try
                {
                    cachedStyle = JsonSerializer.Deserialize<RememberedStyle>(data, StudioProjectJson.Options);
                    if (cachedStyle is not null)
                    {
                        var encoded = JsonSerializer.SerializeToUtf8Bytes(cachedStyle, StudioProjectJson.Options);
                        if (!encoded.AsSpan().SequenceEqual(data)) Defaults.Set(LastStyleKey, encoded);
                    }
                }
                catch (JsonException) { }
            }
            style = cachedStyle;
        }
        return style is null ? new(startTime, endTime) : new(startTime, endTime,
            fontSize: style.FontSize, bold: style.Bold, italic: style.Italic, fontFamily: style.FontFamily,
            textColor: style.TextColor, bgStyle: style.BgStyle, bgColor: style.BgColor, outlineEnabled: style.OutlineEnabled,
            outlineColor: style.OutlineColor, outlineWidth: style.OutlineWidth, alignment: style.Alignment);
    }

    public void RememberStyle()
    {
        var style = new RememberedStyle
        {
            FontSize = FontSize, Bold = Bold, Italic = Italic, FontFamily = FontFamily,
            TextColor = TextColor, BgStyle = BgStyle, BgColor = BgColor, OutlineEnabled = OutlineEnabled,
            OutlineColor = OutlineColor, OutlineWidth = OutlineWidth, Alignment = Alignment
        };
        lock (StyleLock)
        {
            cachedStyle = style;
            pendingStyleWrite?.Cancel();
            pendingStyleWrite = new CancellationTokenSource();
            _ = WriteStyleAsync(style, pendingStyleWrite);
        }
    }

    private static async Task WriteStyleAsync(RememberedStyle style, CancellationTokenSource cancellation)
    {
        try
        {
            await Task.Delay(250, cancellation.Token).ConfigureAwait(false);
            lock (StyleLock)
            {
                if (!cancellation.IsCancellationRequested)
                    Defaults.Set(LastStyleKey, JsonSerializer.SerializeToUtf8Bytes(style, StudioProjectJson.Options));
            }
        }
        catch (OperationCanceledException) { }
        finally
        {
            lock (StyleLock)
            {
                if (pendingStyleWrite == cancellation) pendingStyleWrite = null;
                cancellation.Dispose();
            }
        }
    }
}

public enum VideoTextAlignment { Left, Center, Right }
