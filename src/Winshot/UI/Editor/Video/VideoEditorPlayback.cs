using System.Diagnostics;
using System.Runtime.InteropServices;

using NAudio.Wave;

namespace Winshot;

/// <summary>Studio transport. All times exposed to the UI are source-media seconds.</summary>
public sealed class VideoEditorPlayback : IDisposable, IAsyncDisposable
{
    private readonly VideoEditorDocument? document;
    private readonly Func<VideoProject> project;
    private readonly Dispatcher dispatcher;
    private readonly DispatcherTimer timer;
    private readonly CancellableRenderQueue renders = new();
    private readonly StudioFrameReaderPool readers = new(); // used on the render queue only
    private readonly Stopwatch clock = new();
    private readonly VideoSourceSnapshot lease;
    private readonly Guid? observerID;
    private CancellationTokenSource? rebuildCancellation;
    private CancellationTokenSource? frameCancellation;
    private CancellationTokenSource? audioCancellation;
    private EffectsVideoCompositor? workerCompositor;
    private VideoCompositionBuilder.Result? processing;
    private StudioPlaybackAudio? audio;
    private int revision;
    private int requestedFrame;
    private bool scheduled;
    private bool disposed;
    private Task teardown = Task.CompletedTask;
    private bool framePending;
    private double lastRenderedTime = double.NaN;
    private double compositionTime;
    private double previewScale = 0.5;
    private VideoRenderPlanner.Options options = new();

    public VideoRenderPlanner Planner { get; }
    public Action<double>? OnTime { get; set; }
    public Action<bool>? OnPlayStateChange { get; set; }
    public Action<string>? OnError { get; set; }
    public Action<BitmapSource>? OnFrame { get; set; }
    public double CurrentSourceTime { get; private set; }
    public bool IsPlaying { get; private set; }

    public double PreviewScale
    {
        get => previewScale;
        set
        {
            if (!double.IsFinite(value) || value <= 0 || Math.Abs(value - previewScale) <= 0.001) return;
            previewScale = value;
            ScheduleRebuild();
        }
    }

    public VideoRenderPlanner.Options Options
    {
        get => options;
        set { if (options != value) { options = value; ScheduleRebuild(); } }
    }

    public VideoEditorPlayback(VideoEditorDocument document) : this(new VideoRenderPlanner(document), () => document.Project)
    {
        this.document = document;
        observerID = document.Observe(change =>
        {
            if ((change & (VideoEditChange.Timing | VideoEditChange.Render | VideoEditChange.Segments)) != 0)
                ScheduleRebuild();
            if (audio is not null) audio.Muted = project().Muted;
        });
    }

    public VideoEditorPlayback(VideoRenderPlanner planner, Func<VideoProject> project)
    {
        Planner = planner;
        this.project = project;
        dispatcher = Dispatcher.CurrentDispatcher;
        lease = planner.Source.Snapshot.Retain();
        timer = new DispatcherTimer(TimeSpan.FromSeconds(1d / 60), DispatcherPriority.Render, (_, _) => Tick(), dispatcher);
        timer.Stop();
        ScheduleRebuild();
    }

