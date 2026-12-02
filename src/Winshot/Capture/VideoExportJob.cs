namespace Winshot;

/// <summary>Single-use export. The job and its media lease can outlive the editor.</summary>
public sealed class VideoExportJob : IDisposable
{
    private readonly VideoSourceSnapshot lease;
    private readonly Action<VideoSourceSnapshot, string, CancellationToken, IProgress<double>?> run;
    private int state;

    internal VideoExportJob(VideoSourceSnapshot source, Action<VideoSourceSnapshot, string, CancellationToken, IProgress<double>?> run)
    {
        lease = source.Retain();
        this.run = run;
    }

    public Task Export(string outputURL, IProgress<double>? progress = null, CancellationToken cancellationToken = default,
        bool overwrite = false)
    {
        if (Interlocked.CompareExchange(ref state, 1, 0) != 0)
            throw new InvalidOperationException(L("The video could not be prepared for export."));
        return Task.Run(() =>
        {
            try
            {
                cancellationToken.ThrowIfCancellationRequested();
                if (!overwrite && File.Exists(outputURL)) throw new IOException("The output file already exists.");
                Publish(outputURL, overwrite, cancellationToken, progress);
                lease.DidSave(outputURL);
                progress?.Report(1);
            }
            finally
            {
                lease.Dispose();
                Volatile.Write(ref state, 2);
            }
        });
    }

    private void Publish(string output, bool overwrite, CancellationToken cancellation, IProgress<double>? progress)
    {
        AtomicMediaSave? save;
        try { save = new AtomicMediaSave(output); }
        catch (NotImplementedException) { save = null; } // Standalone area builds use the foundation publisher.
        using (save)
        {
            if (save is not null)
            {
                run(lease, save.StagingURL, cancellation, progress);
                save.Commit(overwrite, cancellation.ThrowIfCancellationRequested);
                return;
            }
        }
        string destination = Path.GetFullPath(output);
        string staging = Path.Combine(Path.GetDirectoryName(destination)!, $".winshot-studio-{Guid.NewGuid():N}{Path.GetExtension(destination)}");
        try
        {
            run(lease, staging, cancellation, progress);
            using (var file = new FileStream(staging, FileMode.Open, FileAccess.Write, FileShare.None))
            {
                if (file.Length == 0) throw new InvalidDataException("The output file is empty.");
                file.Flush(flushToDisk: true);
            }
            cancellation.ThrowIfCancellationRequested();
            if (overwrite) AtomicFile.Publish(staging, destination);
            else File.Move(staging, destination);
        }
        finally
        {
            try { File.Delete(staging); }
            catch (IOException ex) { Log.Warn(ex.Message); }
            catch (UnauthorizedAccessException ex) { Log.Warn(ex.Message); }
        }
    }

    public void Dispose()
    {
        if (Interlocked.CompareExchange(ref state, 2, 0) == 0) lease.Dispose();
    }
}
