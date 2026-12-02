using System.Globalization;
using System.Text;

namespace Winshot;

/// <summary>MSTL v1, little-endian. Coordinates are normalized with a top-left origin.
/// The recording-area writer passes host seconds from the same clock as its first frame,
/// and writes a Resume record with the pause duration already removed from the movie.</summary>
public static class CursorTelemetry
{
    public static ReadOnlySpan<byte> Magic => "MSTL"u8;
    public const uint Version = 1;
    public const string Filename = "cursor.mstl";
    public const int MaxHeaderBytes = 64 * 1024;
    public const int MaxShapeBytes = 4 * 1024 * 1024;
    public const int MaxKeyTextBytes = 64;
    private static readonly DateTimeOffset SwiftEpoch = new(2001, 1, 1, 0, 0, 0, TimeSpan.Zero);

    public enum Tag : byte { Move = 1, Button, Shape, ShapeDefinition, Key, Start, Pause, Resume }
    public enum Button : byte { Left, Right, Other }

    public readonly record struct Header(Size SourcePointSize, Size PixelSize, int FrameRate,
        DateTimeOffset CreatedAt, bool CursorHiddenInVideo, bool OverlaysInTelemetry)
    {
        public Header(Size sourcePointSize, Size pixelSize, int frameRate, bool cursorHiddenInVideo,
            bool overlaysInTelemetry) : this(sourcePointSize, pixelSize, frameRate, DateTimeOffset.UtcNow,
                cursorHiddenInVideo, overlaysInTelemetry) { }
    }

    public readonly record struct Shape(uint Id, Point Hotspot, Size Size, byte[] Png);
    public abstract record Event
    {
        public sealed record Move(double Time, float X, float Y) : Event;
        public sealed record ButtonEvent(double Time, CursorTelemetry.Button Button, bool Down, float X, float Y) : Event;
        public sealed record ShapeEvent(double Time, uint Id) : Event;
        public sealed record ShapeDefinition(CursorTelemetry.Shape Value) : Event;
        public sealed record Key(double Time, bool Down, ushort KeyCode, uint Modifiers, string Characters) : Event;
        public sealed record Start(double Time) : Event;
        public sealed record Pause(double Time) : Event;
        public sealed record Resume(double Time, double PausedDuration) : Event;
    }

    public static byte[] EncodeHeader(Header header)
    {
        byte[] json = JsonSerializer.SerializeToUtf8Bytes(new
        {
            sourcePointSize = header.SourcePointSize, pixelSize = header.PixelSize, frameRate = header.FrameRate,
            createdAt = (header.CreatedAt - SwiftEpoch).TotalSeconds,
            cursorHiddenInVideo = header.CursorHiddenInVideo, overlaysInTelemetry = header.OverlaysInTelemetry
        }, StudioProjectJson.Options);
        using var stream = new MemoryStream();
        using var writer = new BinaryWriter(stream);
        writer.Write(Magic);
        writer.Write(Version);
        writer.Write((uint)json.Length);
        writer.Write(json);
        return stream.ToArray();
    }

    public static void Encode(Event value, Stream into)
    {
        using var writer = new BinaryWriter(into, Encoding.UTF8, leaveOpen: true);
        Encode(value, writer);
    }

