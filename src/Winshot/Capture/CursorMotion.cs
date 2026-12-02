namespace Winshot;

public sealed record CursorTrack(double Start, double Interval, IReadOnlyList<float> Xs, IReadOnlyList<float> Ys,
    IReadOnlyList<double> RawTimes, IReadOnlyList<float> RawXs, IReadOnlyList<float> RawYs,
    IReadOnlyList<double> BurstStarts, IReadOnlyList<double> BurstEnds)
{
    public bool IsEmpty => RawTimes.Count == 0;

    public Point? Position(double time)
    {
        if (Xs.Count == 0) return Interpolate(RawTimes, RawXs, RawYs, time);
        double f = (time - Start) / Interval;
        if (!(f > 0)) return new Point(Xs[0], Ys[0]);
        if (f >= Xs.Count - 1) return new Point(Xs[^1], Ys[^1]);
        int i = (int)f;
        return Lerp(Xs, Ys, i, (float)(f - i));
    }

    public static Point? Interpolate(IReadOnlyList<double> times, IReadOnlyList<float> xs, IReadOnlyList<float> ys, double time)
    {
        if (times.Count == 0) return null;
        if (CursorRecording.Index(times, time) is not int i) return new Point(xs[0], ys[0]);
        if (i + 1 >= times.Count) return new Point(xs[i], ys[i]);
        return Lerp(xs, ys, i, (float)((time - times[i]) / (times[i + 1] - times[i])));
    }

    private static Point Lerp(IReadOnlyList<float> xs, IReadOnlyList<float> ys, int i, float weight) =>
        new(xs[i] + (xs[i + 1] - xs[i]) * weight, ys[i] + (ys[i + 1] - ys[i]) * weight);

    public double IdleOpacity(double time, double delay, double fadeOut = 0.35, double fadeIn = 0.12)
    {
        if (BurstStarts.Count == 0) return 1;
        double Fade(double elapsed) => elapsed <= delay ? 1 : Math.Max(0, 1 - (elapsed - delay) / fadeOut);
        if (CursorRecording.Index(BurstStarts, time) is not int i) return Fade(time - RawTimes[0]);
        double appear = i == 0 ? 1 : Math.Clamp((time - BurstStarts[i]) / fadeIn, 0, 1);
        return time <= BurstEnds[i] ? appear : Math.Min(appear, Fade(time - BurstEnds[i]));
    }
}

public static class CursorMotion
{
    public const float MovementEpsilon = 0.0008f;
    public const double BurstGap = 0.25;
    public const double OutputRate = 120;
    public static double AngularFrequency(double smoothing) => 34 - 27 * Math.Clamp(smoothing, 0, 1);

    public static CursorTrack BuildTrack(CursorRecording recording, double smoothing, CancellationToken cancellationToken = default)
    {
        var times = recording.Times.ToArray();
        var rawX = recording.Xs.ToArray();
        var rawY = recording.Ys.ToArray();
        var (starts, ends) = Bursts(times, rawX, rawY);
        double interval = 1 / OutputRate;
        if (!(smoothing > 0.001) || times.Length < 2 || !(times[^1] > times[0]))
            return new(0, interval, [], [], times, rawX, rawY, starts, ends);

        double omega = AngularFrequency(smoothing);
        double first = times[0];
        double duration = times[^1] - first + 4 / omega;
        // Bound the sampled allocation for hostile or damaged telemetry timestamps.
        interval = Math.Max(interval, duration / 3_000_000);
        int count = (int)Math.Ceiling(duration / interval) + 1;
        var xs = new float[count];
        var ys = new float[count];
        double px = rawX[0], py = rawY[0], vx = 0, vy = 0;
        const int substeps = 4;
        double dt = interval / substeps;
        int cursor = 0;
        for (int n = 0; n < count; n++)
        {
            if ((n & 0x3FFF) == 0) cancellationToken.ThrowIfCancellationRequested();
            if (n > 0)
            {
                double tEnd = first + n * interval;
                for (int s = 1; s <= substeps; s++)
                {
                    double t = tEnd - interval + s * dt;
                    while (cursor + 1 < times.Length && times[cursor + 1] <= t) cursor++;
                    double targetX = rawX[cursor], targetY = rawY[cursor];
                    if (cursor + 1 < times.Length)
                    {
                        double w = (t - times[cursor]) / (times[cursor + 1] - times[cursor]);
                        targetX += (rawX[cursor + 1] - targetX) * w;
                        targetY += (rawY[cursor + 1] - targetY) * w;
                    }
                    (px, vx) = CriticallyDamped(px, vx, targetX, omega, dt);
                    (py, vy) = CriticallyDamped(py, vy, targetY, omega, dt);
                }
            }
            xs[n] = (float)px;
            ys[n] = (float)py;
        }
        return new(first, interval, xs, ys, times, rawX, rawY, starts, ends);
    }

