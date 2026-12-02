namespace Winshot;

// STUB(studio-engine)
public class VideoProject(double sourceDuration, VideoLook look)
{
    public double SourceDuration { get; set; } = sourceDuration;
    public double TrimStart { get; set; }
    public double TrimEnd { get; set; } = sourceDuration;
    public bool Muted { get; set; }
    public Rect Crop { get; set; } = new(0, 0, 1, 1);
    public VideoLook Look { get; set; } = look;
    public List<VideoZoomSegment> Zooms { get; set; } = [];
    public List<VideoCutSegment> Cuts { get; set; } = [];
    public List<VideoSpeedSegment> Speeds { get; set; } = [];
    public List<VideoFreezeSegment> Freezes { get; set; } = [];
    public List<VideoTextSegment> Texts { get; set; } = [];
    public List<VideoCensorSegment> Censors { get; set; } = [];
    public List<VideoCaptionSegment> Captions { get; set; } = [];
    public void SanitizeSegments() { }
    public byte[] Encoded() => JsonSerializer.SerializeToUtf8Bytes(this, JsonOptions.Lenient);
    public static VideoProject? Decode(byte[] data)
    {
        try { return JsonSerializer.Deserialize<VideoProject>(data, JsonOptions.Lenient); }
        catch (JsonException) { return null; }
    }
}

// STUB(studio-engine)
public class VideoLook
{
    public VideoFrameStyle Frame { get; set; } = new();
    public VideoCursorStyle Cursor { get; set; } = new();
    public VideoZoomStyle Zoom { get; set; } = new();
    public VideoKeystrokeStyle Keystrokes { get; set; } = new();
    public VideoCameraStyle Camera { get; set; } = new();
    public VideoCaptionStyle Captions { get; set; } = new();
    public static VideoLook RecordingDefault => new() { Frame = { Enabled = true } };
    public static VideoLook? Remembered() => null;
    public void Remember() { }
}

// STUB(studio-engine)
public record struct VideoRGBA(double R, double G, double B, double A = 1);

// STUB(studio-engine)
public enum VideoAspectRatio { Auto, Wide16x9, Vertical9x16, Square, Classic4x3, Portrait3x4, Portrait4x5, Wide16x10 }

// STUB(studio-engine)
public enum VideoOverlayPosition { TopLeft, TopCenter, TopRight, MiddleLeft, Center, MiddleRight, BottomLeft, BottomCenter, BottomRight }

// STUB(studio-engine)
public enum VideoBackgroundKind { Gradient, Color, Image, Wallpaper }

// STUB(studio-engine)
public enum VideoCursorAppearance { System, Dot, Ring }

// STUB(studio-engine)
public enum VideoClickEffect { None, Ripple, Spotlight, Ring }

// STUB(studio-engine)
public enum VideoZoomTransition { Gentle, Smooth, Snappy }

// STUB(studio-engine)
public enum VideoCameraShape { Circle, RoundedSquare, RoundedRect, Vertical }

// STUB(studio-engine)
public class VideoFrameStyle
{
    public bool Enabled { get; set; }
    public VideoBackgroundStyle Background { get; set; } = new();
    public VideoAspectRatio Aspect { get; set; }
    public double Padding { get; set; } = .08;
    public double CornerRadius { get; set; } = 14;
    public double Shadow { get; set; } = .6;
    public bool Border { get; set; }
}

// STUB(studio-engine)
public class VideoBackgroundStyle
{
    public VideoBackgroundKind Kind { get; set; }
    public string GradientID { get; set; } = "linear-0";
    public VideoRGBA Color { get; set; } = new(.11, .11, .13);
    public string? ImageName { get; set; }
    public double Blur { get; set; }
}

// STUB(studio-engine)
public class VideoCursorStyle
{
    public bool Show { get; set; } = true;
    public VideoCursorAppearance Appearance { get; set; }
    public double Size { get; set; } = 1.4;
    public double Smoothing { get; set; } = .5;
    public double MotionBlur { get; set; } = .35;
    public double Sway { get; set; }
    public VideoClickEffect ClickEffect { get; set; } = VideoClickEffect.Ripple;
    public VideoRGBA ClickColor { get; set; } = new(1, 1, 1, .9);
    public bool PressBounce { get; set; } = true;
    public bool HideWhenIdle { get; set; }
    public double IdleDelay { get; set; } = 2;
    public bool HideWhileTyping { get; set; }
    public bool LoopToStart { get; set; }
}

// STUB(studio-engine)
public class VideoZoomStyle
{
    public double DefaultLevel { get; set; } = 1.8;
    public VideoZoomTransition Transition { get; set; } = VideoZoomTransition.Smooth;
    public bool ConnectZooms { get; set; } = true;
    public double MotionBlur { get; set; } = .5;
    public double FollowDeadZone { get; set; } = .45;
}

