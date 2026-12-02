using System.Windows.Interop;
using Microsoft.Win32;

namespace Winshot;

public delegate void RecordingProgressCallback(int seconds);
public delegate void RecordingCompletionCallback(string? url, Exception? error);

public sealed class RecordingEngine
{
    private readonly Dispatcher _dispatcher;
    private readonly Func<RecordingConfiguration, RecordingFrameSource> _sourceFactory;
    private readonly bool _useMonitor;
    private readonly RecordingLifecycle _lifecycle = new();
    private readonly RecordingClock _clock = new();
    private readonly DispatcherTimer _progress;
    private Take? _take;

    public RecordingEngine(Func<RecordingConfiguration, RecordingFrameSource>? source = null)
    {
        _dispatcher = Application.Current?.Dispatcher ?? Dispatcher.CurrentDispatcher;
        _progress = new DispatcherTimer(DispatcherPriority.Normal, _dispatcher) { Interval = TimeSpan.FromSeconds(1) };
        _progress.Tick += (_, _) => UpdateProgress();
        _useMonitor = source is null;
        _sourceFactory = source ?? (configuration => new RecordingMonitorSource(configuration));
    }

    public RecordingLifecycle.State State => _lifecycle.CurrentState;
    public CursorTelemetryRecorder? CursorTelemetry => _take?.Telemetry;
    public Action<CursorTelemetryRecorder>? OnTelemetryStarted { get; set; }
    public VideoCameraRecorder? CameraRecorder { get; set; }
    public Action? OnCameraFinished { get; set; }
    public RecordingProgressCallback? OnProgress { get; set; }
    public RecordingCompletionCallback? OnCompletion { get; set; }
    public Action<bool>? OnPauseChanged { get; set; }

    public static Rect CropRect(Rect rect, Rect displayBounds) =>
        new(rect.X - displayBounds.X, rect.Y - displayBounds.Y, rect.Width, rect.Height);

    /// <summary>The selection is in global physical pixels.</summary>
    public void StartRecording(Rect rect, ScreenInfo screen, int? fpsOverride = null,
        IReadOnlyList<nint>? excludeWindowNumbers = null, bool editablePointer = false,
        nint? cameraWindowID = null, string? appName = null, IReadOnlyList<nint>? telemetryWindowNumbers = null)
    {
        _dispatcher.VerifyAccess();
        if (State != RecordingLifecycle.State.Idle) return;
        RecordingConfiguration config;
        try
        {
            var bounds = screen.PixelBounds;
            int fps = Defaults.Integer("recordingFPS");
            string template = Defaults.String(FilenameFormatter.RecordingUserDefaultsKey) ?? FilenameFormatter.DefaultRecordingTemplate;
            var exclusions = excludeWindowNumbers ?? [];
            var overlayHandles = telemetryWindowNumbers ?? FindPointerOverlayHandles(exclusions);
            var chrome = exclusions.Where(window => !overlayHandles.Contains(window)).ToList();
            if (cameraWindowID is nint camera && !chrome.Contains(camera)) chrome.Add(camera);
            config = new RecordingConfiguration(screen.HMonitor, rect, new Rect(bounds.X, bounds.Y, bounds.Width, bounds.Height),
                1, fpsOverride ?? (fps is >= 1 and <= 120 ? fps : 30), Defaults.Bool("recordMicAudio"),
                Defaults.Bool("recordSystemAudio"), Defaults.String("selectedMicDeviceUID"),
                chrome, TakeFilename(template, appName))
            {
                PointerRegion = rect, PointerScale = screen.Scale, HidesCursor = editablePointer,
                OverlaysInTelemetry = editablePointer, CameraWindowID = cameraWindowID,
                TelemetryWindows = overlayHandles
            };
        }
        catch (Exception ex)
        {
            OnCompletion?.Invoke(null, ex);
            return;
        }
        StartRecording(config);
    }

