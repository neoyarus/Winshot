namespace Winshot;

public static class DirectorySweeper
{
    public readonly record struct Result(int Removed, long BytesFreed)
    {
        public static Result operator +(Result left, Result right) =>
            new(left.Removed + right.Removed, left.BytesFreed + right.BytesFreed);
    }

    public static Result Sweep(string directory, TimeSpan? olderThan, Func<string, bool> shouldDelete,
        DateTimeOffset? now = null) => Walk(directory, olderThan, now, shouldDelete, directories: false);

    public static Result SweepDirectories(string directory, TimeSpan olderThan, Func<string, bool>? shouldDelete = null,
        DateTimeOffset? now = null) => Walk(directory, olderThan, now, shouldDelete ?? (_ => true), directories: true);

    private static Result Walk(string directory, TimeSpan? olderThan, DateTimeOffset? now,
        Func<string, bool> shouldDelete, bool directories)
    {
        if (!Directory.Exists(directory)) return default;
        var cutoff = (now ?? DateTimeOffset.Now) - olderThan;
        var options = new EnumerationOptions { IgnoreInaccessible = true, AttributesToSkip =
            FileAttributes.Hidden | FileAttributes.System | FileAttributes.ReparsePoint };
        Result result = default;
        try
        {
            foreach (string path in Directory.EnumerateFileSystemEntries(directory, "*", options))
            {
                try
                {
                    string name = Path.GetFileName(path);
                    if (!shouldDelete(name) || name.StartsWith('.') ||
                        Directory.Exists(path) != directories || (cutoff is not null && File.GetLastWriteTimeUtc(path) >= cutoff)) continue;
                    long size;
                    if (directories)
                    {
                        size = Directory.EnumerateFiles(path, "*", options).Sum(file => new FileInfo(file).Length);
                        Directory.Delete(path, recursive: true);
                    }
                    else
                    {
                        size = new FileInfo(path).Length;
                        File.Delete(path);
                    }
                    result += new Result(1, size);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Log.Debug(ex.Message); }
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Log.Debug(ex.Message); }
        return result;
    }
}

public interface LaunchCleaner
{
    string Name { get; }
    DirectorySweeper.Result Sweep();
}

public static class LaunchCleanup
{
    private static readonly TimeSpan Day = TimeSpan.FromDays(1);
    private static readonly TimeSpan ScratchAge = TimeSpan.FromMinutes(5);
    private static readonly string[] ScratchExts = [".gif", ".mp4", ".mov", ".m4v"];
    public static IReadOnlyList<LaunchCleaner> All { get; } =
    [
        new Cleaner("TmpFileCleaner", () => DirectorySweeper.Sweep(AppPaths.TempDirectory, Day, IsStale)),
        new Cleaner("EditorSourceCleaner", () => new(VideoSourceSnapshot.RemoveAbandonedTemporaryCopies(), 0)),
        new Cleaner("ScratchDirectoryCleaner", () =>
            DirectorySweeper.Sweep(TmpScratchDirectory.Url, ScratchAge, _ => true) +
            DirectorySweeper.SweepDirectories(TmpScratchDirectory.Url, ScratchAge)),
        // Installers from finished updates (the relaunched app no longer needs them).
        new Cleaner("UpdateDownloadCleaner", () =>
            DirectorySweeper.SweepDirectories(Path.Combine(AppPaths.TempDirectory, "Updates"), TimeSpan.FromMinutes(10))),
        new Cleaner("LegacyClipboardBackingDirectoryCleaner", SweepLegacyBackingDirectory),
        new Cleaner("LegacyClipboardTmpDirectoryCleaner", () =>
            DirectorySweeper.Sweep(Path.Combine(AppPaths.TempDirectory, "winshot-clipboard"), Day, _ => true))
    ];

    public static Task RunAll() => Task.Run(() =>
    {
        foreach (var cleaner in All)
        {
            try
            {
                var result = cleaner.Sweep();
                if (result.Removed > 0)
                    Log.Debug($"[{cleaner.Name}] removed {result.Removed} files, freed {result.BytesFreed} bytes");
            }
            catch (Exception ex) { Log.Warn($"[{cleaner.Name}] {ex.Message}"); }
        }
    });

    private static bool IsStale(string name)
    {
        if (name.Equals("winshot-clipboard.png", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("winshot-clipboard-recording.", StringComparison.OrdinalIgnoreCase)) return false;
        return name.StartsWith("winshot-clipboard-", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("winshot_", StringComparison.OrdinalIgnoreCase) ||
            name.StartsWith("Recording ", StringComparison.OrdinalIgnoreCase) ||
            (ScratchExts.Contains(Path.GetExtension(name), StringComparer.OrdinalIgnoreCase) &&
                HistoryRecord.IsId(Path.GetFileNameWithoutExtension(name)));
    }

    private static DirectorySweeper.Result SweepLegacyBackingDirectory()
    {
        string path = Path.Combine(AppPaths.DataDirectory, "clipboard");
        var result = DirectorySweeper.Sweep(path, TimeSpan.FromDays(7), _ => true);
        if (Directory.Exists(path) && !Directory.EnumerateFileSystemEntries(path).Any()) Directory.Delete(path);
        return result;
    }

    private sealed record Cleaner(string Name, Func<DirectorySweeper.Result> Run) : LaunchCleaner
    {
        public DirectorySweeper.Result Sweep() => Run();
    }
}
