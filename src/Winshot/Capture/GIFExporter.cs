namespace Winshot;

public static class GIFExporter
{
    /// <summary>Frames from the processed timeline, in presentation order and relative to zero.</summary>
    public sealed record Request(Func<CancellationToken, IEnumerable<RecordingVideoFrame>> Frames,
        TimeSpan Duration, RecordingFrameDuration FrameDuration, string OutputURL, IDisposable? SourceLease = null);

    public static Task Export(Request request, CancellationToken cancellation = default, Action<double>? progress = null) =>
        Export(request, cancellation, cancellation.ThrowIfCancellationRequested, null, progress);

    public static Task Export(Request request, MediaExportCancellation cancellation, Action<double>? progress = null) =>
        Export(request, default, cancellation.Check, cancellation.BeginPublication, progress);

    private static Task Export(Request request, CancellationToken cancellation, Action check,
        Action? beforePublish, Action<double>? progress) =>
        Task.Run(() =>
        {
            using var lease = request.SourceLease;
            check();
            if (request.Duration <= TimeSpan.Zero || !VideoFrameCadence.IsUsable(request.FrameDuration) ||
                request.FrameDuration.Seconds < 1d / 30)
                throw new ArgumentException(L("The recording cannot be prepared for GIF export."));

            RecordingMediaOutput.Publish(request.OutputURL, ".gif", cancellation, staging =>
            {
                using var encoder = new GIFEncoder(staging);
                int lastPercent = -1;
                foreach (var frame in request.Frames(cancellation))
                {
                    check();
                    var time = TimeSpan.FromTicks(frame.PresentationTime).TotalSeconds;
                    encoder.AddFrame(frame.Image, time);
                    int percent = (int)Math.Clamp(time / request.Duration.TotalSeconds * 100, 0, 99);
                    if (percent == lastPercent) continue;
                    lastPercent = percent;
                    progress?.Invoke(percent / 100d);
                }
                encoder.Finish(request.Duration.TotalSeconds);
                check();
            }, beforePublish: beforePublish);
            progress?.Invoke(1);
        });
}

internal static class RecordingMediaOutput
{
    internal static void Publish(string destination, string extension, CancellationToken cancellation, Action<string> write,
        bool overwrite = true, Action? beforePublish = null)
    {
        cancellation.ThrowIfCancellationRequested();
        string directory = Path.GetDirectoryName(Path.GetFullPath(destination))!;
        string staging = Path.Combine(directory, $".winshot-{Guid.NewGuid():N}{extension}");
        try
        {
            write(staging);
            cancellation.ThrowIfCancellationRequested();
            beforePublish?.Invoke();
            if (overwrite) AtomicFile.Publish(staging, destination);
            else File.Move(staging, destination);
        }
        finally
        {
            try { File.Delete(staging); }
            catch (IOException ex) { Log.Warn(ex.Message); }
        }
    }
}
