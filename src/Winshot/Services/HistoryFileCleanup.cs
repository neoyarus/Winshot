namespace Winshot;

public static class HistoryFileCleanup
{
    public static DirectorySweeper.Result Sweep(string directory, IEnumerable<string>? indexedIDs, DateTimeOffset asOf)
    {
        if (indexedIDs is null) return default;
        var known = new HashSet<string>(indexedIDs, StringComparer.OrdinalIgnoreCase);
        return DirectorySweeper.Sweep(directory, TimeSpan.FromDays(1), name =>
            name.Length > 36 && HistoryRecord.IsId(name[..36]) && !known.Contains(name[..36]) &&
            (name[36..] is "_thumb.png" or "_preview.png"), asOf);
    }
}
