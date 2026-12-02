namespace Winshot;

public readonly record struct RecordingFrameDuration(long Value, int Timescale)
{
    public double Seconds => Timescale > 0 ? (double)Value / Timescale : double.NaN;
}

public static partial class VideoFrameCadence
{
    private const string SoftwarePrefix = "macshot; frame-duration=";
    private static readonly int[] WholeRates = [1, 5, 10, 12, 15, 20, 24, 25, 30, 48, 50, 60, 90, 100, 120, 240];
    private static readonly int[] FractionalRates = [24000, 30000, 60000, 120000];
    public const int CaptureTimeScale = 60000;

    public static bool IsUsable(RecordingFrameDuration duration) => duration.Seconds is >= .001 and <= 1;

    public static string? Metadata(RecordingFrameDuration duration) =>
        IsUsable(duration) ? FormattableString.Invariant($"{SoftwarePrefix}{duration.Value}/{duration.Timescale}") : null;

    public static RecordingFrameDuration? DeclaredDuration(IEnumerable<string> software)
    {
        foreach (var text in software)
        {
            if (text.Length > 96 || !text.StartsWith(SoftwarePrefix, StringComparison.Ordinal)) continue;
            var parts = text[SoftwarePrefix.Length..].Split('/');
            if (parts.Length != 2 || !long.TryParse(parts[0], out var value) || !int.TryParse(parts[1], out var scale)) continue;
            var duration = new RecordingFrameDuration(value, scale);
            if (IsUsable(duration)) return duration;
        }
        return null;
    }

    public static RecordingFrameDuration Duration(RecordingFrameDuration minimum, double nominalRate)
    {
        if (IsUsable(minimum)) return minimum;
        if (!double.IsFinite(nominalRate) || nominalRate is <= 0 or > 1000) return new(1, 30);
        foreach (var rate in FractionalRates)
            if (Math.Abs(nominalRate - rate / 1001d) < .0002) return new(1001, rate);
        var ticks = 1e9 / nominalRate;
        return ticks < long.MaxValue ? new((long)Math.Round(ticks), 1_000_000_000) : new(1, 30);
    }

    public static RecordingFrameDuration RepresentativeDuration(IEnumerable<RecordingFrameDuration> intervals,
        RecordingFrameDuration minimum, double nominalRate)
    {
        var samples = intervals.Where(IsUsable).OrderBy(d => d.Seconds).ToArray();
        if (samples.Length == 0) return Duration(minimum, nominalRate);
        int required = Math.Max(3, (int)Math.Ceiling(samples.Length * .05));
        for (int start = 0; start < samples.Length;)
        {
            int end = start + 1;
            while (end < samples.Length && samples[end].Seconds <= samples[start].Seconds * 1.01) ++end;
            if (end - start >= required) return Normalize(samples[start + (end - start) / 2]);
            start = end;
        }
        return Normalize(samples[samples.Length / 2]);
    }

    public static int MediaTimeScale(RecordingFrameDuration frameDuration, double duration)
    {
        var seconds = double.IsFinite(duration) && duration > 0 ? duration : 1;
        long ceiling = (long)Math.Clamp(Math.Floor(int.MaxValue / seconds), 1, 120_000);
        if (frameDuration.Value <= 0 || frameDuration.Timescale <= 0) return (int)ceiling;
        long a = frameDuration.Value, b = frameDuration.Timescale;
        while (b != 0) (a, b) = (b, a % b);
        long denominator = frameDuration.Timescale / a;
        return (int)(denominator <= ceiling ? ceiling / denominator * denominator : ceiling);
    }

    private static RecordingFrameDuration Normalize(RecordingFrameDuration duration)
    {
        foreach (var rate in WholeRates)
            if (Math.Abs(duration.Seconds * rate - 1) < .0002) return new(1, rate);
        foreach (var rate in FractionalRates)
            if (Math.Abs(duration.Seconds * rate / 1001 - 1) < .0002) return new(1001, rate);
        return duration;
    }
}
