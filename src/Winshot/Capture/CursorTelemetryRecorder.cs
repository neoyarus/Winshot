using System.Collections.Concurrent;
using System.Runtime.InteropServices;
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
    private readonly string _pendingUrl;
    private readonly Rect _region;
    private readonly double _scale;
    private readonly PointerSampler _sampler = new();
    private readonly Dictionary<nint, uint> _knownShapes = [];
    private FileStream? _writer;
    private Timer? _timer;
    private RecordingInputHook? _mouseHook;
    private readonly ConcurrentQueue<(double Time, Point Position, int Button, bool Down)> _clicks = new();
    private readonly bool[] _buttons = new bool[3];
    public Action? OnFailure { get; set; }
    private double _lastShape, _lastFlush;
    private uint _currentShape;
    private volatile bool _paused;
    private bool _started;
    private volatile bool _failed;

    public string Url { get; }
    internal bool HasFailed => _failed;

    public CursorTelemetryRecorder(string url, Rect region, CursorTelemetry.Header header)
    {
        Url = url;
        _pendingUrl = url + ".partial";
        _region = region;
        _scale = header.SourcePointSize.Width > 0 ? region.Width / header.SourcePointSize.Width : 1;
        var preamble = CursorTelemetry.EncodeHeader(header);
        // Publish only after a clean close. A valid MSTL prefix can look like a complete stationary track.
        var writer = new FileStream(_pendingUrl, FileMode.CreateNew, FileAccess.Write, FileShare.Read, 64 * 1024);
        try { writer.Write(preamble); _writer = writer; }
        catch
        {
            try { writer.Dispose(); }
            finally { DeletePendingFile(); }
            throw;
        }
    }

    public static (float X, float Y) Normalized(Point point, Point origin, Size size) =>
        size.Width > 0 && size.Height > 0 ? ((float)((point.X - origin.X) / size.Width), (float)((point.Y - origin.Y) / size.Height)) : (0, 0);

    public static double HostNow() => RecordingClock.Now;

    public void Start()
    {
        lock (_gate)
        {
            if (_writer is null || _timer is not null) return;
            try
            {
                ReadButtonState(_buttons);
                try { _mouseHook = new RecordingInputHook(14, MouseEvent); }
                catch (System.ComponentModel.Win32Exception ex) { Log.Debug($"Using cursor button polling: {ex.Message}"); }
                _timer = new Timer(_ => Poll(), null, 0, 8);
            }
            catch (Exception ex)
            {
                Fail(ex);
                throw;
            }
        }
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
            _clicks.Clear();
            ReadButtonState(_buttons);
            Append(new CursorTelemetry.Event.Resume(HostNow(), pausedDuration));
        }
    }

    public void RecordKey(bool down, ushort keyCode, uint modifiers, string? characters)
    {
        lock (_gate)
            if (!_paused) Append(new CursorTelemetry.Event.Key(HostNow(), down, keyCode, modifiers, characters ?? ""));
    }

    public void Stop()
    {
        lock (_gate)
        {
            if (_writer is null) return;
            try
            {
                Close();
                if (_started) File.Move(_pendingUrl, Url);
                else DeletePendingFile();
            }
            catch (Exception ex) { Fail(ex); }
        }
    }

    private void Poll()
    {
        if (!Monitor.TryEnter(_gate)) return;
        try
        {
            if (_paused || _writer is null) return;
            double now = HostNow();
            var (x, y) = Normalized(ScreenInfo.CursorGlobalPixel, _region.Location, _region.Size);
            if (_mouseHook is null) ReadButtonState(_buttons);
            while (_clicks.TryDequeue(out var click))
            {
                _buttons[click.Button] = click.Down;
                var location = Normalized(click.Position, _region.Location, _region.Size);
                foreach (var entry in _sampler.Sample(click.Time, location.X, location.Y, _buttons)) Append(entry);
            }
            foreach (var entry in _sampler.Sample(now, x, y, _buttons)) Append(entry);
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
        catch (Exception ex) { Fail(ex); }
        finally { Monitor.Exit(_gate); }
    }

    private void Append(CursorTelemetry.Event entry)
    {
        if (_writer is null) return;
        try { CursorTelemetry.Encode(entry, _writer); }
        catch (Exception ex) { Fail(ex); }
    }

    internal void Fail(Exception error)
    {
        lock (_gate)
        {
            if (_failed) return;
            _failed = true;
            Log.Warn($"Pointer recording stopped: {error.Message}");
            try { Close(); }
            catch (IOException ex) { Log.Warn(ex.Message); }
            finally { DeletePendingFile(); }
            OnFailure?.Invoke();
        }
    }

    private void DeletePendingFile()
    {
        try { File.Delete(_pendingUrl); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Log.Warn(ex.Message); }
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

    private void MouseEvent(uint message, nint data)
    {
        if (_paused) return;
        int button = message switch { 0x0201 or 0x0202 => 0, 0x0204 or 0x0205 => 1, 0x0207 or 0x0208 => 2, _ => -1 };
        if (button < 0 || _clicks.Count >= 512) return;
        var position = new Point(Marshal.ReadInt32(data), Marshal.ReadInt32(data, 4));
        _clicks.Enqueue((HostNow(), position, button, message is 0x0201 or 0x0204 or 0x0207));
    }

    private static void ReadButtonState(bool[] buttons)
    {
        buttons[0] = RecordingNative.IsKeyDown(1);
        buttons[1] = RecordingNative.IsKeyDown(2);
        buttons[2] = RecordingNative.IsKeyDown(4);
    }

    private void Close()
    {
        _mouseHook?.Dispose();
        _mouseHook = null;
        _clicks.Clear();
        _timer?.Dispose();
        _timer = null;
        var writer = _writer;
        _writer = null;
        writer?.Dispose();
    }
}
