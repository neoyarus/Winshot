namespace Winshot;

public interface RecordingCameraSource
{
    bool StartFrameTap(Action<BitmapSource, double> handler);
    void StopFrameTap();
}

/// <summary>The camera's timeline starts at the screen writer's host-clock anchor.</summary>
public sealed class VideoCameraRecorder
{
    private readonly object _gate = new();
    private readonly List<CameraPlacementTrack.Sample> _placements = [];
    private CameraPlacementTrack.Sample? _initialPlacement;
    private MP4WriterSession? _writer;
    private string? _url;
    private Size _encodedSize;
    private double? _anchor, _pauseAt, _stopAt;
    private double _pausedTotal;
    private bool _finished, _failed;

    public const string Filename = "camera.mp4";
    public const int MaxWidth = 1280;
    public int FrameCount { get; private set; }
    public Action? OnFailure { get; set; }

    public void Open(string directory)
    {
        lock (_gate) _url = Path.Combine(directory, Filename);
    }

    public void MarkStart(double hostTime)
    {
        lock (_gate) _anchor ??= hostTime;
    }

    public void Pause(double? hostTime = null)
    {
        lock (_gate)
        {
            _pauseAt ??= hostTime ?? RecordingClock.Now;
        }
    }

    public void Resume(double pausedDuration)
    {
        lock (_gate)
        {
            if (_pauseAt is null) return;
            _pauseAt = null;
            if (!double.IsFinite(pausedDuration) || pausedDuration <= 0) return;
            _pausedTotal += pausedDuration;
        }
    }

    public static double? MediaTime(double host, double? anchor, double pausedTotal)
    {
        if (anchor is not double start) return null;
        double time = host - start - pausedTotal;
        return double.IsFinite(time) && time >= 0 ? time : null;
    }

    public void Append(BitmapSource sample, double hostTime)
    {
        lock (_gate)
        {
            if (_finished || _failed || _pauseAt.HasValue || _stopAt.HasValue || _url is null ||
                MediaTime(hostTime, _anchor, _pausedTotal) is not double time) return;
            try
            {
                if (_writer is null)
                {
                    double scale = Math.Min(1, MaxWidth / (double)sample.PixelWidth);
                    var (width, height) = VideoEncodingSettings.EvenDimensions(sample.PixelWidth * scale, sample.PixelHeight * scale);
                    _encodedSize = new Size(width, height);
                    _writer = MP4WriterSession.Make(_url, width, height, 30, onFailure: Fail, useHostOrigin: false);
                }
                var frame = RecordingMediaReader.Scale(sample, (int)_encodedSize.Width, (int)_encodedSize.Height);
                var pixels = RecordingMediaReader.Pixels(frame);
                if (_writer.HandleFrame(pixels, frame.PixelWidth * 4, SampleBufferTiming.Ticks(time))) FrameCount++;
            }
            catch (Exception ex) { Fail(ex); }
        }
    }

    public void RecordPlacement(Rect frame, Rect bounds, double? hostTime = null)
    {
        lock (_gate)
        {
            if (_finished || CameraPlacementTrack.Sample.Normalized(frame, bounds, 0) is not { } sample) return;
            if (MediaTime(_pauseAt ?? hostTime ?? RecordingClock.Now, _anchor, _pausedTotal) is not double time)
            {
                if (_anchor is null) _initialPlacement = sample;
                return;
            }

            if (_placements.Count == 0) _placements.Add(_initialPlacement ?? sample);
            var timed = sample with { Time = time };
            var last = _placements[^1];
            if (_placements.Count > 1 && time - last.Time < 1d / 60)
                _placements[^1] = timed with { Time = last.Time };
            else if (_placements.Count < CameraPlacementTrack.MaxSamples)
                _placements.Add(timed);
            else _placements[^1] = timed;
        }
    }

    public void RequestStop(double hostTime)
    {
        lock (_gate)
        {
            if (_stopAt.HasValue) return;
            _stopAt = _pauseAt ?? hostTime;
            if (MediaTime(_stopAt.Value, _anchor, _pausedTotal) is double time)
                _writer?.RequestStop(SampleBufferTiming.Ticks(time));
        }
    }

    public Task Finish() => Task.Run(() =>
    {
        lock (_gate)
        {
            if (_finished) return;
            _finished = true;
            try
            {
                if (_writer is null || FrameCount == 0) return;
                _writer.FinishWriting();
                if (_failed || _url is null) return;
                if (_placements.Count == 0 && _initialPlacement is { } sample) _placements.Add(sample);
                if (_placements.Count > 0)
                    AtomicFile.WriteAllBytes(Path.Combine(Path.GetDirectoryName(_url)!, CameraPlacementTrack.Filename),
                        new CameraPlacementTrack(_placements).Encoded());
            }
            catch (Exception ex) { Fail(ex); }
            finally
            {
                _writer?.Dispose();
                if ((_failed || FrameCount == 0) && _url is not null)
                {
                    try { File.Delete(_url); }
                    catch (IOException ex) { Log.Warn(ex.Message); }
                }
            }
        }
    });

    private void Fail(Exception error)
    {
        if (_failed) return;
        _failed = true;
        Log.Warn($"Separate camera recording unavailable: {error.Message}");
        try { OnFailure?.Invoke(); }
        catch (Exception ex) { Log.Warn(ex.Message); }
    }
}
