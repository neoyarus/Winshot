namespace Winshot;

public sealed class EffectsCompositionInstruction
{
    public readonly record struct TimeMapEntry(double CompStart, double CompEnd, double SourceStart, double Factor);

    public readonly record struct TextSnapshot(Guid Id, double StartTime, double EndTime,
        Rect Rect, double FadeIn, double FadeOut, VideoTextRasterizer.Spec Spec)
    {
        public double Opacity(double time) => VideoEffectTiming.Opacity(time, StartTime, EndTime, FadeIn, FadeOut);
    }

    public VideoCompositionBuilder.Result Processed { get; }
    public VideoTimelineMapping Timeline => Processed.TimeMap;
    public VideoSceneSnapshot Scene { get; }
    public IReadOnlyList<VideoCensorSnapshot> Censors { get; }
    public IReadOnlyList<TextSnapshot> Texts { get; }
    public double FrameDuration { get; }

    public EffectsCompositionInstruction(VideoCompositionBuilder.Result processed, VideoSceneSnapshot scene,
        IEnumerable<VideoCensorSnapshot> censors, IEnumerable<TextSnapshot> texts, double frameDuration)
    {
        Processed = processed;
        Scene = scene;
        Censors = Array.AsReadOnly(censors.ToArray());
        Texts = Array.AsReadOnly(texts.ToArray());
        FrameDuration = frameDuration is >= 0.001 and <= 1 ? frameDuration : 1d / 30;
    }
}

/// <summary>Decoders that outlive one compositor: the Studio preview keeps them across rebuilds, so an
/// effect change re-renders from the decoded frame instead of reopening the file and seeking again.
/// Confined to the same serial consumer as the compositors that use it.</summary>
public sealed class StudioFrameReaderPool : IDisposable
{
    private readonly Dictionary<string, StudioFrameReader> readers = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, double> durations = new(StringComparer.OrdinalIgnoreCase);

    internal StudioFrameReader Reader(string path)
    {
        if (!readers.TryGetValue(path, out var reader)) readers[path] = reader = new StudioFrameReader(path);
        return reader;
    }

    internal double Duration(string path)
    {
        if (!durations.TryGetValue(path, out double duration))
            durations[path] = duration = StudioMedia.ReadMetadata(path, inspectCadence: false).Duration;
        return duration;
    }

    public void Dispose()
    {
        foreach (var reader in readers.Values) reader.Dispose();
        readers.Clear();
    }
}

/// <summary>A renderer and seek cache confined to one serial consumer.</summary>
public sealed class EffectsVideoCompositor : IDisposable
{
    private readonly VideoSourceSnapshot lease;
    private readonly StudioFrameReaderPool readers;
    private readonly bool ownsReaders;
    private readonly StudioFrameReader content;
    private readonly StudioFrameReader? camera;
    private readonly VideoSceneRenderer renderer;
    private readonly double? cameraDuration;
    private readonly EffectsCompositionInstruction instruction;

    /// <param name="sharedReaders">Decoders to borrow (not disposed with this compositor); null opens its own.</param>
    public EffectsVideoCompositor(EffectsCompositionInstruction instruction, StudioFrameReaderPool? sharedReaders = null)
    {
        this.instruction = instruction;
        ownsReaders = sharedReaders is null;
        readers = sharedReaders ?? new StudioFrameReaderPool();
        lease = instruction.Processed.Source.Snapshot.Retain();
        try
        {
            content = readers.Reader(lease.MediaURL);
            if (instruction.Processed.CameraTrack is { } path && instruction.Scene.Webcam?.Style.Show == true)
            {
                try
                {
                    cameraDuration = readers.Duration(path);
                    camera = readers.Reader(path);
                }
                catch (Exception e) when (e is IOException or SharpGen.Runtime.SharpGenException)
                {
                    Log.Warn($"Studio could not open the webcam track: {e.Message}");
                }
            }
            renderer = new VideoSceneRenderer(instruction.Scene);
        }
        catch
        {
            if (ownsReaders) readers.Dispose();
            lease.Dispose();
            throw;
        }
    }

    public BitmapSource Render(double compositionTime, CancellationToken cancellationToken = default)
    {
        var entry = instruction.Timeline.EntryAt(compositionTime);
        double time = instruction.Timeline.SourceTime(compositionTime);
        // An exclusive range endpoint may land on the first discarded frame.
        double sourceEnd = entry.SourceStart + (entry.CompEnd - entry.CompStart) * entry.Factor;
        if (entry.Factor > 0 && time >= sourceEnd) time = Math.Max(entry.SourceStart, sourceEnd - 1d / StudioMedia.TicksPerSecond);
        var frame = content.Frame(time, cancellationToken);
        BitmapSource? webcam = cameraDuration is double duration && time < duration
            ? camera?.Frame(time, cancellationToken) : null;
        cancellationToken.ThrowIfCancellationRequested();
        return renderer.Render(frame, time, instruction.Censors, instruction.Texts, webcam);
    }

    public void Dispose()
    {
        renderer.Dispose();
        if (ownsReaders) readers.Dispose();
        lease.Dispose();
    }
}
