namespace Winshot;

public sealed class VideoSpeedSegment(double startTime, double endTime, double speedFactor, Guid? id = null)
{
    public const double MinCompDuration = 0.1;
    public const double MinFactor = 0.25;
    public const double MaxFactor = 10;
    public static IReadOnlyList<double> PresetFactors { get; } = [0.25, 0.5, 0.75, 2, 3, 5, 10];

    public VideoSpeedSegment() : this(0, 0, 2) { }
    public Guid Id { get; set; } = id ?? Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public double SpeedFactor { get; set; } = ClampFactor(speedFactor);
    public double SourceDuration => Math.Max(0, EndTime - StartTime);
    public double CompositionDuration => SpeedFactor > 0 ? SourceDuration / SpeedFactor : SourceDuration;
    public static double ClampFactor(double factor) => VideoProjectLimits.Clamp(factor, (MinFactor, MaxFactor), 2);
    public bool Overlaps(double startTime, double endTime) => StartTime < endTime && EndTime > startTime;
}

public static class VideoSpeeds
{
    public enum PieceKind { Normal, Speed, Freeze }
    public readonly record struct Piece(PieceKind Kind, double SrcStart, double SrcEnd, double CompositionDuration)
    {
        public double Factor => CompositionDuration > 0 ? (SrcEnd - SrcStart) / CompositionDuration : 1;
        public double SourceDuration => Math.Max(0, SrcEnd - SrcStart);
    }

    public static List<Piece> Pieces(IEnumerable<(double Start, double End)> keptRanges,
        IEnumerable<VideoSpeedSegment> speeds, IEnumerable<VideoFreezeSegment>? freezes = null)
    {
        var orderedSpeeds = speeds.Where(s => double.IsFinite(s.StartTime) && double.IsFinite(s.EndTime) &&
            s.EndTime > s.StartTime && double.IsFinite(s.SpeedFactor) && s.SpeedFactor > 0)
            .OrderBy(s => s.StartTime).ToArray();
        var orderedFreezes = (freezes ?? []).Where(f => double.IsFinite(f.AtTime) && double.IsFinite(f.HoldDuration) &&
            f.HoldDuration > 0).OrderBy(f => f.AtTime).ToArray();
        var pieces = new List<Piece>();
        foreach (var (start, end) in keptRanges)
        {
            if (!double.IsFinite(start) || !double.IsFinite(end) || start < 0 || end <= start) continue;
            var activeSpeeds = orderedSpeeds.Where(s => s.StartTime < end && s.EndTime > start).ToArray();
            var activeFreezes = orderedFreezes.Where(f => f.AtTime >= start && f.AtTime < end).ToLookup(f => f.AtTime);
            var boundaries = new SortedSet<double> { start, end };
            foreach (var speed in activeSpeeds)
            {
                boundaries.Add(Math.Max(start, speed.StartTime));
                boundaries.Add(Math.Min(end, speed.EndTime));
            }
            foreach (var freeze in activeFreezes) boundaries.Add(freeze.Key);
            var points = boundaries.ToArray();
            for (int i = 0; i < points.Length - 1; i++)
            {
                double left = points[i], right = points[i + 1];
                foreach (var freeze in activeFreezes[left])
                    pieces.Add(new(PieceKind.Freeze, left, left, VideoFreezeSegment.ClampDuration(freeze.HoldDuration)));
                var speed = Array.FindLast(activeSpeeds, s => s.StartTime <= left && s.EndTime >= right);
                double factor = speed is null ? 1 : VideoSpeedSegment.ClampFactor(speed.SpeedFactor);
                pieces.Add(new(factor == 1 ? PieceKind.Normal : PieceKind.Speed, left, right, (right - left) / factor));
            }
        }
        return pieces;
    }

    public static double TotalCompositionDuration(IEnumerable<Piece> pieces) => pieces.Sum(p => p.CompositionDuration);
}