    private void ScheduleRebuild()
    {
        if (scheduled || disposed) return;
        scheduled = true;
        dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
        {
            scheduled = false;
            if (!disposed) Rebuild();
        });
    }

    public void Rebuild(bool forceItem = false)
    {
        if (disposed) return;
        var snapshot = project().Copy();
        if (snapshot is null) return;
        TryCancel(rebuildCancellation);
        TryCancel(frameCancellation);
        var cancellation = new CancellationTokenSource();
        rebuildCancellation = cancellation;
        int build = ++revision;
        var renderOptions = options with { Scale = previewScale };
        var next = renders.Submit(token =>
        {
            var processed = Planner.Processed(snapshot, 0, Planner.Source.Duration, includeAudio: true);
            processed = processed with { Source = processed.Source with { Snapshot = lease } };
            var instruction = Planner.VideoComposition(snapshot, processed, renderOptions, cancellationToken: token);
            var replacement = new EffectsVideoCompositor(instruction, readers);
            if (token.IsCancellationRequested)
            {
                replacement.Dispose();
                token.ThrowIfCancellationRequested();
            }
            workerCompositor?.Dispose();
            workerCompositor = replacement;
            return processed;
        }, cancellation.Token);
        _ = FinishRebuild(next, build, forceItem, cancellation);
    }

    private async Task FinishRebuild(Task<VideoCompositionBuilder.Result> next, int build, bool forceItem,
        CancellationTokenSource cancellation)
    {
        try
        {
            var processed = await next.ConfigureAwait(false);
            await dispatcher.InvokeAsync(() =>
            {
                if (disposed || build != revision) return;
                bool topologyChange = forceItem || processing is null || !processing.Pieces.SequenceEqual(processed.Pieces);
                processing = processed;
                if (topologyChange)
                {
                    compositionTime = processed.TimeMap.CompositionTime(CurrentSourceTime);
                    clock.Restart();
                    if (IsPlaying) StartAudio();
                }
                RequestFrame(force: true);
            });
        }
        catch (OperationCanceledException) { }
        catch (Exception e) { ReportError(e, build); }
        finally
        {
            if (!dispatcher.HasShutdownStarted)
                await dispatcher.InvokeAsync(() =>
                {
                    if (rebuildCancellation == cancellation) rebuildCancellation = null;
                    cancellation.Dispose();
                });
            else cancellation.Dispose();
        }
    }

    public void TogglePlay()
    {
        if (IsPlaying) Pause();
        else Play();
    }

    public void Play()
    {
        if (disposed || IsPlaying) return;
        var current = project();
        if (CurrentSourceTime >= current.TrimEnd - 0.05 || CurrentSourceTime < current.TrimStart - 0.001)
            Seek(current.TrimStart);
        IsPlaying = true;
        clock.Restart();
        StartAudio();
        timer.Start();
        OnPlayStateChange?.Invoke(true);
    }

    public void Pause()
    {
        if (!IsPlaying) return;
        compositionTime = ReadClock();
        clock.Reset();
        IsPlaying = false;
        timer.Stop();
        StopAudio();
        OnPlayStateChange?.Invoke(false);
    }

    public void Seek(double time, Action? completion = null)
    {
        if (disposed || !double.IsFinite(time)) return;
        CurrentSourceTime = Math.Clamp(time, 0, Planner.Source.Duration);
        compositionTime = processing?.TimeMap.CompositionTime(CurrentSourceTime) ?? CurrentSourceTime;
        clock.Restart();
        if (IsPlaying) StartAudio();
        OnTime?.Invoke(CurrentSourceTime);
        RequestFrame(force: true, completion);
    }

    public void Step(int frames)
    {
        Pause();
        var p = project();
        Seek(Math.Clamp(CurrentSourceTime + Planner.Source.FrameDuration * frames, p.TrimStart, p.TrimEnd));
    }

    public double OutputTime(double time)
    {
        var p = project();
        double elapsed = 0;
        foreach (var piece in VideoRenderPlanner.Pieces(p, p.TrimStart, p.TrimEnd))
        {
            if (piece.Kind == VideoSpeeds.PieceKind.Freeze)
            {
                if (time > piece.SrcStart) elapsed += piece.CompositionDuration;
                continue;
            }
            if (time >= piece.SrcEnd) { elapsed += piece.CompositionDuration; continue; }
            if (time > piece.SrcStart) elapsed += (time - piece.SrcStart) / piece.Factor;
            break;
        }
        return elapsed;
    }

    private void Tick()
    {
        if (!IsPlaying || processing is not { } current) return;
        double time = Math.Min(ReadClock(), current.Duration);
        double source = current.TimeMap.SourceTime(time);
        var p = project();
        if (source >= p.TrimEnd - 0.0005 || time >= current.Duration)
        {
            Pause();
            CurrentSourceTime = p.TrimEnd;
            compositionTime = current.TimeMap.CompositionTime(CurrentSourceTime);
            RequestFrame(force: true);
        }
        else
        {
            CurrentSourceTime = source;
            RequestFrame(force: false);
        }
        OnTime?.Invoke(CurrentSourceTime);
    }

    private double ReadClock()
    {
        if (!IsPlaying) return compositionTime;
        if (audio?.Position is double position) return position;
        // Hold the first frame while WASAPI opens so the first audio sample and video share a start.
        return audioCancellation is not null ? compositionTime : compositionTime + clock.Elapsed.TotalSeconds;
    }

    private void RequestFrame(bool force, Action? completion = null)
    {
        if (processing is null) { completion?.Invoke(); return; }
        if (!force && framePending) return;
        double at = ReadClock();
        double period = Planner.Source.FrameDuration;
        if (!force)
        {
            at = Math.Floor(at / period) * period;
            if (at == lastRenderedTime) return;
        }
        TryCancel(frameCancellation);
        var cancellation = new CancellationTokenSource();
        frameCancellation = cancellation;
        int frame = ++requestedFrame, build = revision;
        framePending = true;
        var task = renders.Submit(token => workerCompositor?.Render(at, token), cancellation.Token);
        _ = PresentFrame(task, at, frame, build, completion, cancellation);
    }

    private async Task PresentFrame(Task<BitmapSource?> task, double at, int frame, int build, Action? completion,
        CancellationTokenSource cancellation)
    {
        try
        {
            var image = await task.ConfigureAwait(false);
            await dispatcher.InvokeAsync(() =>
            {
                if (disposed || frame != requestedFrame || build != revision) return;
                if (image is not null)
                {
                    lastRenderedTime = at;
                    OnFrame?.Invoke(image);
                }
                completion?.Invoke();
            });
        }
        catch (OperationCanceledException) { }
        catch (Exception e) { ReportError(e, build); }
        finally
        {
            if (!dispatcher.HasShutdownStarted)
                await dispatcher.InvokeAsync(() =>
                {
                    if (frameCancellation == cancellation)
                    {
                        frameCancellation = null;
                        framePending = false;
                    }
                    cancellation.Dispose();
                });
            else cancellation.Dispose();
        }
    }

    private void StartAudio()
    {
        StopAudio();
        if (processing is not { IncludeAudio: true } current) return;
        var request = new CancellationTokenSource();
        audioCancellation = request;
        double start = compositionTime;
        bool muted = project().Muted;
        var pending = Task.Run(() =>
        {
            request.Token.ThrowIfCancellationRequested();
            using var source = lease.Retain();
            return new StudioPlaybackAudio(current with { Source = current.Source with { Snapshot = source } }, start, muted);
        });
        _ = FinishAudio(pending, request);
    }

    private async Task FinishAudio(Task<StudioPlaybackAudio> pending, CancellationTokenSource request)
    {
        StudioPlaybackAudio? device = null;
        try { device = await pending.ConfigureAwait(false); }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            Log.Debug($"Studio playback will use the system timer: {e.Message}");
        }
        catch (OperationCanceledException) { }
        try
        {
            if (dispatcher.HasShutdownStarted) return;
            await dispatcher.InvokeAsync(() =>
            {
                if (disposed || audioCancellation != request) return;
                audioCancellation = null;
                clock.Restart();
                if (device is null) return;
                device.Muted = project().Muted;
                try
                {
                    device.Play();
                    audio = device;
                    device = null;
                }
                catch (Exception e) { Log.Debug($"Studio could not start the audio device: {e.Message}"); }
            });
        }
        finally
        {
            device?.Dispose();
            request.Dispose();
        }
    }

    private void StopAudio()
    {
        TryCancel(audioCancellation);
        audioCancellation = null;
        if (audio is { } previous)
        {
            audio = null;
            previous.Cancel();
            _ = Task.Run(previous.Dispose);
        }
    }

    private void ReportError(Exception error, int build)
    {
        if (dispatcher.HasShutdownStarted) return;
        dispatcher.BeginInvoke(() =>
        {
            if (disposed || build != revision) return;
            Pause();
            OnError?.Invoke(error.Message);
        });
    }

    private static void TryCancel(CancellationTokenSource? cancellation)
    {
        try { cancellation?.Cancel(); }
        catch (ObjectDisposedException) { } // Dispatcher shutdown can race with a worker's final cleanup.
    }

    public void TearDown() => Dispose();

    public void Dispose()
    {
        if (disposed) return;
        Pause();
        disposed = true;
        if (observerID is Guid id) document?.RemoveObserver(id);
        TryCancel(rebuildCancellation);
        TryCancel(frameCancellation);
        _ = renders.CancelPending();
        teardown = renders.Submit(_ =>
        {
            try
            {
                workerCompositor?.Dispose();
                readers.Dispose();
            }
            finally
            {
                workerCompositor = null;
                lease.Dispose();
            }
            return true;
        });
    }

    public async ValueTask DisposeAsync()
    {
        Dispose();
        await teardown.ConfigureAwait(false);
    }
}

