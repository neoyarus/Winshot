namespace Winshot.Tests;

public sealed class MediaServicesTests
{
    [Fact]
    public void AtomicMediaSaveKeepsPriorOutputUntilACompleteReplacement()
    {
        using var directory = new ServicesTestDirectory();
        string source = directory.At("source.mp4"), destination = directory.At("out.mp4");
        byte[] input = new byte[2 * 1024 * 1024 + 7];
        new Random(125).NextBytes(input);
        File.WriteAllBytes(source, input);
        File.WriteAllText(destination, "previous recording");
        using var staged = new AtomicMediaSave(destination);
        var fractions = new List<double>();
        staged.CopySource(source, false, progress: fractions.Add);
        Assert.Equal("previous recording", File.ReadAllText(destination));
        Assert.Equal(input, File.ReadAllBytes(staged.StagingURL));
        Assert.Equal(1, fractions[^1]);
        Assert.Throws<OperationCanceledException>(() => staged.Commit(beforePublish: () => throw new OperationCanceledException()));
        Assert.Equal("previous recording", File.ReadAllText(destination));
        Assert.Throws<IOException>(() => staged.Commit(overwritingExisting: false));
        Assert.Equal(input, File.ReadAllBytes(staged.StagingURL));
        staged.Commit();
        Assert.Equal(input, File.ReadAllBytes(source));
        Assert.Equal(input, File.ReadAllBytes(destination));
    }

    [Fact]
    public void AtomicSaveRefusesMissingOrEmptyOutput()
    {
        using var directory = new ServicesTestDirectory();
        string output = directory.At("out.gif");
        File.WriteAllText(output, "original");
        using var empty = new AtomicMediaSave(output);
        Assert.Throws<FileNotFoundException>(() => empty.Commit());
        File.WriteAllBytes(empty.StagingURL, []);
        Assert.Throws<InvalidDataException>(() => empty.Commit());
        Assert.Equal("original", File.ReadAllText(output));
    }

    [Fact]
    public async Task CoordinatorWaitsForCancelledWorkerAndCompletionFollowup()
    {
        var coordinator = new MediaExportCoordinator();
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var releaseWorker = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var followupStarted = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var releaseFollowup = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Exception? completionError = null;
        var job = coordinator.Start("job", "saving", async (cancellation, _) =>
        {
            started.SetResult();
            await releaseWorker.Task;
            cancellation.Check();
        }, error =>
        {
            completionError = error;
            coordinator.Start("followup", "saving", async (_, _) =>
            {
                followupStarted.SetResult();
                await releaseFollowup.Task;
            });
        });
        await started.Task.WaitAsync(TimeSpan.FromSeconds(15));
        job.Cancel();
        var idle = coordinator.WaitUntilIdle();
        Assert.True(job.IsCancelling);
        Assert.False(idle.IsCompleted);
        Assert.False(job.IsFinished);
        releaseWorker.SetResult();
        await followupStarted.Task.WaitAsync(TimeSpan.FromSeconds(15));
        Assert.IsAssignableFrom<OperationCanceledException>(completionError);
        Assert.True(job.IsFinished);
        Assert.False(idle.IsCompleted);
        releaseFollowup.SetResult();
        await idle.WaitAsync(TimeSpan.FromSeconds(15));
        Assert.False(coordinator.HasActiveJobs);
    }

    [Fact]
    public void PublicationAndCancellationCompeteForOneWinner()
    {
        for (int attempt = 0; attempt < 50; attempt++)
        {
            var cancellation = new MediaExportCancellation();
            bool publishing = false, cancelled = false;
            Parallel.Invoke(() =>
            {
                try { cancellation.BeginPublication(); publishing = true; }
                catch (OperationCanceledException) { }
            }, () => cancelled = cancellation.Cancel());
            Assert.True(publishing ^ cancelled);
            Assert.False(cancellation.CanCancel);
        }
    }

    [Fact]
    public async Task QuitIsRetriedOnceAfterWorkDrains()
    {
        var coordinator = new ApplicationTerminationCoordinator();
        var drained = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var terminated = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Assert.Equal(ApplicationTerminationCoordinator.TerminateReply.TerminateCancel,
            coordinator.Request(true, () => drained.Task, () => terminated.TrySetResult()));
        Assert.True(coordinator.IsWaiting);
        Assert.Equal(ApplicationTerminationCoordinator.TerminateReply.TerminateCancel,
            coordinator.Request(true, () => throw new InvalidOperationException(), () => throw new InvalidOperationException()));
        drained.SetResult();
        await terminated.Task.WaitAsync(TimeSpan.FromSeconds(15));
        Assert.False(coordinator.IsWaiting);
        Assert.Equal(ApplicationTerminationCoordinator.TerminateReply.TerminateNow,
            coordinator.Request(false, () => Task.CompletedTask, () => { }));
    }

    [Fact]
    public void CaptureSoundQueuesInOrderOnAWorker()
    {
        var events = new List<(bool Warmup, int Thread)>();
        int main = Environment.CurrentManagedThreadId;
        using var release = new ManualResetEventSlim();
        using var started = new ManualResetEventSlim();
        var sound = new CaptureSound(warm =>
        {
            started.Set();
            if (!release.Wait(TimeSpan.FromSeconds(15))) throw new TimeoutException();
            events.Add((warm, Environment.CurrentManagedThreadId));
        });
        sound.WarmUp();
        Assert.True(started.Wait(TimeSpan.FromSeconds(15)));
        sound.Play();
        sound.Play();
        Assert.Empty(events);
        release.Set();
        sound.Drain();
        Assert.Equal(new[] { true, false, false }, events.Select(e => e.Warmup));
        Assert.All(events, e => Assert.NotEqual(main, e.Thread));
    }

    [Fact]
    public void DeferredRestorationRejectsOlderAndDuplicateCallbacks()
    {
        var restoration = new DeferredRestoration<string>();
        restoration.Begin(["a", "a"]);
        ulong first = restoration.Schedule()!.Value;
        restoration.Begin(["a", "b"]);
        Assert.Null(restoration.Take(first));
        ulong second = restoration.Schedule()!.Value;
        restoration.Remove("a");
        Assert.Equal(new[] { "b" }, restoration.Take(second));
        Assert.Null(restoration.Take(second));

        restoration.Begin(["c"]);
        ulong third = restoration.Schedule()!.Value;
        Assert.Equal(new[] { "c" }, restoration.TakeNow());
        Assert.Null(restoration.Take(third));
        Assert.Null(restoration.Schedule());
    }

    [Fact]
    public void ScreenFallbackAlwaysGivesAUsableWorkArea()
    {
        Assert.True(ScreenInfo.PreferredVisibleFrame.Width > 0);
        Assert.True(ScreenInfo.PreferredVisibleFrame.Height > 0);
        if (ScreenInfo.All.Count == 0) Assert.Equal(new Rect(0, 0, 1440, 900), ScreenInfo.PreferredVisibleFrame);
        else Assert.Equal(ScreenInfo.All[0], ScreenInfo.Preferred);
    }
}