// STUB(studio-engine)
public class VideoKeystrokeStyle
{
    public bool Show { get; set; } = true;
    public bool ShortcutsOnly { get; set; }
    public double Size { get; set; } = 1;
    public bool LightAppearance { get; set; }
    public VideoOverlayPosition Position { get; set; } = VideoOverlayPosition.BottomCenter;
}

// STUB(studio-engine)
public class VideoCameraStyle
{
    public bool Show { get; set; } = true;
    public VideoCameraShape Shape { get; set; }
    public double Size { get; set; } = .24;
    public bool Mirror { get; set; } = true;
    public bool ShrinkOnZoom { get; set; } = true;
    public bool Shadow { get; set; } = true;
    public bool FollowsRecording { get; set; }
    public VideoOverlayPosition Position { get; set; } = VideoOverlayPosition.BottomRight;
}

// STUB(studio-engine)
public class VideoCaptionStyle
{
    public bool Show { get; set; } = true;
    public double FontSize { get; set; } = 44;
    public bool Background { get; set; } = true;
    public VideoOverlayPosition Position { get; set; } = VideoOverlayPosition.BottomCenter;
    public int MaxWords { get; set; } = 7;
}

// STUB(studio-engine)
public class VideoZoomSegment(double startTime, double endTime, double zoomLevel, Point center,
    double fadeIn = .35, double fadeOut = .35, bool followsCursor = false, bool isAutomatic = false)
{
    public const double MinZoom = 1.2, MaxZoom = 5;
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public double ZoomLevel { get; set; } = zoomLevel;
    public Point Center { get; set; } = center;
    public double FadeIn { get; set; } = fadeIn;
    public double FadeOut { get; set; } = fadeOut;
    public bool FollowsCursor { get; set; } = followsCursor;
    public bool IsAutomatic { get; set; } = isAutomatic;
}

// STUB(studio-engine)
public class VideoCutSegment(double startTime, double endTime)
{
    public const double MinDuration = .1;
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
}

// STUB(studio-engine)
public class VideoSpeedSegment(double startTime, double endTime, double speedFactor)
{
    public const double MinFactor = .25, MaxFactor = 10;
    public static readonly double[] PresetFactors = [.25, .5, .75, 2, 3, 5, 10];
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public double SpeedFactor { get; set; } = speedFactor;
}

// STUB(studio-engine)
public class VideoFreezeSegment(double atTime, double holdDuration = 1)
{
    public const double MinHoldDuration = .1;
    public static readonly double[] PresetDurations = [.25, .5, 1, 2, 3, 5];
    public Guid Id { get; set; } = Guid.NewGuid();
    public double AtTime { get; set; } = atTime;
    public double HoldDuration { get; set; } = holdDuration;
    public static double ClampDuration(double duration) => Math.Clamp(duration, .1, 30);
}

// STUB(studio-engine)
public class VideoTextSegment(double startTime, double endTime)
{
    public enum BackgroundStyle { None, Solid, Rounded }
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public Rect Rect { get; set; } = new(.2, .15, .6, .15);
    public string Text { get; set; } = "";
    public string FontFamily { get; set; } = "System";
    public double FontSize { get; set; } = 48;
    public bool Bold { get; set; }
    public bool Italic { get; set; }
    public VideoRGBA TextColor { get; set; } = new(1, 1, 1, 1);
    public BackgroundStyle BgStyle { get; set; }
    public VideoRGBA BgColor { get; set; } = new(0, 0, 0, .7);
    public bool OutlineEnabled { get; set; }
    public VideoRGBA OutlineColor { get; set; } = new(0, 0, 0, 1);
    public double OutlineWidth { get; set; } = 2;
    public VideoTextAlignment Alignment { get; set; } = VideoTextAlignment.Center;
    public double FadeIn { get; set; } = .25;
    public double FadeOut { get; set; } = .25;
    public static VideoTextSegment WithLastUsedStyle(double startTime, double endTime) => new(startTime, endTime);
    public void RememberStyle() { }
    public static Rect ClampedRect(Rect rect) => rect;
}

// STUB(studio-engine)
public enum VideoTextAlignment { Left, Center, Right }

// STUB(studio-engine)
public enum VideoCensorStyle { Solid, Pixelate, Blur }

// STUB(studio-engine)
public class VideoCensorSegment(double startTime, double endTime, Rect? rect = null, VideoCensorStyle style = VideoCensorStyle.Blur)
{
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public Rect Rect { get; set; } = rect ?? new(.35, .35, .3, .3);
    public VideoCensorStyle Style { get; set; } = style;
    public static Rect ClampedRect(Rect rect) => rect;
}

// STUB(studio-engine)
public class VideoCaptionSegment(double startTime, double endTime, string text)
{
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public string Text { get; set; } = text;
}