internal sealed class StudioPlaybackAudio : IDisposable
{
    private readonly Provider provider;
    private readonly WasapiPlayer output;
    private readonly double start;
    private long initialPosition;

    public StudioPlaybackAudio(VideoCompositionBuilder.Result processed, double start, bool muted)
    {
        this.start = start;
        provider = new Provider(processed, start) { Muted = muted };
        try
        {
            output = new WasapiPlayerBuilder().WithLatency(45).Build();
            output.Init(provider);
        }
        catch
        {
            output?.Dispose();
            provider.Dispose();
            throw;
        }
    }

    public bool Muted { set => provider.Muted = value; }

    public double? Position
    {
        get
        {
            try
            {
                if (output.PlaybackState != PlaybackState.Playing) return null;
                return start + Math.Max(0, output.GetPosition() - initialPosition) /
                    (double)output.OutputWaveFormat.AverageBytesPerSecond;
            }
            catch (COMException) { return null; }
        }
    }

    public void Play()
    {
        initialPosition = output.GetPosition();
        output.Play();
    }

    public void Cancel() => provider.Cancel();

    public void Dispose()
    {
        output.Dispose();
        provider.Dispose();
    }

    private sealed class Provider : IWaveProvider, IDisposable
    {
        private readonly VideoSourceSnapshot lease;
        private readonly StudioTimelineAudio reader;
        private readonly CancellationTokenSource stopping = new();
        private long frame;
        private int[] mixed = [];
        private short[] samples = [];
        public volatile bool Muted;
        public WaveFormat WaveFormat { get; } = new(MediaExportPump.AudioSampleRate, 16, MediaExportPump.AudioChannels);

