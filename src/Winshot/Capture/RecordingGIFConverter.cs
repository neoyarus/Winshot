namespace Winshot;

public static class RecordingGIFConverter
{
    public static Task Convert(string source, string output, int fps, double scale,
        CancellationToken cancellation = default, Action<double>? progress = null) =>
        Convert(source, output, fps, scale, cancellation.ThrowIfCancellationRequested,
            request => GIFExporter.Export(request, cancellation, progress));

    public static Task Convert(string source, string output, int fps, double scale,
        MediaExportCancellation cancellation, Action<double>? progress = null) =>
        Convert(source, output, fps, scale, cancellation.Check, request => GIFExporter.Export(request, cancellation, progress));

    private static async Task Convert(string source, string output, int fps, double scale, Action check,
        Func<GIFExporter.Request, Task> export)
    {
        check();
        if (Path.GetFullPath(source).Equals(Path.GetFullPath(output), StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException(L("The recording cannot be prepared for GIF export."));
        var duration = await Task.Run(() =>
        {
            using var reader = new RecordingMediaReader(source);
            return TimeSpan.FromTicks(reader.Duration);
        }).ConfigureAwait(false);
        check();
        var cadence = new RecordingFrameDuration(1, Math.Clamp(fps, 5, 30));
        var request = new GIFExporter.Request(token => Frames(source, cadence,
            double.IsFinite(scale) ? Math.Clamp(scale, .1, 1) : 1, token), duration, cadence, output);
        await export(request).ConfigureAwait(false);
    }

    private static IEnumerable<RecordingVideoFrame> Frames(string source, RecordingFrameDuration cadence, double scale, CancellationToken token)
    {
        using var reader = new RecordingMediaReader(source);
        reader.SelectVideo(compressed: false);
        bool rotated = reader.Rotation is 90 or 270;
        int width = Math.Max(2, SafeNumerics.Int((rotated ? reader.Height : reader.Width) * scale));
        int height = Math.Max(2, SafeNumerics.Int((rotated ? reader.Width : reader.Height) * scale));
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
            if (scaled is null)
            {
                var image = frame.Image;
                if (reader.Rotation is 90 or 180 or 270)
                {
                    var upright = new TransformedBitmap(image, new RotateTransform(reader.Rotation));
                    upright.Freeze();
                    image = upright;
                }
                scaled = RecordingMediaReader.Scale(image, width, height);
            }
            yield return new RecordingVideoFrame(scaled, time, SampleBufferTiming.Ticks(cadence.Seconds));
        }
    }
}