    public static void Encode(Event value, BinaryWriter writer)
    {
        switch (value)
        {
            case Event.Move m:
                writer.Write((byte)Tag.Move);
                writer.Write(m.Time);
                writer.Write(m.X);
                writer.Write(m.Y);
                break;
            case Event.ButtonEvent b:
                writer.Write((byte)Tag.Button);
                writer.Write(b.Time);
                writer.Write((byte)b.Button);
                writer.Write(b.Down);
                writer.Write(b.X);
                writer.Write(b.Y);
                break;
            case Event.ShapeEvent s:
                writer.Write((byte)Tag.Shape);
                writer.Write(s.Time);
                writer.Write(s.Id);
                break;
            case Event.ShapeDefinition d when d.Value.Png.Length <= MaxShapeBytes:
                writer.Write((byte)Tag.ShapeDefinition);
                writer.Write(d.Value.Id);
                writer.Write((float)d.Value.Hotspot.X);
                writer.Write((float)d.Value.Hotspot.Y);
                writer.Write((float)d.Value.Size.Width);
                writer.Write((float)d.Value.Size.Height);
                writer.Write((uint)d.Value.Png.Length);
                writer.Write(d.Value.Png);
                break;
            case Event.Key k:
                var text = StringInfo.GetTextElementEnumerator(k.Characters);
                Span<byte> bytes = stackalloc byte[MaxKeyTextBytes];
                int length = 0;
                while (text.MoveNext())
                {
                    var element = k.Characters.AsSpan(text.ElementIndex, text.GetTextElement().Length);
                    if (Encoding.UTF8.GetByteCount(element) > bytes.Length - length) break;
                    length += Encoding.UTF8.GetBytes(element, bytes[length..]);
                }
                writer.Write((byte)Tag.Key);
                writer.Write(k.Time);
                writer.Write(k.Down);
                writer.Write(k.KeyCode);
                writer.Write(k.Modifiers);
                writer.Write((byte)length);
                writer.Write(bytes[..length]);
                break;
            case Event.Start s:
                writer.Write((byte)Tag.Start);
                writer.Write(s.Time);
                break;
            case Event.Pause p:
                writer.Write((byte)Tag.Pause);
                writer.Write(p.Time);
                break;
            case Event.Resume r:
                writer.Write((byte)Tag.Resume);
                writer.Write(r.Time);
                writer.Write(r.PausedDuration);
                break;
        }
    }

    public static (Header Header, List<Event> Events) Decode(byte[] data)
    {
        using var stream = new MemoryStream(data, writable: false);
        return Decode(stream);
    }

    public static (Header Header, List<Event> Events) Decode(Stream stream)
    {
        using var reader = new BinaryReader(stream, Encoding.UTF8, leaveOpen: true);
        if (!reader.ReadBytes(4).AsSpan().SequenceEqual(Magic)) throw new InvalidDataException("Invalid MSTL signature.");
        Header header;
        try
        {
            if (reader.ReadUInt32() != Version) throw new InvalidDataException("Unsupported MSTL version.");
            uint length = reader.ReadUInt32();
            if (length > MaxHeaderBytes) throw new InvalidDataException("Invalid MSTL header length.");
            using var json = JsonDocument.Parse(ReadBytes(reader, (int)length));
            var obj = json.RootElement;
            if (obj.ValueKind != JsonValueKind.Object) throw new InvalidDataException("Invalid MSTL header.");
            double date = StudioProjectJson.Read(obj, "createdAt", double.NaN);
            DateTimeOffset creation = DateTimeOffset.UnixEpoch;
            if (double.IsFinite(date))
            {
                try { creation = SwiftEpoch.AddSeconds(date); }
                catch (ArgumentOutOfRangeException) { }
            }
            header = new Header(StudioProjectJson.Read(obj, "sourcePointSize", new Size()),
                StudioProjectJson.Read(obj, "pixelSize", new Size()), StudioProjectJson.Read(obj, "frameRate", 30),
                creation, StudioProjectJson.Read(obj, "cursorHiddenInVideo", false),
                StudioProjectJson.Read(obj, "overlaysInTelemetry", false));
        }
        catch (Exception e) when (e is JsonException or EndOfStreamException)
        {
            throw new InvalidDataException("Invalid MSTL header.", e);
        }

        var events = new List<Event>();
        try
        {
            while (true)
            {
                var tag = (Tag)reader.ReadByte();
                if (tag is < Tag.Move or > Tag.Resume) break;
                Event? value = ReadEvent(reader, tag);
                if (value is null && tag == Tag.ShapeDefinition) continue;
                if (value is not null) events.Add(value);
            }
        }
        catch (EndOfStreamException) { }
        catch (InvalidDataException) { }
        return (header, events);
    }

