namespace Winshot;

public sealed class RecordingSessionStore
{
    private readonly DateTimeOffset _createdAt = DateTimeOffset.UtcNow;
    public static string RootURL => AppPaths.RecordingsDirectory;
    public string DirectoryURL { get; }
    public string MediaURL { get; }

    public RecordingSessionStore(string filename, string? root = null)
    {
        DirectoryURL = Path.Combine(root ?? RootURL, Guid.NewGuid().ToString());
        var cleaned = FilenameSanitizer.Sanitize(filename);
        MediaURL = Path.Combine(DirectoryURL, (string.IsNullOrEmpty(cleaned) ? "Recording" : cleaned) + ".mp4");
        Directory.CreateDirectory(DirectoryURL);
        try { Update("recording", null); }
        catch { RemoveIfEmpty(); throw; }
    }

    public static bool Owns(string url, string? root = null)
    {
        var path = Resolve(Path.GetFullPath(url));
        var directory = Path.TrimEndingDirectorySeparator(Resolve(Path.GetFullPath(root ?? RootURL)));
        var prefix = Path.EndsInDirectorySeparator(directory) ? directory : directory + Path.DirectorySeparatorChar;
        return path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase) && path.Length > prefix.Length;
    }

    public void Update(string status, Exception? error)
    {
        AtomicFile.WriteAllText(Path.Combine(DirectoryURL, "session.json"), JsonSerializer.Serialize(new
        {
            version = 1, createdAt = _createdAt, filename = Path.GetFileName(MediaURL),
            status, error = error?.Message
        }, JsonOptions.Indented));
    }

    public void RemoveIfEmpty()
    {
        try
        {
            if (!Directory.Exists(DirectoryURL)) return;
            if (Directory.EnumerateFileSystemEntries(DirectoryURL).Any(path => Path.GetFileName(path) != "session.json")) return;
            File.Delete(Path.Combine(DirectoryURL, "session.json"));
            Directory.Delete(DirectoryURL);
        }
        catch (IOException ex) { Log.Warn(ex.Message); }
        catch (UnauthorizedAccessException ex) { Log.Warn(ex.Message); }
    }

    private static string Resolve(string path)
    {
        string resolved = Path.GetPathRoot(path)!;
        foreach (var part in path[resolved.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
        {
            var next = Path.Combine(resolved, part);
            FileSystemInfo info = Directory.Exists(next) ? new DirectoryInfo(next) : new FileInfo(next);
            resolved = info.Exists ? info.ResolveLinkTarget(true)?.FullName ?? next : next;
        }
        return resolved;
    }
}
