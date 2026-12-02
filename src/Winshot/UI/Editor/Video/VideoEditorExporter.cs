namespace Winshot;

public enum VideoExportFormat { Mp4, Gif }

public record struct VideoExportSettings()
{
    public VideoExportFormat Format { get; set; }
    public double Scale { get; set; } = 1;
    public VideoQuality Quality { get; set; } = VideoQuality.High;
    public int GifFPS { get; set; } = 15;
    public const string ScaleKey = "lastExportScale";
    public const string QualityKey = "lastExportQuality";
    public const string GifFPSKey = "gifExportFPS";
    public const string FormatKey = "videoEditorExportFormat";

    public static VideoExportSettings Load()
    {
        var settings = new VideoExportSettings();
        double scale = Defaults.Double(ScaleKey);
        if (scale is > 0 and <= 1) settings.Scale = scale;
        string? quality = Defaults.String(QualityKey);
        if (Enum.TryParse<VideoQuality>(quality, ignoreCase: true, out var q) && Enum.IsDefined(q)) settings.Quality = q;
        string? format = Defaults.String(FormatKey);
        if (Enum.TryParse<VideoExportFormat>(format, ignoreCase: true, out var f) && Enum.IsDefined(f)) settings.Format = f;
        int fps = Defaults.Integer(GifFPSKey);
        if (fps != 0) settings.GifFPS = Math.Clamp(fps, 5, 30);
        return settings;
    }

    public readonly void Save()
    {
        Defaults.Set(ScaleKey, Scale);
        Defaults.Set(QualityKey, Quality.ToString().ToLowerInvariant());
        Defaults.Set(FormatKey, Format.ToString().ToLowerInvariant());
        Defaults.Set(GifFPSKey, GifFPS);
    }
}

/// <summary>Prepare jobs on the editor thread; render immutable project snapshots on their own worker.</summary>
public sealed class VideoEditorExporter(VideoRenderPlanner planner)
{
    public VideoEditorExporter(VideoEditorDocument document) : this(new VideoRenderPlanner(document)) { }

    public bool NeedsRender(VideoProject project, VideoExportSettings settings) =>
        settings.Format == VideoExportFormat.Gif || settings.Scale < 0.999 || settings.Quality != VideoQuality.High ||
        project.HasEdits || planner.CursorIsEditable || planner.HasCamera || planner.OverlaysAreEditable && planner.HasKeystrokes;

    public Size? OutputSize(VideoProject project, VideoExportSettings settings) => planner.Layout(project, settings.Scale)?.CanvasSize;
    public Size? NativeCanvasSize(VideoProject project) => planner.Layout(project)?.CanvasSize;

    public VideoExportJob Mp4Job(VideoProject project, VideoExportSettings settings)
    {
        var copy = Copy(project);
        var size = OutputSize(copy, settings) ?? throw InvalidSetup();
        var plan = EncodingPlan(copy, settings, size) ?? throw InvalidSetup();
        return new VideoExportJob(planner.Source.Snapshot, (lease, destination, cancellation, progress) =>
        {
            var processed = planner.Processed(copy, copy.TrimStart, copy.TrimEnd, !copy.Muted);
            processed = processed with { Source = processed.Source with { Snapshot = lease } };
            var composition = planner.VideoComposition(copy, processed, new(settings.Scale, ExactPointer: true),
                cancellationToken: cancellation);
            MediaExportPump.Run(composition, plan, destination, cancellation, progress);
        });
    }

    public VideoExportJob GifJob(VideoProject project, VideoExportSettings settings)
    {
        var copy = Copy(project);
        return new VideoExportJob(planner.Source.Snapshot, (lease, destination, cancellation, progress) =>
        {
            var processed = planner.Processed(copy, copy.TrimStart, copy.TrimEnd, false);
            int fps = Math.Clamp(settings.GifFPS, 5, 30);
            processed = processed with { Source = processed.Source with { Snapshot = lease } };
            var composition = planner.VideoComposition(copy, processed, new(settings.Scale, ExactPointer: true),
                1d / fps, cancellation);
            using var source = new VideoProcessedFrameSource(composition);
            GIFExporter.Export(new GIFExporter.Request(source.ReadRecordingFrames, TimeSpan.FromSeconds(source.Duration),
                new RecordingFrameDuration(1, fps), destination), cancellation, value => progress?.Report(value * 0.99)).GetAwaiter().GetResult();
        });
    }

