namespace Winshot;

/// <summary>A private, stable copy. Keep one lease for every prepared reader or export.</summary>
public sealed class VideoSourceSnapshot : IDisposable
{
    private readonly Lease lease;
    private int disposed;
    public string OriginalURL { get; }
    public string MediaURL { get; }
    public static string TemporaryRootURL => Path.Combine(AppPaths.TempDirectory, "Editor Sources");

    private VideoSourceSnapshot(string original, string media, Lease lease)
    {
        OriginalURL = original;
        MediaURL = media;
        this.lease = lease;
    }

    public static VideoSourceSnapshot Prepare(string url, bool deleteOnClose = false, string? workspaceRoot = null,
        string? recordingRoot = null, CancellationToken cancellationToken = default, IProgress<double>? progress = null)
    {
        cancellationToken.ThrowIfCancellationRequested();
        string original = Path.GetFullPath(url);
        recordingRoot = Path.GetFullPath(recordingRoot ?? AppPaths.RecordingsDirectory);
        string sourcePath = File.ResolveLinkTarget(original, returnFinalTarget: true)?.FullName ?? original;
        string relative = Path.GetRelativePath(recordingRoot, sourcePath);
        bool durable = !Path.IsPathRooted(relative) && relative != ".." && !relative.StartsWith(".." + Path.DirectorySeparatorChar);
        string root = workspaceRoot ?? (durable ? Path.Combine(Path.GetDirectoryName(sourcePath)!, "Editor Sources") : TemporaryRootURL);
        string directory = Path.Combine(root, Guid.NewGuid().ToString());
        Directory.CreateDirectory(directory);
        string media = Path.Combine(directory, Path.GetFileName(original));
        FileStream? readerLock = null;
        try
        {
            readerLock = new FileStream(Path.Combine(directory, ".readers"), FileMode.CreateNew, FileAccess.ReadWrite, FileShare.None);
            using var source = new FileStream(sourcePath, FileMode.Open, FileAccess.Read, FileShare.Read, 1024 * 1024, FileOptions.SequentialScan);
            if (source.Length == 0) throw new InvalidDataException("The source file is empty.");
            var originalWriteTime = File.GetLastWriteTimeUtc(sourcePath);
            using (var output = new FileStream(media, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1024 * 1024))
            {
                byte[] buffer = new byte[1024 * 1024];
                int read;
                long copied = 0;
                while ((read = source.Read(buffer)) > 0)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    output.Write(buffer, 0, read);
                    copied += read;
                    progress?.Report((double)copied / source.Length);
                }
                output.Flush(flushToDisk: true);
            }
            cancellationToken.ThrowIfCancellationRequested();
            return new(original, media, new Lease(directory, readerLock, deleteOnClose && !durable ? original : null, durable,
                source.Length, originalWriteTime));
        }
        catch
        {
            readerLock?.Dispose();
            TryDelete(directory, true);
            throw;
        }
    }

    public VideoSourceSnapshot Retain()
    {
        lock (lease)
        {
            ObjectDisposedException.ThrowIf(disposed != 0, this);
            lease.References++;
            return new VideoSourceSnapshot(OriginalURL, MediaURL, lease);
        }
    }

    public void DidSave(string destination)
    {
        string fullPath = Path.GetFullPath(destination);
        lock (lease)
        {
            if (string.Equals(fullPath, OriginalURL, StringComparison.OrdinalIgnoreCase))
            {
                lease.DisposableOriginal = null;
                lease.KeepCopy = lease.Durable;
            }
            if (string.Equals(fullPath, MediaURL, StringComparison.OrdinalIgnoreCase)) lease.KeepCopy = true;
        }
    }

    public static int RemoveAbandonedTemporaryCopies(string? root = null, DateTimeOffset? now = null, TimeSpan? olderThan = null)
    {
        root ??= TemporaryRootURL;
        if (!Directory.Exists(root)) return 0;
        DateTimeOffset cutoff = (now ?? DateTimeOffset.UtcNow) - (olderThan ?? TimeSpan.FromDays(1));
        int removed = 0;
        foreach (var directory in new DirectoryInfo(root).EnumerateDirectories())
        {
            if (!Guid.TryParse(directory.Name, out _) || (directory.Attributes & FileAttributes.ReparsePoint) != 0 ||
                directory.LastWriteTimeUtc >= cutoff.UtcDateTime) continue;
            string marker = Path.Combine(directory.FullName, ".readers");
            try
            {
                using var stale = new FileStream(marker, FileMode.OpenOrCreate, FileAccess.ReadWrite,
                    FileShare.Delete);
                if (TryDelete(directory.FullName, true)) removed++;
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
        return removed;
    }

    private static bool TryDelete(string path, bool directory)
    {
        try
        {
            if (directory) Directory.Delete(path, recursive: true);
            else File.Delete(path);
            return true;
        }
        catch (IOException) { return false; }
        catch (UnauthorizedAccessException) { return false; }
    }

    public void Dispose()
    {
        Release();
        GC.SuppressFinalize(this);
    }

    ~VideoSourceSnapshot() => Release();

    private void Release()
    {
        lock (lease)
        {
            if (Interlocked.Exchange(ref disposed, 1) != 0 || --lease.References > 0) return;
            lease.ReaderLock.Dispose();
            if (!lease.KeepCopy) TryDelete(lease.Directory, true);
            if (lease.DisposableOriginal is { } original)
            {
                try
                {
                    var info = new FileInfo(original);
                    if (info.Exists && info.Length == lease.OriginalLength && info.LastWriteTimeUtc == lease.OriginalWriteTime)
                        TryDelete(original, false);
                }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }
    }

    private sealed class Lease(string directory, FileStream readerLock, string? disposableOriginal, bool durable,
        long originalLength, DateTime originalWriteTime)
    {
        public int References = 1;
        public string Directory { get; } = directory;
        public FileStream ReaderLock { get; } = readerLock;
        public string? DisposableOriginal { get; set; } = disposableOriginal;
        public bool Durable { get; } = durable;
        public long OriginalLength { get; } = originalLength;
        public DateTime OriginalWriteTime { get; } = originalWriteTime;
        public bool KeepCopy { get; set; }
    }
}
