namespace Winshot;

// STUB(services)
public static class FilenameFormatter
{
    public const string DefaultRecordingTemplate = "Recording {date} at {time}";
    public const string RecordingUserDefaultsKey = "recordingFilenameTemplate";
    public const string RecordingNoAppUserDefaultsKey = "recordingFilenameTemplateNoApp";

    public static List<string> FormatRelativePath(string template, string? noAppTemplate = null, string? windowTitle = null, string? appName = null,
        int? index = null, DateTimeOffset? date = null, string fallback = DefaultRecordingTemplate) => [];
}

// STUB(services)
public static class FilenameSanitizer
{
    public static string Sanitize(string name, int maximumBytes = 200) => "";
}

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
public sealed class CameraPlacementTrack
{
    public CameraPlacementTrack(IReadOnlyList<Sample> samples) { }
    public const int MaxSamples = 100_000;
    public const string Filename = "camera-placement.json";
    public sealed record Sample(double Time, double X, double Y, double Width, double Height)
    {
        public static Sample? Normalized(Rect frame, Rect bounds, double time) => null;
    }
    public byte[]? Encoded() => null;
}

// STUB(services)
public sealed class MediaExportCancellation
{
    public void Check() { }
    public void BeginPublication() { }
}

// STUB(services)
public sealed class MediaExportCoordinator
{
    public static MediaExportCoordinator Shared { get; } = new();

    public Job Start(string title, string status, Func<MediaExportCancellation, Action<double>, Task> operation,
        Action<Exception?>? completion = null) => throw new NotImplementedException();

    public sealed class Job
    {
        public string Status => "";
        public bool CanCancel => false;
        public bool IsCancelling => false;
        public bool IsFinished => false;
        public double? Progress => null;
        public Action? OnChange { get; set; }
        public void Cancel() { }
    }
}