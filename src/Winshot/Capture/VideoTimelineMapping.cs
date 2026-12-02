namespace Winshot;

public sealed class VideoTimelineMapping(IEnumerable<EffectsCompositionInstruction.TimeMapEntry> entries)
{
    public IReadOnlyList<EffectsCompositionInstruction.TimeMapEntry> Entries { get; } = Array.AsReadOnly(entries.ToArray());

    public double SourceTime(double compositionTime)
    {
        if (Entries.Count == 0) return compositionTime;
        var entry = EntryAt(compositionTime);
        double time = double.IsFinite(compositionTime) ? compositionTime : entry.CompStart;
        return entry.SourceStart + (Math.Clamp(time, entry.CompStart, entry.CompEnd) - entry.CompStart) * entry.Factor;
    }

    public EffectsCompositionInstruction.TimeMapEntry EntryAt(double compositionTime)
    {
        if (Entries.Count == 0) return default;
        if (!double.IsFinite(compositionTime)) return Entries[0];
        int low = 0, high = Entries.Count - 1;
        while (low < high)
        {
            int mid = (low + high) / 2;
            if (compositionTime < Entries[mid].CompEnd) high = mid;
            else low = mid + 1;
        }
        return Entries[low];
    }

    public double CompositionTime(double sourceTime)
    {
        if (Entries.Count == 0) return sourceTime;
        if (!double.IsFinite(sourceTime)) return Entries[0].CompStart;
        foreach (var entry in Entries)
        {
            if (sourceTime <= entry.SourceStart) return entry.CompStart;
            double sourceEnd = entry.SourceStart + (entry.CompEnd - entry.CompStart) * entry.Factor;
            if (entry.Factor > 0 && sourceTime <= sourceEnd)
                return entry.CompStart + (sourceTime - entry.SourceStart) / entry.Factor;
        }
        return Entries[^1].CompEnd;
    }
}