        public Provider(VideoCompositionBuilder.Result processed, double start)
        {
            frame = (long)Math.Round(start * WaveFormat.SampleRate);
            lease = processed.Source.Snapshot.Retain();
            try { reader = new StudioTimelineAudio(processed); }
            catch { lease.Dispose(); throw; }
        }

        public int Read(byte[] buffer, int offset, int count) => Read(buffer.AsSpan(offset, count));

        public int Read(Span<byte> buffer)
        {
            int count = buffer.Length;
            var output = MemoryMarshal.Cast<byte, short>(buffer);
            if (Muted || stopping.IsCancellationRequested) output.Clear();
            else
            {
                if (mixed.Length < output.Length) mixed = new int[output.Length];
                if (samples.Length < output.Length) samples = new short[output.Length];
                Array.Clear(mixed, 0, output.Length);
                try
                {
                    for (int track = 0; track < reader.TrackCount; track++)
                    {
                        reader.Read(track, frame, samples.AsSpan(0, output.Length), stopping.Token);
                        for (int i = 0; i < output.Length; i++) mixed[i] += samples[i];
                    }
                    for (int i = 0; i < output.Length; i++)
                        output[i] = (short)Math.Clamp(mixed[i], short.MinValue, short.MaxValue);
                }
                catch (OperationCanceledException) { output.Clear(); }
            }
            frame += count / WaveFormat.BlockAlign;
            return count;
        }

        public void Cancel() => stopping.Cancel();

        public void Dispose()
        {
            stopping.Dispose();
            reader.Dispose();
            lease.Dispose();
        }
    }
}
