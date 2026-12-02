namespace Winshot;

public sealed record CursorSprite(BitmapSource Image, Point Hotspot, Size Size);

public sealed record VideoWebcamLayer(VideoCameraStyle Style, CameraPlacementTrack? Placement);

public sealed record VideoCursorLayer(CursorTrack Track, IReadOnlyList<double> ShapeTimes, IReadOnlyList<uint> ShapeIDs,
    IReadOnlyDictionary<uint, CursorSprite> Sprites, VideoCursorStyle Style, double PixelsPerPoint,
    IReadOnlyList<CursorRecording.Click> Clicks, IReadOnlyList<double> KeyTimes, (double Start, double End)? LoopRange)
{
    public CursorSprite? Sprite(double time)
    {
        if (Style.Appearance != VideoCursorAppearance.System || ShapeIDs.Count == 0) return null;
        return Sprites.GetValueOrDefault(ShapeIDs[CursorRecording.Index(ShapeTimes, time) ?? 0]);
    }

    public Point? Position(double time)
    {
        var position = Track.Position(time);
        if (position is not Point p || LoopRange is not { } range || Track.Position(range.Start) is not Point home) return position;
        double glide = Math.Min(0.9, (range.End - range.Start) / 3);
        double from = range.End - glide;
        return time > from && glide > 0 ? p + (home - p) * CameraPathBuilder.Smootherstep((time - from) / glide) : p;
    }

    public double Opacity(double time)
    {
        double alpha = 1;
        if (Style.HideWhenIdle) alpha = Track.IdleOpacity(time, Style.IdleDelay);
        if (Style.HideWhileTyping) alpha = Math.Min(alpha, CursorMotion.TypingOpacity(time, KeyTimes, Track));
        return alpha;
    }
}

public sealed record VideoSceneSnapshot(VideoSceneLayout Layout, VideoFrameStyle Frame, BitmapSource? Background,
    CameraPath Camera, double CameraMotionBlur, VideoCursorLayer? Cursor, IReadOnlyList<KeystrokeTimeline.Label> Keystrokes,
    VideoKeystrokeStyle KeystrokeStyle, IReadOnlyList<VideoCaptionSegment> Captions, VideoCaptionStyle CaptionStyle,
    VideoWebcamLayer? Webcam);

public static class VideoSceneBuilder
{
    public sealed record Assets(IReadOnlyDictionary<uint, CursorSprite> Sprites);

    public static Assets MakeAssets(CursorRecording? recording)
    {
        var sprites = new Dictionary<uint, CursorSprite>();
        if (recording is not null)
        {
            foreach (var (id, shape) in recording.Shapes)
            {
                try
                {
                    using var stream = new MemoryStream(shape.Png, writable: false);
                    if (DecodeImage(stream, 512) is { } bitmap)
                        sprites[id] = new CursorSprite(bitmap, shape.Hotspot, shape.Size);
                }
                catch (Exception e) when (e is IOException or NotSupportedException or InvalidOperationException or FormatException)
                {
                    Log.Debug($"Studio skipped cursor image {id}: {e.Message}");
                }
            }
        }
        return new Assets(sprites);
    }