// STUB(studio-engine)
public static class VideoProjectLimits { public static Rect NormalizedRect(Rect rect) => rect; }

// STUB(studio-engine)
public static class CameraState
{
    public static Point ClampedFocus(Point point, double zoom) => point;
}

// STUB(studio-engine)
public record VideoSceneLayout(Size CanvasSize, Rect VideoRect, Rect Crop)
{
    public Rect CanvasRect(Rect content) => new(content.X * CanvasSize.Width, content.Y * CanvasSize.Height,
        content.Width * CanvasSize.Width, content.Height * CanvasSize.Height);
    public Point SceneNormalized(Point content) => content;
    public Point ContentNormalized(Point scene) => scene;
}

// STUB(studio-engine)
public class VideoRenderPlanner(VideoEditorDocument document)
{
    public record struct Options(bool ShowUncropped = false, bool SuspendCamera = false, Guid? HiddenTextID = null);
    public VideoSceneLayout? Layout(VideoProject project, double scale = 1, bool showUncropped = false) =>
        new(document.ContentSize, new Rect(document.ContentSize), project.Crop);
    public static double OutputDuration(VideoProject project) => project.TrimEnd - project.TrimStart;
}

// STUB(studio-engine)
public class VideoEditorPlayback(VideoEditorDocument document)
{
    public VideoRenderPlanner Planner { get; } = new(document);
    public double PreviewScale { get; set; }
    public VideoRenderPlanner.Options Options { get; set; }
    public Action<double>? OnTime { get; set; }
    public Action<bool>? OnPlayStateChange { get; set; }
    public Action<string>? OnError { get; set; }
    public Action<BitmapSource>? OnFrame { get; set; }
    public double CurrentSourceTime { get; private set; }
    public bool IsPlaying { get; private set; }
    public void Play() { IsPlaying = true; OnPlayStateChange?.Invoke(true); }
    public void Pause() { IsPlaying = false; OnPlayStateChange?.Invoke(false); }
    public void TogglePlay() { if (IsPlaying) Pause(); else Play(); }
    public void Seek(double time, Action? completion = null)
    {
        CurrentSourceTime = time;
        OnTime?.Invoke(time);
        completion?.Invoke();
    }
    public void Step(int frames) => Seek(CurrentSourceTime);
    public double OutputTime(double time) => time;
    public void TearDown() { }
}

// STUB(studio-engine)
public record VideoSourceSnapshot(string OriginalURL, string MediaURL) : IDisposable
{
    public static int RemoveAbandonedTemporaryCopies() => 0;
    public static VideoSourceSnapshot Prepare(string url, bool deleteOnClose = false, string? workspaceRoot = null,
        string? recordingRoot = null, CancellationToken cancellationToken = default, IProgress<double>? progress = null) => new(url, url);
    public VideoSourceSnapshot Retain() => this;
    public void DidSave(string destination) { }
    public void Dispose() { }
}

// STUB(studio-engine)
public record PreparedVideoSource(VideoSourceSnapshot Snapshot, Size? PixelSize, double Duration,
    long FileSize, VideoExportEncodingPlan.Source? EncodingSource, int AudioTrackCount)
{
    public double FrameDuration => 1d / 30;
    public static Task<PreparedVideoSource> Load(VideoSourceSnapshot snapshot, CancellationToken cancellationToken = default) =>
        throw new NotImplementedException();
    public static Task<float[]> WaveformPeaks(VideoSourceSnapshot snapshot, double duration, int buckets,
        CancellationToken cancellationToken = default) => Task.FromResult(Array.Empty<float>());
}

// STUB(studio-engine)
public static class VideoExportEncodingPlan { public record Source(double FrameDuration); }

// STUB(studio-engine)
public static class CursorTelemetry
{
    public const string Filename = "cursor.mstl";
    public sealed record Header(Size SourcePointSize, Size PixelSize, int FrameRate, DateTimeOffset CreatedAt,
        bool CursorHiddenInVideo, bool OverlaysInTelemetry);
    public enum Button : byte { Left, Right, Other }
    public sealed record Shape(uint ID, Point Hotspot, Size Size, byte[] Png);
    public abstract record Event
    {
        public sealed record Move(double Time, float X, float Y) : Event;
        public sealed record ButtonEvent(double Time, Button Button, bool Down, float X, float Y) : Event;
        public sealed record ShapeEvent(double Time, uint ID) : Event;
        public sealed record ShapeDefinition(Shape Shape) : Event;
        public sealed record Key(double Time, bool Down, ushort KeyCode, uint Modifiers, string Characters) : Event;
        public sealed record Start(double Time) : Event;
        public sealed record Pause(double Time) : Event;
        public sealed record Resume(double Time, double PausedDuration) : Event;
    }
    public static byte[] EncodeHeader(Header header) => throw new NotImplementedException();
    public static void Encode(Event entry, Stream output) => throw new NotImplementedException();
}

