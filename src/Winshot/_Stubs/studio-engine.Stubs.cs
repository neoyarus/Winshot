namespace Winshot;

// STUB(recording)
public enum VideoQuality { Low, Medium, High }
public readonly record struct RecordingFrameDuration(long Value, int Timescale)
{
    public double Seconds => Timescale > 0 ? (double)Value / Timescale : double.NaN;
}
public static class VideoFrameCadence
{
    public static RecordingFrameDuration? ReadDeclaredDuration(string url) => null;
    internal static void WriteDeclaredDuration(string url, RecordingFrameDuration duration) { }
}
public readonly record struct RecordingVideoFrame(BitmapSource Image, long PresentationTime, long Duration);
public static class GIFExporter
{
    public sealed record Request(Func<CancellationToken, IEnumerable<RecordingVideoFrame>> Frames,
        TimeSpan Duration, RecordingFrameDuration FrameDuration, string OutputURL, IDisposable? SourceLease = null);
    public static Task Export(Request request, CancellationToken cancellation = default, Action<double>? progress = null) =>
        throw new NotImplementedException();
}

// STUB(services)
public sealed class AtomicMediaSave : IDisposable
{
    public AtomicMediaSave(string destinationURL) => throw new NotImplementedException();
    public string StagingURL => throw new NotImplementedException();
    public void Commit(bool overwritingExisting = true, Action? beforePublish = null) => throw new NotImplementedException();
    public void Dispose() { }
}

// STUB(studio-ui)
public sealed class VideoEditorDocument
{
    public VideoProject Project => throw new NotImplementedException();
    public VideoSourceSnapshot Source => throw new NotImplementedException();
    public Size ContentSize => throw new NotImplementedException();
    public CursorRecording? Recording => null;
    public string? ProjectDirectory => null;
    public string? CameraUrl => null;
    public CameraPlacementTrack? CameraPlacement => null;
    public double Duration => 0;
    public long FileSize => 0;
    public VideoExportEncodingPlan.Source? EncodingSource => null;
    public int AudioTrackCount => 0;
    public Guid Observe(Action<VideoEditChange> handler) => Guid.Empty;
    public void RemoveObserver(Guid id) { }
}

[Flags]
public enum VideoEditChange { Timing = 1, Render = 2, Segments = 4 }
