using System.Diagnostics;

namespace Winshot;

public sealed class RecordingClock
{
    private double? _startedAt, _pausedAt;
    private double _totalPaused;

    public static double Now => (double)Stopwatch.GetTimestamp() / Stopwatch.Frequency;

    public void Start(double at)
    {
        _startedAt = double.IsFinite(at) ? at : null;
        _pausedAt = null;
        _totalPaused = 0;
    }

    public void Pause(double at)
    {
        if (_startedAt.HasValue && !_pausedAt.HasValue && double.IsFinite(at)) _pausedAt = at;
    }

    public double Resume(double at)
    {
        if (_pausedAt is not double pause || !double.IsFinite(at)) return 0;
        var duration = Math.Max(0, at - pause);
        _totalPaused += duration;
        _pausedAt = null;
        return duration;
    }

    public double Elapsed(double at)
    {
        if (_startedAt is not double start) return 0;
        var result = (_pausedAt ?? at) - start - _totalPaused;
        return double.IsFinite(result) ? Math.Max(0, result) : 0;
    }
}
