using System.Reflection;
using System.Text.Json.Serialization;

namespace Winshot;

public readonly record struct VideoRGBA(double R, double G, double B, double A = 1)
{
    public static VideoRGBA White => new(1, 1, 1);
    public static VideoRGBA Black => new(0, 0, 0);
    public static VideoRGBA ClickDefault => new(1, 1, 1, 0.9);
    public static VideoRGBA BlackTransparent => new(0, 0, 0, 0.7);
    public Color Color => ColorExtensions.RGBA(R, G, B, A);
}

public enum VideoAspectRatio { Auto, Wide16x9, Vertical9x16, Square, Classic4x3, Portrait3x4, Portrait4x5, Wide16x10 }
public enum VideoBackgroundKind { Gradient, Color, Image, Wallpaper }
public enum VideoCursorAppearance { System, Dot, Ring }
public enum VideoClickEffect { None, Ripple, Spotlight, Ring }
public enum VideoZoomTransition { Gentle, Smooth, Snappy }
public enum VideoOverlayPosition { TopLeft, TopCenter, TopRight, MiddleLeft, Center, MiddleRight, BottomLeft, BottomCenter, BottomRight }
public enum VideoCameraShape { Circle, RoundedSquare, RoundedRect, Vertical }

public static class VideoLookExtensions
{
    public static double? Ratio(this VideoAspectRatio aspect) => aspect switch
    {
        VideoAspectRatio.Wide16x9 => 16d / 9,
        VideoAspectRatio.Vertical9x16 => 9d / 16,
        VideoAspectRatio.Square => 1,
        VideoAspectRatio.Classic4x3 => 4d / 3,
        VideoAspectRatio.Portrait3x4 => 3d / 4,
        VideoAspectRatio.Portrait4x5 => 4d / 5,
        VideoAspectRatio.Wide16x10 => 16d / 10,
        _ => null
    };

    public static string Label(this VideoAspectRatio aspect) => aspect switch
    {
        VideoAspectRatio.Wide16x9 => "16:9",
        VideoAspectRatio.Vertical9x16 => "9:16",
        VideoAspectRatio.Square => "1:1",
        VideoAspectRatio.Classic4x3 => "4:3",
        VideoAspectRatio.Portrait3x4 => "3:4",
        VideoAspectRatio.Portrait4x5 => "4:5",
        VideoAspectRatio.Wide16x10 => "16:10",
        _ => L("Auto")
    };

    public static Point Anchor(this VideoOverlayPosition position) => new((int)position % 3 / 2d, (int)position / 3 / 2d);
    public static double Duration(this VideoZoomTransition transition) => transition switch
    {
        VideoZoomTransition.Gentle => 1.2,
        VideoZoomTransition.Snappy => 0.5,
        _ => 0.85
    };
}

public struct VideoBackgroundStyle()
{
    public VideoBackgroundKind Kind { get; set; }
    [JsonPropertyName("gradientID")]
    public string GradientID { get; set; } = "linear-0";
    public VideoRGBA Color { get; set; } = new(0.11, 0.11, 0.13);
    public string? ImageName { get; set; }
    public double Blur { get; set; }
}

public struct VideoFrameStyle()
{
    public bool Enabled { get; set; }
    public VideoBackgroundStyle Background = new();
    public VideoAspectRatio Aspect { get; set; }
    public double Padding { get; set; } = 0.08;
    public double CornerRadius { get; set; } = 14;
    public double Shadow { get; set; } = 0.6;
    public bool Border { get; set; }
    public readonly bool DrawsBackground => Enabled || Aspect != VideoAspectRatio.Auto;
    public static (double Min, double Max) PaddingRange => (0, 0.35);
    public static (double Min, double Max) RadiusRange => (0, 64);
}

