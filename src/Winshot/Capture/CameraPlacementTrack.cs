using System.Text.Json.Serialization;

namespace Winshot;

public sealed class CameraPlacementTrack
{
    public const string Filename = "camera-placement.json";
    public const int MaxSamples = 50_000;
    public const double InterpolationGap = 0.25;

    public readonly record struct Sample(
        [property: JsonPropertyName("t")] double Time,
        [property: JsonPropertyName("x")] double CenterX,
        [property: JsonPropertyName("y")] double CenterY,
        [property: JsonPropertyName("s")] double Size)
    {
        [JsonIgnore]
        public bool IsValid => double.IsFinite(Time) && Time >= 0 && double.IsFinite(CenterX) &&
            double.IsFinite(CenterY) && double.IsFinite(Size) && Size > 0;
        [JsonIgnore]
        public Sample Sanitized => new(Time, Math.Clamp(CenterX, 0, 1), Math.Clamp(CenterY, 0, 1), Math.Clamp(Size, 0.01, 1));

        // Both frame and bounds use the Windows top-left origin.
        public static Sample? Normalized(Rect frame, Rect bounds, double time)
        {
            if (!(bounds.Width > 0 && bounds.Height > 0)) return null;
            var sample = new Sample(time, (frame.X + frame.Width / 2 - bounds.X) / bounds.Width,
                (frame.Y + frame.Height / 2 - bounds.Y) / bounds.Height, frame.Width / Math.Min(bounds.Width, bounds.Height));
            return sample.IsValid ? sample : null;
        }
    }

    public IReadOnlyList<Sample> Samples { get; }
    public bool IsEmpty => Samples.Count == 0;
    public CameraPlacementTrack(IEnumerable<Sample> samples) => Samples = Array.AsReadOnly(samples.Where(s => s.IsValid)
        .GroupBy(s => s.Time).OrderBy(g => g.Key).Take(MaxSamples).Select(g => g.Last().Sanitized).ToArray());

    public Sample? SampleAt(double time)
    {
        if (Samples.Count == 0) return null;
        if (!double.IsFinite(time) || time <= Samples[0].Time) return Samples[0];
        int low = 0, high = Samples.Count - 1;
        while (low < high)
        {
            int mid = (low + high + 1) / 2;
            if (Samples[mid].Time <= time) low = mid;
            else high = mid - 1;
        }
        var a = Samples[low];
        if (low + 1 == Samples.Count) return a;
        var b = Samples[low + 1];
        double span = b.Time - a.Time;
        if (span > InterpolationGap) return a;
        double k = (time - a.Time) / span;
        return new(time, a.CenterX + (b.CenterX - a.CenterX) * k, a.CenterY + (b.CenterY - a.CenterY) * k,
            a.Size + (b.Size - a.Size) * k);
    }

    public byte[] Encoded() => JsonSerializer.SerializeToUtf8Bytes(Samples, JsonOptions.Lenient);

    public static CameraPlacementTrack? Decode(byte[] data)
    {
        try
        {
            using var json = JsonDocument.Parse(data);
            if (json.RootElement.ValueKind != JsonValueKind.Array) return null;
            var samples = json.RootElement.EnumerateArray().Where(e => e.ValueKind == JsonValueKind.Object)
                .Select(e => new Sample(StudioProjectJson.Read(e, "t", 0d), StudioProjectJson.Read(e, "x", 0.5),
                    StudioProjectJson.Read(e, "y", 0.5), StudioProjectJson.Read(e, "s", 0.2)));
            var result = new CameraPlacementTrack(samples);
            return result.IsEmpty ? null : result;
        }
        catch (JsonException) { return null; }
    }

    public static CameraPlacementTrack? Load(string url)
    {
        try { return Decode(File.ReadAllBytes(url)); }
        catch (IOException) { return null; }
        catch (UnauthorizedAccessException) { return null; }
    }
}
