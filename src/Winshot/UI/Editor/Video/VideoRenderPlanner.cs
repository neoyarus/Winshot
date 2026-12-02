namespace Winshot;

public sealed class VideoRenderPlanner
{
    public readonly record struct Options(double Scale = 1, bool SuspendCamera = false, bool ShowUncropped = false,
        Guid? HiddenTextID = null, bool ExactPointer = false)
    {
        public Options() : this(1) { }
    }

    private readonly PreparedVideoSource source;
    private readonly CursorRecording? recording;
    private readonly string? cameraPath;
    private readonly CameraPlacementTrack? cameraPlacement;
    private readonly string? directory;
    private readonly VideoSceneArtCache art = new();
    private readonly Lazy<VideoSceneBuilder.Assets> assets;
    private readonly object trackLock = new();
    private (double Smoothing, CursorTrack Track)? cachedTrack;

    public VideoRenderPlanner(PreparedVideoSource source, CursorRecording? recording = null,
        string? projectDirectory = null, string? cameraURL = null, CameraPlacementTrack? cameraPlacement = null)
    {
        this.source = source;
        this.recording = recording;
        directory = projectDirectory;
        cameraPath = cameraURL;
        this.cameraPlacement = cameraPlacement;
        assets = new(() => VideoSceneBuilder.MakeAssets(recording));
    }

    public VideoRenderPlanner(VideoEditorDocument document) : this(
        new PreparedVideoSource(document.Source, document.ContentSize, document.Duration,
            document.FileSize, document.EncodingSource, document.AudioTrackCount),
        document.Recording, document.ProjectDirectory, document.CameraUrl, document.CameraPlacement) { }

    public PreparedVideoSource Source => source;
    public bool HasCamera => cameraPath is not null;
    public bool CursorIsEditable => recording?.Header.CursorHiddenInVideo == true;
    public bool OverlaysAreEditable => recording?.Header.OverlaysInTelemetry == true;
    public bool HasKeystrokes => recording?.Keys.Count > 0;

    public VideoSceneLayout? Layout(VideoProject project, double scale = 1, bool showUncropped = false) =>
        source.PixelSize is Size size ? VideoSceneGeometry.Layout(size,
            showUncropped ? new Rect(0, 0, 1, 1) : project.Crop, showUncropped ? new VideoFrameStyle() : project.Look.Frame, scale) : null;

    public static List<VideoSpeeds.Piece> Pieces(VideoProject project, double from, double to) =>
        VideoSpeeds.Pieces(VideoCuts.KeptRanges(from, to, project.Cuts), project.Speeds, project.Freezes);

    public VideoCompositionBuilder.Result Processed(VideoProject project, double from, double to, bool includeAudio) =>
        VideoCompositionBuilder.Build(source, Pieces(project, from, to), includeAudio, cameraPath);

    public EffectsCompositionInstruction VideoComposition(VideoProject project, VideoCompositionBuilder.Result processed,
        Options options, double? frameDuration = null, CancellationToken cancellationToken = default)
    {
        var layout = Layout(project, options.Scale, options.ShowUncropped) ??
            throw new InvalidOperationException(L("The video could not be prepared for export."));
        var scene = Snapshot(project, layout, options, processed.CameraTrack is not null, cancellationToken);
        return VideoCompositionRendering.SceneComposition(processed, scene,
            project.Censors.Where(c => c.EndTime > c.StartTime).OrderBy(c => c.StartTime).Select(c => new VideoCensorSnapshot(c)),
            TextSnapshots(project, layout, options.HiddenTextID), frameDuration);
    }

    public EffectsCompositionInstruction SourceComposition(VideoProject project, Options options, bool includeAudio = false,
        CancellationToken cancellationToken = default)
    {
        var processed = VideoCompositionBuilder.Build(source,
            [new(VideoSpeeds.PieceKind.Normal, 0, source.Duration, source.Duration)], includeAudio, cameraPath);
        return VideoComposition(project, processed, options, cancellationToken: cancellationToken);
    }

    public VideoSceneSnapshot Snapshot(VideoProject project, VideoSceneLayout layout, Options options, bool includeWebcam,
        CancellationToken cancellationToken = default)
    {
        CursorTrack? track = null;
        if (recording is not null)
        {
            double smoothing = project.Look.Cursor.Smoothing;
            lock (trackLock)
                if (cachedTrack is { } cached && cached.Smoothing == smoothing) track = cached.Track;
            if (track is null)
            {
                track = CursorMotion.BuildTrack(recording, smoothing, cancellationToken);
                lock (trackLock) cachedTrack = (smoothing, track);
            }
        }
        var webcam = includeWebcam ? new VideoWebcamLayer(project.Look.Camera, cameraPlacement) : null;
        if (options.ShowUncropped)
        {
            project = project.Copy() ?? throw new InvalidOperationException();
            project.Look.Frame = new();
        }
        return VideoSceneBuilder.Snapshot(project, layout, recording, track, assets.Value, art, directory,
            CursorIsEditable && !options.ShowUncropped, OverlaysAreEditable, options.SuspendCamera || options.ShowUncropped,
            webcam, cancellationToken);
    }

    public static List<EffectsCompositionInstruction.TextSnapshot> TextSnapshots(VideoProject project, VideoSceneLayout layout, Guid? hidden)
    {
        int height = Math.Max(2, (int)Math.Round(layout.VideoRect.Height / Math.Max(layout.Crop.Height, 0.01)));
        var result = new List<EffectsCompositionInstruction.TextSnapshot>();
        foreach (var text in project.Texts.Where(t => t.EndTime > t.StartTime && t.Id != hidden))
        {
            var rect = layout.CanvasRect(text.Rect);
            var spec = VideoTextRasterizer.SpecFor(text, Math.Max(2, (int)Math.Round(rect.Width)),
                Math.Max(2, (int)Math.Round(rect.Height)), height);
            result.Add(new(text.Id, text.StartTime, text.EndTime, text.Rect, text.FadeIn, text.FadeOut, spec));
        }
        return result;
    }

    public static double OutputDuration(VideoProject project) => VideoSpeeds.TotalCompositionDuration(
        Pieces(project, project.TrimStart, project.TrimEnd));
}