public struct VideoCursorStyle()
{
    public bool Show { get; set; } = true;
    public VideoCursorAppearance Appearance { get; set; }
    public double Size { get; set; } = 1.4;
    public double Smoothing { get; set; } = 0.5;
    public bool HideWhenIdle { get; set; }
    public double IdleDelay { get; set; } = 2;
    public bool HideWhileTyping { get; set; }
    public VideoClickEffect ClickEffect { get; set; } = VideoClickEffect.Ripple;
    public VideoRGBA ClickColor { get; set; } = VideoRGBA.ClickDefault;
    public bool PressBounce { get; set; } = true;
    public double MotionBlur { get; set; } = 0.35;
    public bool LoopToStart { get; set; }
    public double Sway { get; set; }
    public static (double Min, double Max) SizeRange => (0.5, 4);
}

public struct VideoZoomStyle()
{
    public double DefaultLevel { get; set; } = 1.8;
    public VideoZoomTransition Transition { get; set; } = VideoZoomTransition.Smooth;
    public bool ConnectZooms { get; set; } = true;
    public double MotionBlur { get; set; } = 0.5;
    public double FollowDeadZone { get; set; } = 0.45;
    public const double ConnectGap = 1.2;
}

public struct VideoKeystrokeStyle()
{
    public bool Show { get; set; } = true;
    public bool ShortcutsOnly { get; set; }
    public VideoOverlayPosition Position { get; set; } = VideoOverlayPosition.BottomCenter;
    public double Size { get; set; } = 1;
    public bool LightAppearance { get; set; }
}

public struct VideoCameraStyle()
{
    public bool Show { get; set; } = true;
    public VideoCameraShape Shape { get; set; }
    public double Size { get; set; } = 0.24;
    public VideoOverlayPosition Position { get; set; } = VideoOverlayPosition.BottomRight;
    public bool Mirror { get; set; } = true;
    public bool ShrinkOnZoom { get; set; } = true;
    public bool Shadow { get; set; } = true;
    public bool FollowsRecording { get; set; }
}

public struct VideoCaptionStyle()
{
    public bool Show { get; set; } = true;
    public double FontSize { get; set; } = 44;
    public VideoOverlayPosition Position { get; set; } = VideoOverlayPosition.BottomCenter;
    public bool Background { get; set; } = true;
    public int MaxWords { get; set; } = 7;
}

public sealed class VideoCaptionSegment(double startTime = 0, double endTime = 0, string text = "")
{
    public VideoCaptionSegment() : this(0, 0) { }
    public Guid Id { get; set; } = Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public string Text { get; set; } = text;
}

public struct VideoLook()
{
    public VideoFrameStyle Frame = new();
    public VideoCursorStyle Cursor = new();
    public VideoZoomStyle Zoom = new();
    public VideoKeystrokeStyle Keystrokes = new();
    public VideoCameraStyle Camera = new();
    public VideoCaptionStyle Captions = new();
    public const string DefaultsKey = "videoEditorLook";

    public static VideoLook RecordingDefault => new() { Frame = new() { Enabled = true, Background = new() { GradientID = VideoGradientCatalog.DefaultID } } };

    public static VideoLook? Remembered()
    {
        try
        {
            return Defaults.Data(DefaultsKey) is { } data
                ? JsonSerializer.Deserialize<VideoLook>(data, StudioProjectJson.Options) : null;
        }
        catch (JsonException) { return null; }
    }

    public readonly void Remember() => Defaults.Set(DefaultsKey, JsonSerializer.SerializeToUtf8Bytes(this, StudioProjectJson.Options));
}

public static class VideoProjectLimits
{
    public static double Unit(double value) => Clamp(value, (0, 1), 0);
    public static double Clamp(double value, (double Min, double Max) range, double fallback) =>
        double.IsFinite(value) ? Math.Clamp(value, range.Min, range.Max) : fallback;
    public static Rect NormalizedRect(Rect rect) => NormalizedRect(rect, 0.05);