    private static byte[] ReadBytes(BinaryReader reader, int length)
    {
        byte[] bytes = reader.ReadBytes(length);
        return bytes.Length == length ? bytes : throw new EndOfStreamException();
    }

    private static Event? ReadEvent(BinaryReader reader, Tag tag)
    {
        if (tag == Tag.ShapeDefinition)
        {
            uint id = reader.ReadUInt32();
            float hx = reader.ReadSingle(), hy = reader.ReadSingle(), w = reader.ReadSingle(), h = reader.ReadSingle();
            uint size = reader.ReadUInt32();
            if (size > MaxShapeBytes) throw new InvalidDataException("Invalid MSTL cursor shape.");
            var png = ReadBytes(reader, (int)size);
            return float.IsFinite(hx) && float.IsFinite(hy) && float.IsFinite(w) && float.IsFinite(h) && w > 0 && h > 0
                ? new Event.ShapeDefinition(new Shape(id, new Point(hx, hy), new Size(w, h), png)) : null;
        }

        double time = reader.ReadDouble();
        Event? result = tag switch
        {
            Tag.Move => new Event.Move(time, reader.ReadSingle(), reader.ReadSingle()),
            Tag.Button => new Event.ButtonEvent(time, ReadButton(reader), reader.ReadBoolean(), reader.ReadSingle(), reader.ReadSingle()),
            Tag.Shape => new Event.ShapeEvent(time, reader.ReadUInt32()),
            Tag.Key => new Event.Key(time, reader.ReadBoolean(), reader.ReadUInt16(), reader.ReadUInt32(),
                Encoding.UTF8.GetString(ReadBytes(reader, reader.ReadByte()))),
            Tag.Start => new Event.Start(time),
            Tag.Pause => new Event.Pause(time),
            Tag.Resume => new Event.Resume(time, Math.Max(0, reader.ReadDouble())),
            _ => null
        };
        if (!double.IsFinite(time)) return null;
        return result switch
        {
            Event.Move m when !float.IsFinite(m.X) || !float.IsFinite(m.Y) => null,
            Event.ButtonEvent b when !float.IsFinite(b.X) || !float.IsFinite(b.Y) => null,
            Event.Resume r when !double.IsFinite(r.PausedDuration) => null,
            _ => result
        };
    }

    private static Button ReadButton(BinaryReader reader)
    {
        byte value = reader.ReadByte();
        return value <= (byte)Button.Other ? (Button)value : Button.Other;
    }
}

public sealed class CursorRecording
{
    public readonly record struct Click(double Time, double? UpTime, CursorTelemetry.Button Button, Point Position);
    public readonly record struct Key(double Time, ushort KeyCode, uint Modifiers, string Characters);

    public CursorTelemetry.Header Header { get; }
    public List<double> Times { get; } = [];
    public List<float> Xs { get; } = [];
    public List<float> Ys { get; } = [];
    public List<Click> Clicks { get; private set; } = [];
    public List<Key> Keys { get; private set; } = [];
    public List<double> ShapeTimes { get; } = [];
    public List<uint> ShapeIDs { get; } = [];
    public Dictionary<uint, CursorTelemetry.Shape> Shapes { get; } = [];
    public bool HasStartAnchor { get; }
    public bool IsEmpty => Times.Count == 0;
    public double PixelsPerPoint => Header.SourcePointSize.Width > 0 && Header.PixelSize.Width > 0
        ? Header.PixelSize.Width / Header.SourcePointSize.Width : 2;

