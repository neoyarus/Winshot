namespace Winshot;

/// <summary>Stages and flushes a replacement on the destination's volume before publishing.</summary>
public sealed class AtomicMediaSave : IDisposable
{
    public string DestinationURL { get; }
    public string StagingURL { get; }
    private readonly string stagingDirectory;

    public AtomicMediaSave(string destinationURL)
    {
        DestinationURL = Path.GetFullPath(destinationURL);
        string parent = Path.GetDirectoryName(DestinationURL)!;
        if (!Directory.Exists(parent)) throw new DirectoryNotFoundException(parent);
        stagingDirectory = Path.Combine(parent, $".winshot-stage-{Guid.NewGuid():N}");
        var directory = Directory.CreateDirectory(stagingDirectory);
        try { directory.Attributes |= FileAttributes.Hidden; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Log.Debug(ex.Message); }
        StagingURL = Path.Combine(stagingDirectory, Path.GetFileName(DestinationURL));
    }

    public void CopySource(string sourceURL, bool allowClone = true, Action? checkCancellation = null, Action<double>? progress = null)
    {
        checkCancellation?.Invoke();
        using var input = new FileStream(sourceURL, FileMode.Open, FileAccess.Read, FileShare.Read, 1024 * 1024, FileOptions.SequentialScan);
        long length = input.Length;
        if (length <= 0) throw new InvalidDataException("The source file is empty.");
        using var output = new FileStream(StagingURL, FileMode.CreateNew, FileAccess.Write, FileShare.None);
        var buffer = new byte[1024 * 1024];
        int lastPercent = -1;
        while (input.Position < length)
        {
            checkCancellation?.Invoke();
            int count = input.Read(buffer, 0, (int)Math.Min(buffer.Length, length - input.Position));
            if (count == 0) throw new EndOfStreamException();
            output.Write(buffer, 0, count);
            double fraction = (double)input.Position / length;
            int percent = (int)(fraction * 100);
            if (percent == lastPercent) continue;
            lastPercent = percent;
            progress?.Invoke(fraction);
        }
        checkCancellation?.Invoke();
        if (input.Length != length) throw new InvalidDataException("The source file changed during the copy.");
    }

    public void Commit(bool overwritingExisting = true, Action? beforePublish = null) =>
        CommitTo(DestinationURL, overwritingExisting, beforePublish);

    internal void CommitTo(string destination, bool overwrite, Action? beforePublish = null)
    {
        using (var stream = new FileStream(StagingURL, FileMode.Open, FileAccess.Write, FileShare.None))
        {
            if (stream.Length == 0) throw new InvalidDataException("The output file is empty.");
            stream.Flush(flushToDisk: true);
        }
        beforePublish?.Invoke();
        File.Move(StagingURL, destination, overwrite);
    }

    public void Dispose()
    {
        try { Directory.Delete(stagingDirectory, recursive: true); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }
}

/// <summary>Owns a temporary input until all consumers have released their leases.</summary>
public sealed class TemporaryMediaLease : IDisposable
{
    private readonly string url;
    private readonly string cleanupURL;
    private readonly TemporaryMediaLease? retainedLease;
    private readonly IDisposable? retainedFileHandle;
    private readonly object gate = new();
    private bool preserve;
    private bool disposed;
    private int references = 1;

    public TemporaryMediaLease(string url, string? cleanupURL = null, TemporaryMediaLease? retaining = null,
        IDisposable? retainingFileHandle = null)
    {
        this.url = Path.GetFullPath(url);
        this.cleanupURL = Path.GetFullPath(cleanupURL ?? url);
        retainedFileHandle = retainingFileHandle;
        retainedLease = retaining;
        retainedLease?.AddReference();
    }

    public IDisposable Retain()
    {
        AddReference();
        return new Reference(this);
    }

    public void Preserve(string destination)
    {
        retainedLease?.Preserve(destination);
        if (string.Equals(Resolve(url), Resolve(destination), StringComparison.OrdinalIgnoreCase))
            lock (gate) preserve = true;
    }

    private static string Resolve(string path)
    {
        try { return File.ResolveLinkTarget(path, true)?.FullName ?? Path.GetFullPath(path); }
        catch (IOException) { return Path.GetFullPath(path); }
    }

    private void AddReference()
    {
        lock (gate)
        {
            if (references == 0) throw new ObjectDisposedException(nameof(TemporaryMediaLease));
            references++;
        }
    }

    private void Release()
    {
        bool shouldDelete;
        lock (gate)
        {
            if (--references != 0) return;
            shouldDelete = !preserve;
        }
        _ = Task.Run(() =>
        {
            try
            {
                retainedFileHandle?.Dispose();
                if (!shouldDelete) return;
                if (Directory.Exists(cleanupURL)) Directory.Delete(cleanupURL, recursive: true);
                else File.Delete(cleanupURL);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                Log.Warn($"Temporary media cleanup failed: {ex.Message}");
            }
            finally { retainedLease?.Release(); }
        });
    }

    public void Dispose()
    {
        lock (gate)
        {
            if (disposed) return;
            disposed = true;
        }
        Release();
    }

    private sealed class Reference(TemporaryMediaLease lease) : IDisposable
    {
        private TemporaryMediaLease? owner = lease;
        public void Dispose() => Interlocked.Exchange(ref owner, null)?.Release();
    }
}
