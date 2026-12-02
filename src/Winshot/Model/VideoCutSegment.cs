namespace Winshot;

public sealed class VideoCutSegment(double startTime, double endTime, Guid? id = null)
{
    public const double MinDuration = 0.1;
    public VideoCutSegment() : this(0, 0) { }
    public Guid Id { get; set; } = id ?? Guid.NewGuid();
    public double StartTime { get; set; } = startTime;
    public double EndTime { get; set; } = endTime;
    public double Duration => Math.Max(0, EndTime - StartTime);
    public bool Overlaps(double startTime, double endTime) => StartTime < endTime && EndTime > startTime;
}

public static class VideoCuts
{
    public static List<(double Start, double End)> KeptRanges(double trimStart, double trimEnd, IEnumerable<VideoCutSegment> cuts)
    {
        if (!double.IsFinite(trimStart) || !double.IsFinite(trimEnd) || trimStart < 0 || trimEnd <= trimStart) return [];
        var kept = new List<(double, double)>();
        double cursor = trimStart;
        var orderedCuts = cuts.Where(c => double.IsFinite(c.StartTime) && double.IsFinite(c.EndTime))
            .Select(c => (Start: Math.Max(trimStart, c.StartTime), End: Math.Min(trimEnd, c.EndTime)))
            .Where(c => c.End > c.Start).OrderBy(c => c.Start);
        foreach (var cut in orderedCuts)
        {
            if (cut.Start > cursor) kept.Add((cursor, cut.Start));
            cursor = Math.Max(cursor, cut.End);
        }
        if (cursor < trimEnd) kept.Add((cursor, trimEnd));
        return kept;
    }

    public static List<(double CompStart, double CompEnd, double SourceOffset)> TimeMap(IEnumerable<(double Start, double End)> keptRanges)
    {
        var map = new List<(double, double, double)>();
        double cursor = 0;
        foreach (var (start, end) in keptRanges)
        {
            if (end <= start) continue;
            double next = cursor + end - start;
            map.Add((cursor, next, start - cursor));
            cursor = next;
        }
        return map;
    }

    public static double TotalDuration(IEnumerable<(double Start, double End)> keptRanges) => keptRanges.Sum(r => r.End - r.Start);
}
