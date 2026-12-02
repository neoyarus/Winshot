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
                using var save = new AtomicMediaSave(outputURL);
                run(lease, save.StagingURL, cancellationToken, progress);
                save.Commit(overwrite, cancellationToken.ThrowIfCancellationRequested);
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

    public void Dispose()
    {
        if (Interlocked.CompareExchange(ref state, 2, 0) == 0) lease.Dispose();
    }
}