    public static (double Position, double Velocity) CriticallyDamped(double position, double velocity, double target,
        double omega, double dt)
    {
        double offset = position - target, decay = Math.Exp(-omega * dt);
        double temp = (velocity + omega * offset) * dt;
        return (target + (offset + temp) * decay, (velocity - omega * temp) * decay);
    }

    public static (List<double> Starts, List<double> Ends) Bursts(IReadOnlyList<double> times,
        IReadOnlyList<float> xs, IReadOnlyList<float> ys)
    {
        var starts = new List<double>();
        var ends = new List<double>();
        for (int i = 1; i < times.Count; i++)
        {
            if (Math.Max(Math.Abs(xs[i] - xs[i - 1]), Math.Abs(ys[i] - ys[i - 1])) <= MovementEpsilon) continue;
            if (ends.Count > 0 && times[i] - ends[^1] <= BurstGap) ends[^1] = times[i];
            else { starts.Add(times[i - 1]); ends.Add(times[i]); }
        }
        return (starts, ends);
    }

    public static double TypingOpacity(double time, IReadOnlyList<double> keyTimes, CursorTrack track, double fade = 0.15)
    {
        if (CursorRecording.Index(keyTimes, time) is not int key) return 1;
        if (CursorRecording.Index(track.BurstStarts, time) is int burst)
        {
            if (track.BurstStarts[burst] > keyTimes[key]) return Math.Min(1, (time - track.BurstStarts[burst]) / fade);
            if (track.BurstEnds[burst] > keyTimes[key]) return 1;
        }
        return Math.Max(0, 1 - (time - keyTimes[key]) / fade);
    }
}

public static class CursorSway
{
    public const double MaxAngle = 0.24;
    public static double Angle(double time, CursorTrack track, double amount, double aspect)
    {
        if (!(amount > 0.001) || track.Position(time - 0.04) is not Point a || track.Position(time) is not Point b) return 0;
        double tilt = -Math.Tanh((b.X - a.X) / 0.04 * aspect * 0.9) * MaxAngle * amount;
        return double.IsFinite(tilt) ? tilt : 0;
    }
}

public static class CursorClickEffect
{
    public const double Duration = 0.5;

    public static (CursorRecording.Click Click, double Progress)? ActiveClick(double time, IReadOnlyList<CursorRecording.Click> clicks)
    {
        if (clicks.Count == 0 || !(clicks[0].Time <= time)) return null;
        int lo = 0, hi = clicks.Count - 1;
        while (lo < hi)
        {
            int mid = (lo + hi + 1) / 2;
            if (clicks[mid].Time <= time) lo = mid;
            else hi = mid - 1;
        }
        var click = clicks[lo];
        double progress = (time - click.Time) / Duration;
        return progress is >= 0 and < 1 ? (click, progress) : null;
    }

    public static double PressScale(double time, IReadOnlyList<CursorRecording.Click> clicks)
    {
        if (ActiveClick(time, clicks) is not { } active) return 1;
        var click = active.Click;
        double held = (click.UpTime ?? click.Time + 0.12) - click.Time;
        double local = time - click.Time;
        const double press = 0.07, release = 0.18;
        if (local < press) return 1 - 0.18 * local / press;
        if (local < Math.Max(press, held)) return 0.82;
        double r = (local - Math.Max(press, held)) / release;
        return r >= 1 ? 1 : 0.82 + 0.18 * (1 - Math.Pow(1 - r, 3)) + 0.06 * Math.Sin(r * Math.PI);
    }
}