    public static VideoSceneSnapshot Snapshot(VideoProject project, VideoSceneLayout layout, CursorRecording? recording,
        CursorTrack? track, Assets assets, VideoSceneArtCache art, string? directory, bool drawsCursor,
        bool rendersOverlays, bool suspendCamera, VideoWebcamLayer? webcam, CancellationToken cancellationToken = default)
    {
        var look = project.Look;
        var camera = suspendCamera ? CameraPath.Empty : CameraPathBuilder.Build(project.Zooms.Select(zoom =>
            new CameraPathBuilder.Zoom(zoom.StartTime, zoom.EndTime, zoom.ZoomLevel, zoom.Center,
                zoom.FollowsCursor && track is not null, zoom.FadeIn, zoom.FadeOut)),
            layout, track, look.Zoom.ConnectZooms, deadZone: look.Zoom.FollowDeadZone, cancellationToken: cancellationToken);
        VideoCursorLayer? cursor = null;
        if (drawsCursor && recording is not null && track is { IsEmpty: false })
        {
            cursor = new VideoCursorLayer(track, recording.ShapeTimes.ToArray(), recording.ShapeIDs.ToArray(), assets.Sprites,
                look.Cursor, recording.PixelsPerPoint, recording.Clicks.Where(c => c.Button != CursorTelemetry.Button.Other).ToArray(),
                recording.Keys.Select(k => k.Time).ToArray(), look.Cursor.LoopToStart ? (project.TrimStart, project.TrimEnd) : null);
        }
        var labels = rendersOverlays && recording is not null ? KeystrokeTimeline.Labels(recording.Keys, look.Keystrokes.ShortcutsOnly) : [];
        var captions = project.Captions.OrderBy(c => c.StartTime).Select(c =>
            new VideoCaptionSegment(c.StartTime, c.EndTime, c.Text) { Id = c.Id }).ToArray();
        return new VideoSceneSnapshot(layout, look.Frame, art.Art(layout, look.Frame, directory), camera, look.Zoom.MotionBlur,
            cursor, labels, look.Keystrokes, captions, look.Captions, webcam);
    }

    internal static BitmapSource? DecodeImage(Stream stream, int maxPixel)
    {
        var metadata = BitmapDecoder.Create(stream, BitmapCreateOptions.DelayCreation, BitmapCacheOption.None).Frames[0];
        int width = metadata.PixelWidth, height = metadata.PixelHeight;
        if (width < 1 || height < 1 || (long)width * height > 100_000_000) return null;
        stream.Position = 0;
        var image = new BitmapImage();
        image.BeginInit();
        image.StreamSource = stream;
        image.CacheOption = BitmapCacheOption.OnLoad;
        if (width >= height && width > maxPixel) image.DecodePixelWidth = maxPixel;
        if (height > width && height > maxPixel) image.DecodePixelHeight = maxPixel;
        image.EndInit();
        image.Freeze();
        return image;
    }
}

public sealed class VideoSceneArtCache
{
    private string? cachedPath;
    private int cachedSize;
    private BitmapSource? cachedImage;
    private readonly object gate = new();

    public BitmapSource? Art(VideoSceneLayout layout, VideoFrameStyle frame, string? directory)
    {
        if (!layout.DrawsBackground || ImageURL(frame.Background, directory) is not { } path) return null;
        int size = (int)Math.Max(layout.CanvasSize.Width, layout.CanvasSize.Height);
        lock (gate)
        {
            if (cachedPath == path && cachedSize >= size) return cachedImage;
            try
            {
                using var stream = File.OpenRead(path);
                cachedImage = VideoSceneBuilder.DecodeImage(stream, Math.Max(64, size));
                cachedPath = path;
                cachedSize = size;
                return cachedImage;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or NotSupportedException
                or InvalidOperationException or FormatException)
            {
                Log.Debug($"Studio could not load the background: {e.Message}");
                return null;
            }
        }
    }

    public static string? ImageURL(VideoBackgroundStyle style, string? directory)
    {
        if (style.Kind is not (VideoBackgroundKind.Image or VideoBackgroundKind.Wallpaper)) return null;
        if (string.IsNullOrWhiteSpace(style.ImageName))
            return style.Kind == VideoBackgroundKind.Wallpaper
                ? Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Control Panel\\Desktop")?.GetValue("WallPaper") as string
                : null;
        if (style.Kind == VideoBackgroundKind.Wallpaper) return Path.IsPathFullyQualified(style.ImageName) ? style.ImageName : null;
        return directory is not null && Path.GetFileName(style.ImageName) == style.ImageName
            ? Path.Combine(directory, style.ImageName) : null;
    }
}