    internal static Rect NormalizedRect(Rect rect, double minimum)
    {
        if (rect.IsEmpty || !double.IsFinite(rect.X) || !double.IsFinite(rect.Y) ||
            !double.IsFinite(rect.Width) || !double.IsFinite(rect.Height))
            return new Rect(0, 0, 1, 1);
        double x = Math.Clamp(rect.X, 0, 1 - minimum);
        double y = Math.Clamp(rect.Y, 0, 1 - minimum);
        return new Rect(x, y, Math.Min(1 - x, Math.Max(rect.Width, minimum)), Math.Min(1 - y, Math.Max(rect.Height, minimum)));
    }
}

public sealed class VideoProject
{
    public const int CurrentVersion = 1;
    public int Version { get; set; } = CurrentVersion;
    public double SourceDuration { get; set; }
    public double TrimStart { get; set; }
    public double TrimEnd { get; set; }
    public bool Muted { get; set; }
    public Rect Crop { get; set; } = new(0, 0, 1, 1);
    public VideoLook Look = new();
    public List<VideoZoomSegment> Zooms { get; set; } = [];
    public List<VideoCensorSegment> Censors { get; set; } = [];
    public List<VideoTextSegment> Texts { get; set; } = [];
    public List<VideoCutSegment> Cuts { get; set; } = [];
    public List<VideoSpeedSegment> Speeds { get; set; } = [];
    public List<VideoFreezeSegment> Freezes { get; set; } = [];
    public List<VideoCaptionSegment> Captions { get; set; } = [];

    public VideoProject() { }

    public VideoProject(double sourceDuration, VideoLook look)
    {
        SourceDuration = TrimEnd = sourceDuration;
        Look = look;
    }

    public bool HasEdits => TrimStart > 0.01 || SourceDuration - TrimEnd > 0.01 || Muted ||
        Crop != new Rect(0, 0, 1, 1) || Look.Frame.DrawsBackground ||
        Zooms.Count + Censors.Count + Texts.Count + Cuts.Count + Speeds.Count + Freezes.Count + Captions.Count > 0;

    public void SanitizeSegments()
    {
        bool Valid(double start, double end) => double.IsFinite(start) && double.IsFinite(end) &&
            start >= 0 && end > start && start < SourceDuration;

        Zooms.RemoveAll(s => !Valid(s.StartTime, s.EndTime));
        foreach (var s in Zooms) s.EndTime = Math.Min(s.EndTime, SourceDuration);
        Censors.RemoveAll(s => !Valid(s.StartTime, s.EndTime));
        foreach (var s in Censors) s.EndTime = Math.Min(s.EndTime, SourceDuration);
        Texts.RemoveAll(s => !Valid(s.StartTime, s.EndTime));
        foreach (var s in Texts) s.EndTime = Math.Min(s.EndTime, SourceDuration);
        Cuts.RemoveAll(s => !Valid(s.StartTime, s.EndTime));
        foreach (var s in Cuts) s.EndTime = Math.Min(s.EndTime, SourceDuration);
        Speeds.RemoveAll(s => !Valid(s.StartTime, s.EndTime));
        foreach (var s in Speeds) s.EndTime = Math.Min(s.EndTime, SourceDuration);
        Freezes.RemoveAll(s => !double.IsFinite(s.AtTime) || s.AtTime < 0 || s.AtTime >= SourceDuration);
        Captions.RemoveAll(s => !Valid(s.StartTime, s.EndTime));
    }

    public byte[] Encoded() => JsonSerializer.SerializeToUtf8Bytes(this, StudioProjectJson.Options);

    public static VideoProject? Decode(ReadOnlySpan<byte> data)
    {
        try
        {
            var project = JsonSerializer.Deserialize<VideoProject>(data, StudioProjectJson.Options);
            return project is { SourceDuration: > 0 } ? project : null;
        }
        catch (JsonException) { return null; }
    }

    public VideoProject? Copy() => Decode(Encoded());

