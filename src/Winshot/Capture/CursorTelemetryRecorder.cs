using System.Windows.Interop;

namespace Winshot;

public sealed class PointerSampler
{
    public const double SampleInterval = .008, HoldThreshold = .02;
    private float _lastX = float.NaN, _lastY = float.NaN;
    private double _lastWritten = double.NegativeInfinity;
    private readonly bool[] _buttons = new bool[3];

    public List<CursorTelemetry.Event> Sample(double time, float x, float y, ReadOnlySpan<bool> buttons)
    {
        var events = new List<CursorTelemetry.Event>();
        for (int i = 0; i < Math.Min(buttons.Length, _buttons.Length); i++)
        {
            if (_buttons[i] == buttons[i]) continue;
            _buttons[i] = buttons[i];
            events.Add(new CursorTelemetry.Event.ButtonEvent(time, (CursorTelemetry.Button)i, buttons[i], x, y));
        }
        if (events.Count == 0 && (x != _lastX || y != _lastY))
            events.Add(new CursorTelemetry.Event.Move(time, x, y));
        if (events.Count > 0)
        {
            if (float.IsFinite(_lastX) && time - _lastWritten > HoldThreshold)
                events.Insert(0, new CursorTelemetry.Event.Move(time - SampleInterval, _lastX, _lastY));
            _lastWritten = time;
        }
        _lastX = x;
        _lastY = y;
        return events;
    }
}

public sealed class CursorTelemetryRecorder
{
    private readonly object _gate = new();
    private readonly Rect _region;
    private readonly double _scale;
    private readonly PointerSampler _sampler = new();
    private readonly Dictionary<nint, uint> _knownShapes = [];
    private FileStream? _writer;
    private Timer? _timer;
    private double _lastShape, _lastFlush;
    private uint _currentShape;
    private bool _paused, _started;

    public string Url { get; }

    public CursorTelemetryRecorder(string url, Rect region, CursorTelemetry.Header header)
    {
        Url = url;
        _region = region;
        _scale = header.SourcePointSize.Width > 0 ? region.Width / header.SourcePointSize.Width : 1;
        var preamble = CursorTelemetry.EncodeHeader(header);
        var writer = new FileStream(url, FileMode.CreateNew, FileAccess.Write, FileShare.Read, 64 * 1024);
        try { writer.Write(preamble); _writer = writer; }
        catch
        {
            writer.Dispose();
            try { File.Delete(url); }
            catch (IOException ex) { Log.Warn(ex.Message); }
            throw;
        }
    }

    public static (float X, float Y) Normalized(Point point, Point origin, Size size) =>
        size.Width > 0 && size.Height > 0 ? ((float)((point.X - origin.X) / size.Width), (float)((point.Y - origin.Y) / size.Height)) : (0, 0);

    public static double HostNow() => RecordingClock.Now;

    public void Start()
    {
        lock (_gate)
            if (_writer is not null) _timer ??= new Timer(_ => Poll(), null, 0, 8);
    }

    public void MarkStart(double hostTime)
    {
        lock (_gate)
        {
            if (_started || _writer is null) return;
            _started = true;
            Append(new CursorTelemetry.Event.Start(hostTime));
            var (x, y) = Normalized(ScreenInfo.CursorGlobalPixel, _region.Location, _region.Size);
            Append(new CursorTelemetry.Event.Move(hostTime, x, y));
            if (_currentShape != 0) Append(new CursorTelemetry.Event.ShapeEvent(hostTime, _currentShape));
        }
    }

    public void Pause()
    {
        lock (_gate)
        {
            if (_paused || _writer is null) return;
            _paused = true;
            Append(new CursorTelemetry.Event.Pause(HostNow()));
        }
    }

    public void Resume(double pausedDuration)
    {
        lock (_gate)
        {
            if (!_paused || _writer is null) return;
            _paused = false;
            Append(new CursorTelemetry.Event.Resume(HostNow(), pausedDuration));
        }
    }

    public void RecordKey(bool down, ushort keyCode, uint modifiers, string characters)
    {
        lock (_gate)
            if (!_paused) Append(new CursorTelemetry.Event.Key(HostNow(), down, keyCode, modifiers, characters));
    }

    public void Stop()
    {
        lock (_gate) Close();
    }

    private void Poll()
    {
        if (!Monitor.TryEnter(_gate)) return;
        try
        {
            if (_paused || _writer is null) return;
            double now = HostNow();
            var (x, y) = Normalized(ScreenInfo.CursorGlobalPixel, _region.Location, _region.Size);
            Span<bool> buttons = stackalloc bool[] { RecordingNative.IsKeyDown(1), RecordingNative.IsKeyDown(2), RecordingNative.IsKeyDown(4) };
            foreach (var entry in _sampler.Sample(now, x, y, buttons)) Append(entry);
            if (now - _lastShape >= 1d / 15)
            {
                _lastShape = now;
                SampleShape(now);
            }
            if (now - _lastFlush >= .5)
            {
                _writer?.Flush();
                _lastFlush = now;
            }
        }
        catch (Exception ex)
        {
            Log.Warn($"Pointer recording stopped: {ex.Message}");
            Close();
        }
        finally { Monitor.Exit(_gate); }
    }

    private void Append(CursorTelemetry.Event entry)
    {
        if (_writer is null) return;
        try { CursorTelemetry.Encode(entry, _writer); }
        catch (Exception ex)
        {
            Log.Warn($"Pointer recording stopped: {ex.Message}");
            Close();
        }
    }

    private void SampleShape(double now)
    {
        var cursor = new RecordingNative.CursorInfo { Size = System.Runtime.InteropServices.Marshal.SizeOf<RecordingNative.CursorInfo>() };
        if (!RecordingNative.GetCursorInfo(ref cursor) || cursor.Handle == 0) return;
        if (!_knownShapes.TryGetValue(cursor.Handle, out uint id))
        {
            if (!RecordingNative.GetIconInfo(cursor.Handle, out var icon)) return;
            try
            {
                var bitmap = Imaging.CreateBitmapSourceFromHIcon(cursor.Handle, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                var png = new PngBitmapEncoder();
                png.Frames.Add(BitmapFrame.Create(bitmap));
                using var stream = new MemoryStream();
                png.Save(stream);
                id = (uint)_knownShapes.Count + 1;
                _knownShapes[cursor.Handle] = id;
                Append(new CursorTelemetry.Event.ShapeDefinition(new CursorTelemetry.Shape(id,
                    new Point(icon.HotspotX / _scale, icon.HotspotY / _scale),
                    new Size(bitmap.PixelWidth / _scale, bitmap.PixelHeight / _scale), stream.ToArray())));
            }
            finally
            {
                if (icon.Mask != 0) RecordingNative.DeleteObject(icon.Mask);
                if (icon.Color != 0) RecordingNative.DeleteObject(icon.Color);
            }
        }

        if (id == _currentShape) return;
        _currentShape = id;
        Append(new CursorTelemetry.Event.ShapeEvent(now, id));
    }

    private void Close()
    {
        _timer?.Dispose();
        _timer = null;
        var writer = _writer;
        _writer = null;
        try { writer?.Dispose(); }
        catch (IOException ex) { Log.Warn(ex.Message); }
    }
}