    private static IReadOnlyList<nint> FindPointerOverlayHandles(IReadOnlyList<nint> exclusions)
    {
        if (Application.Current is not { } app || exclusions.Count == 0) return [];
        return app.Windows.OfType<Window>()
            .Where(window => window is MouseHighlightOverlay or KeystrokeOverlay)
            .Select(window => new WindowInteropHelper(window).Handle)
            .Where(exclusions.Contains)
            .ToArray();
    }

    public static string TakeFilename(string template, string? appName, DateTimeOffset? date = null) =>
        FilenameFormatter.FormatRelativePath(template, Defaults.String(FilenameFormatter.RecordingNoAppUserDefaultsKey),
            appName: appName, date: date, fallback: FilenameFormatter.DefaultRecordingTemplate).LastOrDefault() ??
        $"Recording {(date ?? DateTimeOffset.Now):yyyy-MM-dd 'at' HH.mm.ss}";

    public void StartRecording(RecordingConfiguration configuration)
    {
        _dispatcher.VerifyAccess();
        if (_lifecycle.Begin() is not Guid id) return;
        _clock.Start(double.NaN);
        var take = new Take(id, CameraRecorder, OnCameraFinished);
        _take = take;
        var snapshot = configuration.Snapshot();
        take.Setup = _dispatcher.InvokeAsync(() => Prepare(snapshot, take)).Task.Unwrap();
    }

    private async Task Prepare(RecordingConfiguration configuration, Take take)
    {
        try
        {
            bool borderless = _useMonitor && await RecordingMonitorSource.RequestBorderless().WaitAsync(take.Cancel.Token);
            await Task.Run(async () =>
            {
                var token = take.Cancel.Token;
                token.ThrowIfCancellationRequested();
                var store = take.Store = new RecordingSessionStore(configuration.Filename);
                CheckDisk(store.DirectoryURL);
                take.Power = new RecordingPowerRequest();

                if (configuration.PointerRegion is Rect region)
                {
                    try
                    {
                        var header = new Winshot.CursorTelemetry.Header(
                            new Size(region.Width / configuration.PointerScale, region.Height / configuration.PointerScale),
                            new Size(configuration.PixelWidth, configuration.PixelHeight), configuration.FrameRate,
                            DateTimeOffset.UtcNow, configuration.HidesCursor, configuration.OverlaysInTelemetry);
                        take.Telemetry = new CursorTelemetryRecorder(Path.Combine(store.DirectoryURL, Winshot.CursorTelemetry.Filename), region, header);
                        take.Telemetry.OnFailure = () => _dispatcher.BeginInvoke(() =>
                        {
                            if (!_lifecycle.IsCurrent(take.ID)) return;
                            RestoreBakedPointer();
                        });
                        take.Telemetry.Start();
                    }
                    catch (Exception ex)
                    {
                        take.Telemetry?.Stop();
                        take.Telemetry = null;
                        Log.Warn($"Pointer recording unavailable: {ex.Message}");
                    }
                }

                if (take.Telemetry is null or { HasFailed: true })
                {
                    configuration.HidesCursor = false;
                    configuration.OverlaysInTelemetry = false;
                }
                foreach (var window in configuration.TelemetryWindows)
                    SetExcluded(window, configuration.OverlaysInTelemetry);

                foreach (var window in configuration.ExcludedWindows)
                {
                    bool cameraWindow = window == configuration.CameraWindowID;
                    bool exclude = cameraWindow ? take.Camera is not null : true;
                    SetExcluded(window, exclude);
                }
                take.Camera?.Open(store.DirectoryURL);
                if (take.Camera is { } camera && configuration.CameraWindowID is nint cameraID)
                    camera.OnFailure = () => SetExcluded(cameraID, false);
                token.ThrowIfCancellationRequested();

                var source = take.Source = _sourceFactory(configuration);
                if (source is RecordingMonitorSource monitor) monitor.Borderless = borderless;
                var writer = take.Writer = MP4WriterSession.Make(store.MediaURL, configuration.PixelWidth, configuration.PixelHeight,
                    configuration.FrameRate, configuration.SystemAudio, configuration.Microphone, ex => Fail(take, ex), time =>
                    {
                        take.Telemetry?.MarkStart(time);
                        take.Camera?.MarkStart(time);
                    }, source.Device, VideoQuality.High, fragmented: true);

                if (configuration.Microphone)
                {
                    take.Microphone = new MicrophoneCapture();
                    take.Microphone.Start(configuration.MicrophoneDeviceID, writer.HandleMicSample, ex => Fail(take, ex));
                }
                if (configuration.SystemAudio)
                    take.SystemAudio = await RecordingWasapiCapture.StartSystem(writer.HandleSystemAudioSample, ex => Fail(take, ex));

                token.ThrowIfCancellationRequested();
                if (source is RecordingMonitorSource gpuSource && writer.AcceptsGpuFrames)
                    gpuSource.GpuFrame = writer.HandleGpuFrame;
                source.Start((bgra, stride, time) => writer.HandleFrame(bgra, stride, time), ex => Fail(take, ex));
                // A failure callback can reach the dispatcher before WGC has started its session.
                if (take.Telemetry is { HasFailed: true }) RestoreBakedPointer();
                writer.CaptureDidStart();
                take.Heartbeat = new Timer(_ => writer.HandleHeartbeat(SampleBufferTiming.Ticks(RecordingClock.Now)), null, 250, 250);
                take.Disk = new Timer(_ =>
                {
                    try { CheckDisk(store.DirectoryURL); }
                    catch (Exception ex) { Fail(take, ex); }
                }, null, 2000, 2000);

                void RestoreBakedPointer()
                {
                    if (take.Source is RecordingMonitorSource screenSource) screenSource.ShowCursor();
                    foreach (var window in configuration.TelemetryWindows) SetExcluded(window, false);
                }
            }, take.Cancel.Token);

            if (!_lifecycle.DidStart(take.ID)) return;
            try
            {
                SystemEvents.PowerModeChanged += PowerModeChanged;
                take.WatchesPowerMode = true;
            }
            catch (InvalidOperationException ex) { Log.Warn(ex.Message); }
            _clock.Start(RecordingClock.Now);
            if (take.Telemetry is { HasFailed: false } telemetry) OnTelemetryStarted?.Invoke(telemetry);
            _progress.Start();
            UpdateProgress();
        }
        catch (OperationCanceledException) when (take.Cancel.IsCancellationRequested) { }
        catch (Exception ex) { StopRecording(ex); }
    }

