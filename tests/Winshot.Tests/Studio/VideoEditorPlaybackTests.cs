using System.Windows.Threading;

namespace Winshot.Tests.Studio;

public sealed class VideoEditorPlaybackTests
{
    [Fact]
    public async Task PlayAtTrimEndStartsAtTrimStartAndPausesAtEndOnTheSourceClock()
    {
        using var folder = new VideoTimelineMediaTests.TestFolder();
        string input = folder.PathFor("preview.mp4");
        VideoTimelineMediaTests.WriteMovie(input, 0, n => 20 + n * 7);
        using var source = VideoSourceSnapshot.Prepare(input, workspaceRoot: folder.PathFor("sources"));
        var prepared = await PreparedVideoSource.Load(source);
        var project = new VideoProject(prepared.Duration, new VideoLook()) { TrimStart = 0.35, TrimEnd = 0.85 };
        project.Cuts.Add(new(0.45, 0.55));
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            var ui = Dispatcher.CurrentDispatcher;
            Exception? failure = null;
            ui.UnhandledException += (_, args) =>
            {
                args.Handled = true;
                failure = args.Exception;
                ui.BeginInvokeShutdown(DispatcherPriority.Background);
            };
            try
            {
                using var playback = new VideoEditorPlayback(new VideoRenderPlanner(prepared), () => project);
                var reported = new List<double>();
                bool ready = false, played = false, reachedEnd = false;
                playback.OnTime = reported.Add;
                playback.OnFrame = bitmap =>
                {
                    if (ready) return;
                    ready = true;
                    Assert.Equal(80, bitmap.PixelWidth);
                    playback.Seek(project.TrimEnd, playback.Play);
                };
                playback.OnPlayStateChange = playing =>
                {
                    if (playing) { played = true; return; }
                    if (!played) return;
                    ui.BeginInvoke(DispatcherPriority.Background, () =>
                    {
                        Assert.False(playback.IsPlaying);
                        Assert.Equal(project.TrimEnd, playback.CurrentSourceTime, 8);
                        Assert.Contains(reported, t => Math.Abs(t - project.TrimStart) < 1e-8);
                        Assert.DoesNotContain(reported, t => t > 0.45 && t < 0.55);
                        reachedEnd = true;
                        ui.BeginInvokeShutdown(DispatcherPriority.Background);
                    });
                };
                playback.OnError = message =>
                {
                    failure = new InvalidOperationException(message);
                    ui.BeginInvokeShutdown(DispatcherPriority.Background);
                };
                var timeout = new DispatcherTimer { Interval = TimeSpan.FromSeconds(6) };
                timeout.Tick += (_, _) =>
                {
                    failure = new TimeoutException("Studio playback did not finish.");
                    ui.BeginInvokeShutdown(DispatcherPriority.Background);
                };
                timeout.Start();
                Dispatcher.Run();
                timeout.Stop();
                playback.DisposeAsync().AsTask().GetAwaiter().GetResult();
                if (failure is not null) done.TrySetException(failure);
                else if (reachedEnd) done.TrySetResult();
            }
            catch (Exception e) { done.TrySetException(e); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        await done.Task.WaitAsync(TimeSpan.FromSeconds(8));
    }
}
