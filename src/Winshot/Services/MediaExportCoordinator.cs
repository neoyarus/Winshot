namespace Winshot;

public sealed class MediaExportCancellation
{
    private enum State { Running, Cancelled, Publishing, Finished }
    private readonly object gate = new();
    private State state;
    public bool CanCancel { get { lock (gate) return state == State.Running; } }
    public bool IsCancelled { get { lock (gate) return state == State.Cancelled; } }

    public bool Cancel()
    {
        lock (gate)
        {
            if (state != State.Running) return false;
            state = State.Cancelled;
            return true;
        }
    }

    public void Check()
    {
        if (IsCancelled) throw new OperationCanceledException();
    }

    public void BeginPublication()
    {
        lock (gate)
        {
            Check();
            if (state != State.Running) throw new InvalidOperationException("Output publication has already started.");
            state = State.Publishing;
        }
    }

    internal bool Finish()
    {
        lock (gate)
        {
            bool cancelled = state == State.Cancelled;
            state = State.Finished;
            return cancelled;
        }
    }
}

/// <summary>Tracks export jobs until their workers and completion callbacks finish.</summary>
public sealed class MediaExportCoordinator
{
    public static MediaExportCoordinator Shared { get; } = new();
    private readonly object gate = new();
    private readonly HashSet<Job> jobs = [];
    private TaskCompletionSource? idle;
    public bool HasActiveJobs => ActiveCount > 0;
    public int ActiveCount { get { lock (gate) return jobs.Count; } }

    public sealed class Job
    {
        public Guid Id { get; } = Guid.NewGuid();
        public string Title { get; }
        public string Status { get; }
        public MediaExportCancellation Cancellation { get; } = new();
        public double? Progress { get; private set; }
        public bool IsCancelling { get; private set; }
        public bool IsFinished { get; private set; }
        public bool CanCancel => Cancellation.CanCancel;
        public Action? OnChange { get; set; }

        internal Job(string title, string status) => (Title, Status) = (title, status);

        public void Cancel()
        {
            if (Cancellation.Cancel()) IsCancelling = true;
            OnChange?.Invoke();
        }

        internal void Report(double value)
        {
            if (IsFinished || IsCancelling || !double.IsFinite(value)) return;
            Progress = Math.Max(Progress ?? 0, Math.Clamp(value, 0, 1));
            OnChange?.Invoke();
        }

        internal Exception? Finish(Exception? error)
        {
            if (Cancellation.Finish()) error = new OperationCanceledException();
            IsFinished = true;
            try { OnChange?.Invoke(); }
            catch (Exception ex) { Log.Error("Media export status callback failed", ex); }
            finally { OnChange = null; }
            return error;
        }
    }

    public Job Start(string title, string status, Func<MediaExportCancellation, Action<double>, Task> operation,
        Action<Exception?>? completion = null)
    {
        var job = new Job(title, status);
        var dispatcher = Application.Current?.Dispatcher;
        lock (gate)
        {
            if (jobs.Count == 0) idle = new(TaskCreationOptions.RunContinuationsAsynchronously);
            jobs.Add(job);
        }
        if (dispatcher is not null) dispatcher.BeginInvoke(() => _ = Run());
        else _ = Task.Run(Run);
        return job;

        async Task Run()
        {
            Exception? error = null;
            try
            {
                job.Cancellation.Check();
                await operation(job.Cancellation, value =>
                {
                    if (dispatcher is not null) dispatcher.BeginInvoke(() => job.Report(value));
                    else job.Report(value);
                });
            }
            catch (Exception ex) { error = ex; }
            try { completion?.Invoke(job.Finish(error)); }
            catch (Exception ex) { Log.Error("Media export completion failed", ex); }
            finally
            {
                lock (gate)
                    if (jobs.Remove(job) && jobs.Count == 0) idle?.TrySetResult();
            }
        }
    }

    public Task WaitUntilIdle()
    {
        lock (gate) return jobs.Count == 0 ? Task.CompletedTask : idle!.Task;
    }
}

public static class MediaExportIO
{
    public static Task<T> Perform<T>(Func<T> work) => Task.Run(work);
    public static Task Perform(Action work) => Task.Run(work);
}
