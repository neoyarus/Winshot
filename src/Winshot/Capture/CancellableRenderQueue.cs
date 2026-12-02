namespace Winshot;

/// <summary>Serial render requests. Cancellation finishes queued requests immediately.
/// A running request owns its result and is allowed to finish before cancellation drains it.</summary>
public sealed class CancellableRenderQueue
{
    private readonly object gate = new();
    private readonly HashSet<Request> requests = [];
    private Task tail = Task.CompletedTask;
    [ThreadStatic] private static CancellableRenderQueue? runningQueue;

    public Task<T> Submit<T>(Func<CancellationToken, T> work, CancellationToken cancellationToken = default)
    {
        var request = new Request<T>(work, cancellationToken);
        lock (gate)
        {
            requests.Add(request);
            tail = tail.ContinueWith(_ =>
            {
                var previous = runningQueue;
                runningQueue = this;
                try { request.Run(); }
                finally
                {
                    runningQueue = previous;
                    lock (gate) requests.Remove(request);
                }
            }, CancellationToken.None, TaskContinuationOptions.DenyChildAttach, TaskScheduler.Default);
        }
        return request.Result;
    }

    public void Submit(Action work, Action onCancel)
    {
        _ = Submit(_ => { work(); return true; }).ContinueWith(task =>
        {
            if (task.IsCanceled) onCancel();
        }, CancellationToken.None, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
    }

    public void CancelAll()
    {
        var complete = CancelPending();
        if (runningQueue != this) complete.GetAwaiter().GetResult();
    }

    public Task CancelPending()
    {
        lock (gate)
        {
            foreach (var request in requests) request.CancelIfPending();
            return tail;
        }
    }

    private abstract class Request
    {
        public abstract void Run();
        public abstract void CancelIfPending();
    }

    private sealed class Request<T> : Request
    {
        private readonly TaskCompletionSource<T> result = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private readonly Func<CancellationToken, T> work;
        private readonly CancellationToken token;
        private readonly CancellationTokenRegistration cancellation;
        private int state;

        public Request(Func<CancellationToken, T> work, CancellationToken token)
        {
            this.work = work;
            this.token = token;
            cancellation = token.Register(CancelIfPending);
        }

        public Task<T> Result => result.Task;

        public override void CancelIfPending()
        {
            if (Interlocked.CompareExchange(ref state, 2, 0) == 0) result.TrySetCanceled(token);
        }

        public override void Run()
        {
            try
            {
                if (Interlocked.CompareExchange(ref state, 1, 0) != 0) return;
                token.ThrowIfCancellationRequested();
                result.TrySetResult(work(token));
            }
            catch (OperationCanceledException e) { result.TrySetCanceled(e.CancellationToken); }
            catch (Exception e) { result.TrySetException(e); }
            finally
            {
                Volatile.Write(ref state, 2);
                cancellation.Dispose();
            }
        }
    }
}