    public VideoExportJob SaveJob(VideoProject project, VideoExportSettings settings)
    {
        if (settings.Format == VideoExportFormat.Gif) return GifJob(project, settings);
        if (NeedsRender(project, settings) || !Path.GetExtension(planner.Source.Asset).Equals(".mp4", StringComparison.OrdinalIgnoreCase))
            return Mp4Job(project, settings);
        return new VideoExportJob(planner.Source.Snapshot, (lease, destination, cancellation, progress) =>
        {
            using var original = File.OpenRead(lease.MediaURL);
            using var file = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            byte[] buffer = new byte[1024 * 1024];
            int count;
            while ((count = original.Read(buffer)) > 0)
            {
                cancellation.ThrowIfCancellationRequested();
                file.Write(buffer, 0, count);
                progress?.Report((double)original.Position / original.Length * 0.99);
            }
            file.Flush(flushToDisk: true);
        });
    }

    private VideoExportEncodingPlan? EncodingPlan(VideoProject project, VideoExportSettings settings, Size canvas)
    {
        var periods = VideoRenderPlanner.Pieces(project, project.TrimStart, project.TrimEnd);
        var source = planner.Source.EncodingSource ?? new VideoExportEncodingPlan.Source(canvas, 0, null,
            1 / planner.Source.FrameDuration, planner.Source.FrameDuration);
        return VideoExportEncodingPlan.Make(source with { Size = canvas }, 1, settings.Quality,
            Math.Max(0.001, periods.Sum(p => p.SourceDuration)), periods.Sum(p => p.CompositionDuration));
    }

    public long? EstimatedBytes(VideoProject project, VideoExportSettings settings)
    {
        if (settings.Format != VideoExportFormat.Mp4 || settings.Quality == VideoQuality.High ||
            OutputSize(project, settings) is not Size canvas) return null;
        return EncodingPlan(project, settings, canvas)?.EstimatedBytes(VideoRenderPlanner.OutputDuration(project),
            project.Muted ? 0 : planner.Source.AudioTrackCount, MediaExportPump.AudioBitrate);
    }

    public static string CaptionsSrt(VideoProject project)
    {
        var pieces = VideoRenderPlanner.Pieces(project, project.TrimStart, project.TrimEnd);
        var entries = new List<EffectsCompositionInstruction.TimeMapEntry>();
        double clock = 0;
        foreach (var piece in pieces)
        {
            entries.Add(new(clock, clock + piece.CompositionDuration, piece.SrcStart, piece.Factor));
            clock += piece.CompositionDuration;
        }
        var timeline = new VideoTimelineMapping(entries);
        return CaptionTimeline.Srt(project.Captions, timeline.CompositionTime);
    }

    private static VideoProject Copy(VideoProject project) => project.Copy() ?? throw InvalidSetup();
    private static InvalidOperationException InvalidSetup() => new(L("The video could not be prepared for export."));
}

/// <summary>
/// Recording-area GIFExporter consumes this source once, in presentation order. Read returns
/// frozen top-left Bgr32 frames, explicit output-clock seconds, and null after the last frame.
/// Have GIFEncoder finish the final hold at Duration, including a partial last cadence tick.
/// </summary>
public sealed class VideoProcessedFrameSource : IDisposable
{
    public readonly record struct Frame(BitmapSource Image, double Time, double Duration);
    private readonly EffectsCompositionInstruction instruction;
    private EffectsVideoCompositor? compositor;
    private long index;

    public VideoProcessedFrameSource(EffectsCompositionInstruction instruction) => this.instruction = instruction;
    public double Duration => instruction.Processed.Duration;
    public double FrameDuration => instruction.FrameDuration;
    public Size Size => instruction.Scene.Layout.CanvasSize;

    public Frame? Read(CancellationToken cancellationToken = default)
    {
        double time = index * FrameDuration;
        if (time >= Duration - 1e-9) return null;
        cancellationToken.ThrowIfCancellationRequested();
        compositor ??= new EffectsVideoCompositor(instruction);
        var image = compositor.Render(time, cancellationToken);
        index++;
        return new Frame(image, time, Math.Min(FrameDuration, Duration - time));
    }

    public IEnumerable<RecordingVideoFrame> ReadRecordingFrames(CancellationToken cancellationToken)
    {
        while (Read(cancellationToken) is Frame frame)
            yield return new RecordingVideoFrame(frame.Image, StudioMedia.Ticks(frame.Time), StudioMedia.Ticks(frame.Duration));
    }

    public void Dispose() => compositor?.Dispose();
}
