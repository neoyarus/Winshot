using Vortice.MediaFoundation;

namespace Winshot;

public readonly record struct VideoExportEncodingPlan(int Width, int Height, int Fps, int VideoBitrate,
    VideoQuality Quality, bool SupportsSizeEstimate)
{
    public readonly record struct Source(Size Size, double AverageBitrate, Guid? Codec, double NominalFPS,
        double MinimumFrameDuration, double FrameDuration = double.NaN)
    {
        public double EffectiveFrameDuration => Usable(FrameDuration) ? FrameDuration :
            Usable(MinimumFrameDuration) ? MinimumFrameDuration : Usable(1 / NominalFPS) ? 1 / NominalFPS : 1d / 30;
    }

    public static VideoExportEncodingPlan? Make(Source source, double scale, VideoQuality quality,
        double sourceDuration, double outputDuration)
    {
        if (!(source.Size.Width is >= 2 and <= 32768 && source.Size.Height is >= 2 and <= 32768) ||
            !(scale > 0 && scale <= 1) || !(sourceDuration > 0 && outputDuration > 0) ||
            !double.IsFinite(sourceDuration) || !double.IsFinite(outputDuration)) return null;
        int width = VideoSceneGeometry.EvenDimension(source.Size.Width * scale);
        int height = VideoSceneGeometry.EvenDimension(source.Size.Height * scale);
        int fps = Math.Clamp((int)Math.Round(1 / source.EffectiveFrameDuration, MidpointRounding.AwayFromZero), 1, 240);
        var (floor, cap, ratio, budget) = quality switch
        {
            VideoQuality.Low => (64_000, 12_000_000, 0.5, 0.12),
            VideoQuality.Medium => (128_000, 30_000_000, 0.8, 0.22),
            _ => (256_000, 80_000_000, 1d, 0.40)
        };
        double target = (double)width * height * fps * budget;
        bool comparable = source.Codec == VideoFormatGuids.H264 && double.IsFinite(source.AverageBitrate) &&
            source.AverageBitrate > 0 && source.NominalFPS * source.MinimumFrameDuration is >= 0.9 and <= 1.1;
        if (comparable)
        {
            double area = (double)width * height / (source.Size.Width * source.Size.Height);
            target = Math.Min(target, source.AverageBitrate * ratio * Math.Pow(area, 0.75) *
                Math.Clamp(sourceDuration / outputDuration, 1, 10));
        }
        return new(width, height, fps, (int)Math.Round(Math.Clamp(target, floor, cap), MidpointRounding.AwayFromZero),
            quality, comparable && quality != VideoQuality.High);
    }

    public long? EstimatedBytes(double duration, int audioTrackCount, int audioBitrate)
    {
        if (!SupportsSizeEstimate || !double.IsFinite(duration) || duration <= 0 || audioTrackCount < 0 || audioBitrate < 0)
            return null;
        double bytes = (VideoBitrate + (double)audioTrackCount * audioBitrate) * duration / 8 * 1.03 + 16384;
        return bytes > 0 && bytes < long.MaxValue ? (long)Math.Ceiling(bytes) : null;
    }

    private static bool Usable(double period) => period is >= 0.001 and <= 1;

    internal static double RepresentativeDuration(IEnumerable<double> intervals, double nominalRate)
    {
        var values = intervals.Where(Usable).Order().ToArray();
        if (values.Length == 0) return Usable(1 / nominalRate) ? 1 / nominalRate : 1d / 30;
        int required = Math.Max(3, (int)Math.Ceiling(values.Length * 0.05));
        double selected = values[values.Length / 2];
        for (int start = 0; start < values.Length;)
        {
            int end = start + 1;
            while (end < values.Length && values[end] <= values[start] * 1.01) end++;
            if (end - start >= required) { selected = values[start + (end - start) / 2]; break; }
            start = end;
        }
        int[] rates = [1, 5, 10, 12, 15, 20, 24, 25, 30, 48, 50, 60, 90, 100, 120, 240];
        foreach (int rate in rates)
            if (Math.Abs(selected * rate - 1) < 0.0002) return 1d / rate;
        int[] ntsc = [24000, 30000, 60000, 120000];
        foreach (int rate in ntsc)
            if (Math.Abs(selected * rate / 1001 - 1) < 0.0002) return 1001d / rate;
        return selected;
    }
}