// STUB(studio-engine)
public class CursorRecording(CursorTelemetry.Header header, IReadOnlyList<CursorTelemetry.Event>? events = null)
{
    public CursorTelemetry.Header Header { get; } = header;
    public List<double> Times { get; } = events?.OfType<CursorTelemetry.Event.Move>().Select(move => move.Time).ToList() ?? [];
    public List<CursorTelemetry.Event.Key> Keys { get; } = events?.OfType<CursorTelemetry.Event.Key>().ToList() ?? [];
    public bool IsEmpty => Times.Count == 0;
    public static CursorRecording? Load(string path) => null;
    public Point? RawPosition(double time) => null;
}

// STUB(studio-engine)
public class CameraPlacementTrack
{
    public const string Filename = "camera-placement.json";
    public const int MaxSamples = 50_000;
    public readonly record struct Sample(double Time, double CenterX, double CenterY, double Size)
    {
        public static Sample? Normalized(Rect frame, Rect bounds, double time) => null;
    }
    public CameraPlacementTrack(IEnumerable<Sample> samples) { }
    public static CameraPlacementTrack? Load(string path) => null;
    public byte[]? Encoded() => null;
}

// STUB(studio-engine)
public class CursorTrack;

// STUB(studio-engine)
public static class CursorMotion
{
    public static CursorTrack? BuildTrack(CursorRecording recording, double smoothing, CancellationToken cancellationToken = default) => null;
}

// STUB(studio-engine)
public static class AutoZoomPlanner
{
    public record Suggestion(double Start, double End, double Level, Point Center);
    public static List<Suggestion> Suggestions(CursorRecording recording, CursorTrack? track, (double Start, double End) range,
        double level, IReadOnlyList<(double Start, double End)> avoiding) => [];
}

// STUB(studio-engine)
public static class VideoCaptionTranscriber
{
    public static Task<List<CaptionTimeline.Word>> Transcribe(string asset, VideoSourceSnapshot lease, CancellationToken cancellationToken = default) =>
        Task.FromResult(new List<CaptionTimeline.Word>());
}

// STUB(studio-engine)
public static class CaptionTimeline
{
    public record struct Word(string Text, double Start, double End);
    public static List<VideoCaptionSegment> Segments(IEnumerable<Word> words, int maxWords, double maxGap = .9) => [];
}

// STUB(studio-engine)
public enum VideoExportFormat { Mp4, Gif }

// STUB(studio-engine)
public record struct VideoExportSettings()
{
    public const string GifFPSKey = "gifExportFPS";
    public VideoExportFormat Format { get; set; }
    public double Scale { get; set; } = 1;
    public VideoQuality Quality { get; set; } = VideoQuality.High;
    public int GifFPS { get; set; } = 15;
    public static VideoExportSettings Load() => new();
    public void Save() { }
}

// STUB(studio-engine)
public class VideoEditorExporter(VideoRenderPlanner planner)
{
    public Size? NativeCanvasSize(VideoProject project) => planner.Layout(project)?.CanvasSize;
    public Size? OutputSize(VideoProject project, VideoExportSettings settings) => NativeCanvasSize(project);
    public long? EstimatedBytes(VideoProject project, VideoExportSettings settings) => null;
    public bool NeedsRender(VideoProject project, VideoExportSettings settings) => true;
    public VideoExportJob Mp4Job(VideoProject project, VideoExportSettings settings) => throw new NotImplementedException();
    public VideoExportJob GifJob(VideoProject project, VideoExportSettings settings) => throw new NotImplementedException();
    public static string CaptionsSrt(VideoProject project) => "";
}

// STUB(studio-engine)
public class VideoExportJob : IDisposable
{
    public Task Export(string outputURL, IProgress<double>? progress = null, CancellationToken cancellationToken = default,
        bool overwrite = true) => throw new NotImplementedException();
    public void Dispose() { }
}

// STUB(studio-engine)
public static class VideoGradientCatalog
{
    public static string DefaultID => "mesh-0";
    public static string IdForStyleIndex(int i) => i < 15 ? $"mesh-{i}" : $"linear-{i - 15}";
}

// STUB(studio-engine)
public static class VideoSceneRenderer
{
    public static Rect WebcamRect(VideoCameraStyle style, CameraPlacementTrack? placement, VideoSceneLayout layout, double zoom, double time) =>
        Rect.Empty;
}

// STUB(studio-engine)
internal sealed class StudioFrameReader : IDisposable
{
    public StudioFrameReader(string path) { }
    public BitmapSource Frame(double time, CancellationToken cancellationToken = default) => throw new NotImplementedException();
    public void Dispose() { }
}