    public void PauseRecording()
    {
        _dispatcher.VerifyAccess();
        if (!_lifecycle.Pause() || _take is not { } take) return;
        double now = RecordingClock.Now;
        _clock.Pause(now);
        take.Writer?.Pause(SampleBufferTiming.Ticks(now));
        take.Telemetry?.Pause();
        take.Camera?.Pause(now);
        _progress.Stop();
        UpdateProgress();
        OnPauseChanged?.Invoke(true);
    }

    public void ResumeRecording()
    {
        _dispatcher.VerifyAccess();
        if (!_lifecycle.Resume() || _take is not { } take) return;
        var pause = _clock.Resume(RecordingClock.Now);
        take.Writer?.Resume(pause);
        take.Telemetry?.Resume(pause);
        take.Camera?.Resume(pause);
        _progress.Start();
        UpdateProgress();
        OnPauseChanged?.Invoke(false);
    }

    public void StopRecording() => StopRecording(null);

    private void StopRecording(Exception? error)
    {
        _dispatcher.VerifyAccess();
        if (_take is not { } take) return;
        take.Error ??= error;
        if (_lifecycle.RequestStop() is null) return;
        _progress.Stop();
        take.Cancel.Cancel();
        double now = RecordingClock.Now;
        long ticks = SampleBufferTiming.Ticks(now);
        take.Writer?.RequestStop(ticks);
        take.Camera?.RequestStop(now);
        _ = Finish(take, ticks);
    }