    public static string ProjectPath(string sourcePath, bool isRecording)
    {
        if (isRecording) return Path.ChangeExtension(sourcePath, ".project.json");
        string normalizedPath = Path.GetFullPath(sourcePath).ToUpperInvariant();
        var digest = System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(normalizedPath));
        string key = Convert.ToHexStringLower(digest.AsSpan(0, 12));
        return Path.Combine(AppPaths.VideoProjectsDirectory, key, Path.GetFileNameWithoutExtension(sourcePath) + ".project.json");
    }

    public void Save(string projectPath) => AtomicFile.WriteAllBytes(projectPath, Encoded());

    public static VideoProject? Load(string projectPath, double sourceDuration)
    {
        try
        {
            var project = Decode(File.ReadAllBytes(projectPath));
            return project is not null && Math.Abs(project.SourceDuration - sourceDuration) < 0.05 ? project : null;
        }
        catch (IOException) { return null; }
        catch (UnauthorizedAccessException) { return null; }
    }
}

internal static class StudioProjectJson
{
    public static JsonSerializerOptions Options { get; } = CreateOptions();

    private static JsonSerializerOptions CreateOptions()
    {
        var options = new JsonSerializerOptions(JsonOptions.Lenient);
        options.Converters.Insert(0, new JsonStringEnumConverter(JsonNamingPolicy.CamelCase, allowIntegerValues: false));
        options.Converters.Add(new PointConverter());
        options.Converters.Add(new SizeConverter());
        options.Converters.Add(new RectConverter());
        options.Converters.Add(new ModelConverterFactory());
        return options;
    }

    public static T Read<T>(JsonElement node, string key, T fallback)
    {
        if (node.ValueKind != JsonValueKind.Object || !node.TryGetProperty(key, out var value)) return fallback;
        try { return value.Deserialize<T>(Options) is { } decoded ? decoded : fallback; }
        catch (JsonException) { return fallback; }
    }

    private sealed class ModelConverterFactory : JsonConverterFactory
    {
        public override bool CanConvert(Type type) =>
            type == typeof(VideoProject) || type == typeof(VideoLook) || type == typeof(VideoRGBA) ||
            type == typeof(VideoTextSegment.RememberedStyle) ||
            type.Namespace == typeof(VideoProject).Namespace && !type.IsEnum &&
                type.Name.StartsWith("Video", StringComparison.Ordinal) &&
                (type.Name.EndsWith("Style", StringComparison.Ordinal) || type.Name.EndsWith("Segment", StringComparison.Ordinal));

        public override JsonConverter CreateConverter(Type type, JsonSerializerOptions options) =>
            (JsonConverter)Activator.CreateInstance(typeof(ModelConverter<>).MakeGenericType(type))!;
    }

    private sealed class ModelConverter<T> : JsonConverter<T> where T : new()
    {
        private sealed record Member(string Name, Type Type, Func<object, object?> Get, Action<object, object?> Set);
        private static string Key(MemberInfo member) =>
            member.GetCustomAttribute<JsonPropertyNameAttribute>()?.Name ?? JsonNamingPolicy.CamelCase.ConvertName(member.Name);

        private static readonly Member[] Members = typeof(T).GetProperties(BindingFlags.Instance | BindingFlags.Public)
            .Where(p => p.CanRead && p.CanWrite)
            .Select(p => new Member(Key(p), p.PropertyType, p.GetValue, p.SetValue))
            .Concat(typeof(T).GetFields(BindingFlags.Instance | BindingFlags.Public)
                .Select(f => new Member(Key(f), f.FieldType, f.GetValue, f.SetValue)))
            .OrderBy(m => m.Name, StringComparer.Ordinal).ToArray();