    public CursorRecording(CursorTelemetry.Header header, IReadOnlyList<CursorTelemetry.Event>? events = null)
    {
        Header = header;
        if (events is null) return;
        double? origin = events.OfType<CursorTelemetry.Event.Start>().FirstOrDefault()?.Time;
        HasStartAnchor = origin.HasValue;
        origin ??= events.Select(e => e switch
        {
            CursorTelemetry.Event.Move m => (double?)m.Time,
            CursorTelemetry.Event.ButtonEvent b => b.Time,
            CursorTelemetry.Event.ShapeEvent s => s.Time,
            _ => null
        }).FirstOrDefault(t => t.HasValue);
        if (!origin.HasValue) return;

        double pausedTotal = 0;
        bool paused = false;
        var openClicks = new Dictionary<CursorTelemetry.Button, int>();
        double ToMediaTime(double host) => host - origin.Value - pausedTotal;
        foreach (var e in events)
        {
            switch (e)
            {
                case CursorTelemetry.Event.Pause:
                    paused = true;
                    break;
                case CursorTelemetry.Event.Resume resume:
                    if (paused) pausedTotal += resume.PausedDuration;
                    paused = false;
                    break;
                case CursorTelemetry.Event.ShapeDefinition s:
                    Shapes[s.Value.Id] = s.Value;
                    break;
                case CursorTelemetry.Event.Move m when !paused:
                    double moveTime = ToMediaTime(m.Time);
                    if (moveTime >= -0.5) AppendMove(Math.Max(0, moveTime), m.X, m.Y);
                    break;
                case CursorTelemetry.Event.ButtonEvent b when !paused:
                    double buttonTime = Math.Max(0, ToMediaTime(b.Time));
                    AppendMove(buttonTime, b.X, b.Y);
                    if (b.Down)
                    {
                        openClicks[b.Button] = Clicks.Count;
                        Clicks.Add(new Click(buttonTime, null, b.Button, new Point(b.X, b.Y)));
                    }
                    else if (openClicks.Remove(b.Button, out int index))
                    {
                        Clicks[index] = Clicks[index] with { UpTime = Math.Max(Clicks[index].Time, buttonTime) };
                    }
                    break;
                case CursorTelemetry.Event.ShapeEvent s when !paused:
                    double shapeTime = Math.Max(0, ToMediaTime(s.Time));
                    if (ShapeTimes.Count > 0 && shapeTime <= ShapeTimes[^1]) ShapeIDs[^1] = s.Id;
                    else { ShapeTimes.Add(shapeTime); ShapeIDs.Add(s.Id); }
                    break;
                case CursorTelemetry.Event.Key k when !paused && k.Down:
                    Keys.Add(new Key(Math.Max(0, ToMediaTime(k.Time)), k.KeyCode, k.Modifiers, k.Characters));
                    break;
            }
        }
        Keys = Keys.OrderBy(k => k.Time).ToList();
        Clicks = Clicks.OrderBy(c => c.Time).ToList();
    }

    private void AppendMove(double time, float x, float y)
    {
        if (Times.Count > 0 && time <= Times[^1]) { Xs[^1] = x; Ys[^1] = y; return; }
        Times.Add(time);
        Xs.Add(x);
        Ys.Add(y);
    }

    public static CursorRecording? Load(string url)
    {
        try
        {
            using var file = File.OpenRead(url);
            var (header, events) = CursorTelemetry.Decode(file);
            return new CursorRecording(header, events);
        }
        catch (InvalidDataException ex)
        {
            Log.Warn($"Studio could not read the cursor track: {ex.Message}");
            return null;
        }
        catch (IOException) { return null; }
        catch (UnauthorizedAccessException) { return null; }
    }

    public int? SampleIndex(double atOrBefore) => Index(Times, atOrBefore);

    public static int? Index(IReadOnlyList<double> times, double atOrBefore)
    {
        if (times.Count == 0 || !(atOrBefore >= times[0])) return null;
        int low = 0, high = times.Count - 1;
        while (low < high)
        {
            int mid = (low + high + 1) / 2;
            if (times[mid] <= atOrBefore) low = mid;
            else high = mid - 1;
        }
        return low;
    }

    public Point? RawPosition(double time) => CursorTrack.Interpolate(Times, Xs, Ys, time);
    public uint? ShapeID(double time) => ShapeIDs.Count == 0 ? null : ShapeIDs[Index(ShapeTimes, time) ?? 0];
}