    private async Task Finish(Take take, long stopTime)
    {
        // Yield even on a synchronous startup failure so Prepare is assigned before teardown.
        await Dispatcher.Yield();
        await take.Setup;
        if (take.WatchesPowerMode) SystemEvents.PowerModeChanged -= PowerModeChanged;
        if (take.Camera is not null)
        {
            try { take.CameraFinished?.Invoke(); }
            catch (Exception ex) { Log.Warn(ex.Message); }
        }

        var result = await Task.Run(async () =>
        {
            Exception? error = take.Error;
            string? url = null;
            void Dispose(IDisposable? resource)
            {
                try { resource?.Dispose(); }
                catch (Exception ex) { error ??= ex; }
            }

            take.Writer?.RequestStop(stopTime);
            Dispose(take.Heartbeat);
            Dispose(take.Disk);
            Dispose(take.Microphone);
            Dispose(take.SystemAudio);
            if (take.Source is RecordingMonitorSource monitor)
            {
                try { monitor.StopCapture(); }
                catch (Exception ex) { error ??= ex; }
            }
            take.Telemetry?.Stop();
            if (take.Camera is not null) await take.Camera.Finish();
            if (take.Writer is { } writer)
            {
                try { writer.FinishWriting(); url = take.Store!.MediaURL; }
                catch (Exception ex) { error ??= ex; }
                finally { Dispose(writer); }
            }
            else error ??= new InvalidOperationException(L("Recording stopped before it started. Nothing was captured."));
            Dispose(take.Source);
            Dispose(take.Power);
            if (take.Store is { } store)
            {
                try { store.Update(error is null ? "complete" : "interrupted", error); }
                catch (Exception ex) { Log.Error("Could not update the recording session", ex); }
                store.RemoveIfEmpty();
            }
            return (Url: url, Error: error);
        });

        if (!_lifecycle.Finish(take.ID)) return;
        take.Cancel.Dispose();
        _take = null;
        CameraRecorder = null;
        Exception? failure = result.Error;
        if (failure is not null && take.Store is { } store && File.Exists(store.MediaURL))
            failure = new IOException($"{failure.Message} {L("Original recording data is kept in Show Recordings in Finder.")}", failure);
        OnCompletion?.Invoke(result.Url, failure);
    }

    private void Fail(Take take, Exception error) => _dispatcher.BeginInvoke(() =>
    {
        if (_lifecycle.IsCurrent(take.ID)) StopRecording(error);
    });

    private void UpdateProgress() => OnProgress?.Invoke(SafeNumerics.Int(Math.Floor(_clock.Elapsed(RecordingClock.Now))));

    private void PowerModeChanged(object sender, PowerModeChangedEventArgs e)
    {
        if (e.Mode == PowerModes.Suspend && _take is { } take)
            Fail(take, new IOException(L("Recording stopped because Windows is going to sleep.")));
    }

    private static void SetExcluded(nint window, bool exclude)
    {
        if (!RecordingNative.SetWindowDisplayAffinity(window, exclude ? 0x11u : 0u))
            Log.Warn("A recording overlay could not change its capture exclusion.");
    }

    private static void CheckDisk(string directory)
    {
        if (new DriveInfo(Path.GetPathRoot(Path.GetFullPath(directory))!).AvailableFreeSpace < 256L * 1024 * 1024)
            throw new IOException(L("There is not enough free disk space to record."));
    }

    private sealed class Take(Guid id, VideoCameraRecorder? camera, Action? cameraFinished)
    {
        public readonly Guid ID = id;
        public readonly VideoCameraRecorder? Camera = camera;
        public readonly Action? CameraFinished = cameraFinished;
        public readonly CancellationTokenSource Cancel = new();
        public Task Setup = Task.CompletedTask;
        public RecordingFrameSource? Source;
        public MP4WriterSession? Writer;
        public RecordingSessionStore? Store;
        public RecordingPowerRequest? Power;
        public MicrophoneCapture? Microphone;
        public RecordingWasapiCapture? SystemAudio;
        public CursorTelemetryRecorder? Telemetry;
        public Timer? Heartbeat, Disk;
        public Exception? Error;
        public bool WatchesPowerMode;
    }
}