        public override T Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
        {
            using var document = JsonDocument.ParseValue(ref reader);
            var obj = document.RootElement;
            if (obj.ValueKind != JsonValueKind.Object) throw new JsonException();
            object result = typeof(T) == typeof(VideoRGBA) ? VideoRGBA.Black : new T()!;
            foreach (var member in Members)
            {
                if (!obj.TryGetProperty(member.Name, out var node) || node.ValueKind == JsonValueKind.Null) continue;
                try
                {
                    if (member.Type.IsGenericType && member.Type.GetGenericTypeDefinition() == typeof(List<>))
                    {
                        if (node.ValueKind != JsonValueKind.Array) continue;
                        var list = (System.Collections.IList)Activator.CreateInstance(member.Type)!;
                        foreach (var element in node.EnumerateArray())
                        {
                            try
                            {
                                if (element.Deserialize(member.Type.GetGenericArguments()[0], options) is { } item)
                                    list.Add(item);
                            }
                            catch (JsonException) { }
                            catch (ArgumentException) { }
                        }
                        member.Set(result, list);
                    }
                    else if (node.Deserialize(member.Type, options) is { } value)
                    {
                        member.Set(result, value);
                    }
                }
                catch (JsonException) { }
                catch (ArgumentException) { }
            }
            return (T)Normalize(result, obj);
        }

        public override void Write(Utf8JsonWriter writer, T value, JsonSerializerOptions options)
        {
            writer.WriteStartObject();
            foreach (var member in Members)
            {
                var field = member.Get(value!);
                if (field is null) continue;
                writer.WritePropertyName(member.Name);
                JsonSerializer.Serialize(writer, field, member.Type, options);
            }
            writer.WriteEndObject();
        }
    }

    private static object Normalize(object model, JsonElement obj)
    {
        static double Clamp(double v, double min, double max, double fallback) =>
            VideoProjectLimits.Clamp(v, (min, max), fallback);
        static double Unit(double v) => VideoProjectLimits.Unit(v);
        switch (model)
        {
            case VideoProject p:
                p.SourceDuration = double.IsFinite(p.SourceDuration) ? Math.Max(0, p.SourceDuration) : 0;
                p.TrimStart = Clamp(p.TrimStart, 0, p.SourceDuration, 0);
                p.TrimEnd = Clamp(Read(obj, "trimEnd", p.SourceDuration), p.TrimStart, p.SourceDuration, p.SourceDuration);
                if (p.TrimEnd - p.TrimStart < 0.1) { p.TrimStart = 0; p.TrimEnd = p.SourceDuration; }
                p.Crop = VideoProjectLimits.NormalizedRect(p.Crop);
                p.SanitizeSegments();
                return p;
            case VideoRGBA c:
                return new VideoRGBA(Clamp(c.R, 0, 1, 0), Clamp(c.G, 0, 1, 0), Clamp(c.B, 0, 1, 0), Clamp(c.A, 0, 1, 1));
            case VideoBackgroundStyle b:
                b.Blur = Unit(b.Blur);
                return b;
            case VideoFrameStyle f:
                f.Padding = Clamp(f.Padding, 0, 0.35, 0.08);
                f.CornerRadius = Clamp(f.CornerRadius, 0, 64, 14);
                f.Shadow = Unit(f.Shadow);
                return f;
            case VideoCursorStyle c:
                c.Size = Clamp(c.Size, 0.5, 4, 1.4);
                c.Smoothing = Unit(c.Smoothing);
                c.IdleDelay = Clamp(c.IdleDelay, 0.5, 10, 2);
                c.MotionBlur = Unit(c.MotionBlur);
                c.Sway = Unit(c.Sway);
                return c;
            case VideoZoomStyle z:
                z.DefaultLevel = Clamp(z.DefaultLevel, 1.2, 5, 1.8);
                z.MotionBlur = Unit(z.MotionBlur);
                z.FollowDeadZone = Clamp(z.FollowDeadZone, 0.1, 0.9, 0.45);
                return z;
            case VideoKeystrokeStyle k:
                k.Size = Clamp(k.Size, 0.5, 2.5, 1);
                return k;
            case VideoCameraStyle c:
                c.Size = Clamp(c.Size, 0.08, 0.6, 0.24);
                return c;
            case VideoCaptionStyle c:
                c.FontSize = Clamp(c.FontSize, 16, 120, 44);
                c.MaxWords = Math.Clamp(c.MaxWords, 2, 20);
                return c;
            case VideoZoomSegment z:
                z.ZoomLevel = Clamp(z.ZoomLevel, VideoZoomSegment.MinZoom, VideoZoomSegment.MaxZoom, 2);
                z.Center = double.IsFinite(z.Center.X) && double.IsFinite(z.Center.Y)
                    ? new Point(Unit(z.Center.X), Unit(z.Center.Y)) : new Point(0.5, 0.5);
                return z;
            case VideoSpeedSegment s:
                s.SpeedFactor = VideoSpeedSegment.ClampFactor(s.SpeedFactor);
                return s;
            case VideoFreezeSegment f:
                f.HoldDuration = VideoFreezeSegment.ClampDuration(f.HoldDuration);
                return f;
            case VideoCensorSegment c:
                c.Rect = VideoCensorSegment.ClampedRect(c.Rect);
                return c;
            case VideoTextSegment t:
                t.Rect = VideoTextSegment.ClampedRect(t.Rect);
                t.Text = Read(obj, "text", "");
                t.Bold = Read(obj, "bold", false);
                t.BgStyle = Read(obj, "bgStyle", VideoTextSegment.BackgroundStyle.None);
                t.FontSize = Clamp(t.FontSize, 6, 400, 48);
                t.OutlineWidth = Clamp(t.OutlineWidth, 0, 40, 2);
                return t;
            default:
                return model;
        }
    }

