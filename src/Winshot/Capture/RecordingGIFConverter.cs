namespace Winshot;

public static class RecordingGIFConverter
{
    public static async Task Convert(string source, string output, int fps, double scale,
        CancellationToken cancellation = default, Action<double>? progress = null)
    {
        cancellation.ThrowIfCancellationRequested();
        if (Path.GetFullPath(source).Equals(Path.GetFullPath(output), StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException(L("The recording cannot be prepared for GIF export."));
        var duration = await Task.Run(() =>
        {
            using var reader = new RecordingMediaReader(source);
            return TimeSpan.FromTicks(reader.Duration);
        }, cancellation).ConfigureAwait(false);
        var cadence = new RecordingFrameDuration(1, Math.Clamp(fps, 5, 30));
        var request = new GIFExporter.Request(token => Frames(source, cadence,
            double.IsFinite(scale) ? Math.Clamp(scale, .1, 1) : 1, token), duration, cadence, output);
        await GIFExporter.Export(request, cancellation, progress).ConfigureAwait(false);
    }

    private static IEnumerable<RecordingVideoFrame> Frames(string source, RecordingFrameDuration cadence, double scale, CancellationToken token)
    {
        using var reader = new RecordingMediaReader(source);
        reader.SelectVideo(compressed: false);
        int width = Math.Max(2, SafeNumerics.Int(reader.Width * scale));
        int height = Math.Max(2, SafeNumerics.Int(reader.Height * scale));
        var next = reader.ReadVideo(token);
        if (next is null) yield break;
        RecordingVideoFrame frame = next.Value;
        BitmapSource? scaled = null;
        next = reader.ReadVideo(token);
        for (long index = 0; ; index++)
        {
            token.ThrowIfCancellationRequested();
            long time = SampleBufferTiming.Ticks(index * cadence.Seconds);
            if (time >= reader.Duration) yield break;
            while (next is { } candidate && candidate.PresentationTime <= time)
            {
                frame = candidate;
                scaled = null;
                next = reader.ReadVideo(token);
            }
            scaled ??= RecordingMediaReader.Scale(frame.Image, width, height);
            yield return new RecordingVideoFrame(scaled, time, SampleBufferTiming.Ticks(cadence.Seconds));
        }
    }
}
