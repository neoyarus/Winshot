namespace Winshot.Tests.Studio;

public sealed class CancellableRenderQueueTests
{
    [Fact]
    public async Task PendingRequestsCancelImmediatelyWhileActiveWorkOwnsItsResult()
    {
        var queue = new CancellableRenderQueue();
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var release = new ManualResetEventSlim();
        var active = queue.Submit(_ =>
        {
            entered.TrySetResult();
            if (!release.Wait(TimeSpan.FromSeconds(5))) throw new TimeoutException();
            return 1;
        });
        await entered.Task.WaitAsync(TimeSpan.FromSeconds(5));
        var pending = queue.Submit<int>(_ => throw new InvalidOperationException(), CancellationToken.None);
        var drain = queue.CancelPending();
        try
        {
            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => pending);
            Assert.False(drain.IsCompleted);
        }
        finally { release.Set(); }
        Assert.Equal(1, await active);
        await drain;
        Assert.Equal(2, await queue.Submit(_ => 2));
    }

    [Fact]
    public async Task CancelFromWithinARenderDoesNotWaitForItself()
    {
        var queue = new CancellableRenderQueue();
        Assert.Equal(3, await queue.Submit(_ =>
        {
            queue.CancelAll();
            return 3;
        }).WaitAsync(TimeSpan.FromSeconds(5)));
    }
}