    private static (double X, double Y) Pair(JsonElement node, string first, string second) =>
        node.ValueKind == JsonValueKind.Array && node.GetArrayLength() == 2 &&
        node[0].ValueKind == JsonValueKind.Number && node[1].ValueKind == JsonValueKind.Number &&
        node[0].TryGetDouble(out double x) && node[1].TryGetDouble(out double y)
            ? (x, y)
            : node.ValueKind == JsonValueKind.Object ? (Read(node, first, 0d), Read(node, second, 0d)) : throw new JsonException();

    private static void WritePair(Utf8JsonWriter writer, double x, double y)
    {
        writer.WriteStartArray();
        writer.WriteNumberValue(x);
        writer.WriteNumberValue(y);
        writer.WriteEndArray();
    }

    private sealed class PointConverter : JsonConverter<Point>
    {
        public override Point Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
        {
            using var doc = JsonDocument.ParseValue(ref reader);
            var (x, y) = Pair(doc.RootElement, "x", "y");
            return new Point(x, y);
        }

        public override void Write(Utf8JsonWriter writer, Point value, JsonSerializerOptions options) => WritePair(writer, value.X, value.Y);
    }

    private sealed class SizeConverter : JsonConverter<Size>
    {
        public override Size Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
        {
            using var doc = JsonDocument.ParseValue(ref reader);
            var (w, h) = Pair(doc.RootElement, "width", "height");
            return new Size(Math.Max(0, w), Math.Max(0, h));
        }

        public override void Write(Utf8JsonWriter writer, Size value, JsonSerializerOptions options) => WritePair(writer, value.Width, value.Height);
    }

    private sealed class RectConverter : JsonConverter<Rect>
    {
        public override Rect Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
        {
            using var doc = JsonDocument.ParseValue(ref reader);
            var obj = doc.RootElement;
            if (obj.ValueKind == JsonValueKind.Array && obj.GetArrayLength() == 2)
            {
                var (x, y) = Pair(obj[0], "x", "y");
                var (w, h) = Pair(obj[1], "width", "height");
                return new Rect(x, y, Math.Max(0, w), Math.Max(0, h));
            }
            if (obj.ValueKind != JsonValueKind.Object) throw new JsonException();
            return new Rect(StudioProjectJson.Read(obj, "x", 0d), StudioProjectJson.Read(obj, "y", 0d),
                Math.Max(0, StudioProjectJson.Read(obj, "width", 1d)), Math.Max(0, StudioProjectJson.Read(obj, "height", 1d)));
        }

        public override void Write(Utf8JsonWriter writer, Rect value, JsonSerializerOptions options)
        {
            writer.WriteStartArray();
            WritePair(writer, value.X, value.Y);
            WritePair(writer, value.Width, value.Height);
            writer.WriteEndArray();
        }
    }
}
