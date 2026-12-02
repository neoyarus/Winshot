namespace Winshot;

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

// STUB(studio-engine)
public sealed class VideoExportSettings
{
    public const string GifFPSKey = "gifExportFPS";
    public enum Format { Gif }
}

// STUB(studio-engine)
public static class VideoSourceSnapshot
{
    public static int RemoveAbandonedTemporaryCopies() => 0;
}

// STUB(studio-ui)
public static class VideoEditorWindowController
{
    public static void Open(string url, bool deleteOnClose = true, VideoExportSettings.Format? exportFormat = null) { }
}
