using System.Diagnostics;

namespace Winshot;

public sealed partial class AppController
{
    private enum CaptureMode { Area, FullScreen, Ocr, Translate, Quick, Scroll, LastArea, RecordArea, RecordFullScreen, RecordGif }

    private readonly List<OverlayWindowController> _overlayControllers = [];
    private IReadOnlyList<ScreenInfo> _screens = [];
    private CancellationTokenSource? _captureCancellation;
    private bool _refreshCapturePathPending;
    private bool _restoreLastAreaPending;
    private bool _nextRecordingIsGif;
    private string? _capturedWindowTitle;
    private string? _capturedAppName;
    private IReadOnlyList<WindowInfo>? _captureWindowSnapshot;
    private Window? _countdownWindow;
    private DispatcherTimer? _countdownTimer;
    private long _captureStartedAt;

    private void CaptureScreen() => StartCapture(CaptureMode.Area);
    private void CaptureFullScreen() => StartCapture(CaptureMode.FullScreen);
    private void CaptureOCR() => StartCapture(CaptureMode.Ocr);
    private void QuickCapture() => StartCapture(CaptureMode.Quick);
    private void ScrollCapture() => StartCapture(CaptureMode.Scroll);
    private void CaptureLastArea() => StartCapture(CaptureMode.LastArea);
    private void RecordArea() => StartCapture(CaptureMode.RecordArea);
    private void RecordGIF() => StartCapture(CaptureMode.RecordGif);
    private void RecordFullScreen() => StartCapture(CaptureMode.RecordFullScreen);

    private void PrewarmCapturePath()
    {
        ScreenCaptureManager.Prewarm();
        _screens = ScreenInfo.All;
        OverlayWindowController.RebuildOverlayPool(_screens);
        _refreshCapturePathPending = false;
    }

    private void ScheduleOverlayWarmup()
    {
        var timer = new DispatcherTimer(DispatcherPriority.ApplicationIdle) { Interval = TimeSpan.FromSeconds(1.5) };
        timer.Tick += (_, _) =>
        {
            if (_launched && !_quitRequested &&
                (_captureCancellation != null || IsRecordingActive || _recordingStartPending))
                return;

            timer.Stop();
            if (_launched && !_quitRequested && _screens.FirstOrDefault() is { } screen)
                OverlayWindowController.PooledController(screen).WarmCaptureRendering();
        };
        timer.Start();
    }

    /// <summary>Picks where models run (CPU or a GPU) once Winshot has settled; the first time, and after a GPU or
    /// driver change, this times each for a few seconds in the background.</summary>
    private static void ScheduleInferenceDeviceChoice()
    {
        var timer = new DispatcherTimer(DispatcherPriority.ApplicationIdle) { Interval = TimeSpan.FromSeconds(20) };
        timer.Tick += (_, _) =>
        {
            timer.Stop();
            InferenceDevices.Start();
        };
        timer.Start();
    }

    private void ScreenParametersDidChange()
    {
        _refreshCapturePathPending = true;
        RefreshCapturePathIfIdle();
    }

    private void SystemDidWake() => ScreenParametersDidChange();

    private void RefreshCapturePathIfIdle()
    {
        if (_refreshCapturePathPending && _captureCancellation is null &&
            !IsRecordingActive && !_recordingStartPending && !_quitRequested)
        {
            PrewarmCapturePath();
            VideoMemoryTrim.Schedule();
        }
    }

    private void StartCapture(CaptureMode mode, string? targetLanguage = null)
    {
        if (_captureCancellation is not null || IsRecordingActive || _recordingStartPending || _quitRequested) return;

        _captureStartedAt = _pendingCaptureEntryTime ?? Stopwatch.GetTimestamp();
        var cancellation = _captureCancellation = new CancellationTokenSource();
        _restoreLastAreaPending = mode == CaptureMode.LastArea;
        _nextRecordingIsGif = mode == CaptureMode.RecordGif;
        RememberForeground();
        NativeMenu.Cancel();
        _capturedWindowTitle = null;
        _capturedAppName = null;
        _captureWindowSnapshot = null;
        if (_screens.Count == 0) _screens = ScreenInfo.All;

        if (!Defaults.Bool("rememberLastTool", true))
        {
            OverlayView.ResetRememberedTool();
            foreach (var key in new[] { "effectsPreset", "effectsBrightness", "effectsContrast", "effectsSaturation", "effectsSharpness" })
                Defaults.Remove(key);
            Defaults.Set("beautifyEnabled", false);
        }

        StashBackgroundWindows();
        foreach (var thumbnail in _thumbnailControllers) thumbnail.HideWindow();

        var pointer = ScreenInfo.CursorGlobalPixel;
        var screen = _screens.FirstOrDefault(s => s.ContainsGlobalPixel(pointer)) ?? _screens.FirstOrDefault();
        var delay = Defaults.Integer("captureDelaySeconds");
        if (delay > 0 && screen is not null)
        {
            var bounds = screen.PixelBounds;
            ShowCountdown(delay, screen, new Point(bounds.X + bounds.Width / 2.0, bounds.Y + bounds.Height / 2.0),
                () => _ = PerformCapture(mode, targetLanguage, delay, cancellation), () => DismissOverlays());
        }
        else
        {
            _ = PerformCapture(mode, targetLanguage, delay, cancellation);
        }

        _ = ResolveCapturedWindowAsync(_previousApp, cancellation);
    }

    private async Task ResolveCapturedWindowAsync(IntPtr window, CancellationTokenSource session)
    {
        if (window == IntPtr.Zero) return;
        try
        {
            var (title, appName) = await Task.Run(() =>
            {
                Native.GetWindowThreadProcessId(window, out uint pid);
                return (WindowList.Title(window), FilenameFormatter.AppNameForTemplate(WindowList.ProcessName((int)pid)));
            });
            if (!ReferenceEquals(_captureCancellation, session)) return;
            _capturedWindowTitle = title;
            _capturedAppName = appName;
            foreach (var controller in _overlayControllers)
            {
                controller.CapturedWindowTitle = title;
                controller.CapturedAppName = appName;
            }
        }
        catch (Exception ex) { Log.Error("Resolving foreground window failed", ex); }
    }

    private async Task PerformCapture(CaptureMode mode, string? targetLanguage, int delay, CancellationTokenSource session)
    {
        var token = session.Token;
        try
        {
            var context = new ScreenCaptureManager.ImmediateCaptureContext(_screens, Defaults.Bool("captureCursor"));
            var pointer = ScreenInfo.CursorGlobalPixel;
            var priority = context.Screens.FirstOrDefault(screen => screen.ContainsGlobalPixel(pointer)) ?? context.Screens.FirstOrDefault();
            var dispatcher = Dispatcher.CurrentDispatcher;
            var captureTask = Task.Run(() => ScreenCaptureManager.CaptureAllScreensImmediately(
                context, priorityScreen: priority, cancellationToken: token, onCapture: capture =>
                {
                    dispatcher.Invoke(() =>
                    {
                        if (!token.IsCancellationRequested && _scrollCaptureController is null)
                            InstallAndShowOverlay(capture, mode, targetLanguage, priority, delay > 0);
                    }, DispatcherPriority.Input);
                }), token);
            _ = ResolveWindowSnapshotAsync(session);
            var captures = await captureTask;

            if (token.IsCancellationRequested) return;
            if (captures.Count == 0)
            {
                DismissOverlays();
                ShowFailureToast(L("Capture failed"));
                return;
            }

            if (captures.All(capture => !capture.Screen.Equals(priority)) &&
                mode is CaptureMode.FullScreen or CaptureMode.RecordFullScreen &&
                _overlayControllers.FirstOrDefault() is { } fallback)
                ApplyFullScreenMode(fallback, mode, delay > 0);

            if (captures.Count != context.Screens.Count)
                ShowFailureToast(L("Capture failed"));
            _restoreLastAreaPending = false;
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        catch (Exception ex)
        {
            if (!ReferenceEquals(_captureCancellation, session)) return;
            DismissOverlays();
            Log.Error("Screen capture failed", ex);
            ShowFailureToast(L("Capture failed"));
        }
    }

    private async Task ResolveWindowSnapshotAsync(CancellationTokenSource session)
    {
        try
        {
            var windows = await Task.Run(() => WindowList.Snapshot());
            if (!ReferenceEquals(_captureCancellation, session)) return;
            _captureWindowSnapshot = windows;
            foreach (var controller in _overlayControllers)
            {
                if (controller.HasSelection) continue;
                controller.SetWindowSnapshot(windows);
                controller.RefreshSnapMode();
            }
        }
        catch (Exception ex) { Log.Error("Resolving window snap targets failed", ex); }
    }

    private void InstallAndShowOverlay(CapturedScreen capture, CaptureMode mode, string? targetLanguage, ScreenInfo? priority, bool autoStartRecord)
    {
        bool first = _overlayControllers.Count == 0;
        var controller = InstallOverlay(capture, mode, targetLanguage);
        controller.ShowOverlay();
        if (_selectionOwner is not null && !ReferenceEquals(controller, _selectionOwner))
            ApplyRemoteSelection(controller, _selectionGlobalRect);

        if (capture.Screen.Equals(priority)) ApplyFullScreenMode(controller, mode, autoStartRecord);
        if (!_overlayControllers.Contains(controller)) return;

        if (_restoreLastAreaPending && RestoreLastSelection()) _restoreLastAreaPending = false;
        RefocusOverlay();
        if (first)
        {
            double elapsed = Stopwatch.GetElapsedTime(_captureStartedAt).TotalMilliseconds;
            _ = Task.Run(() => Log.Info($"Capture to first overlay: {elapsed:F2} ms"));
        }
    }

    private OverlayWindowController InstallOverlay(CapturedScreen capture, CaptureMode mode, string? targetLanguage)
    {
        var controller = OverlayWindowController.PooledController(capture.Screen);
        controller.OverlayDelegate = this;
        controller.CapturedWindowTitle = _capturedWindowTitle;
        controller.CapturedAppName = _capturedAppName;
        controller.SetWindowSnapshot(_captureWindowSnapshot ?? []);
        switch (mode)
        {
            case CaptureMode.RecordArea:
            case CaptureMode.RecordGif: controller.SetAutoRecordMode(); break;
            case CaptureMode.Ocr: controller.SetAutoOCRMode(); break;
            case CaptureMode.Translate when _selectionOwner is null:
                controller.SetAutoTranslateOverlayMode(targetLanguage); break;
            case CaptureMode.Quick: controller.SetAutoQuickSaveMode(); break;
            case CaptureMode.Scroll: controller.SetAutoScrollCaptureMode(); break;
        }

        _overlayControllers.Add(controller);
        controller.SetScreenshot(capture.Image);
        return controller;
    }

    private static void ApplyFullScreenMode(OverlayWindowController controller, CaptureMode mode, bool autoStartRecord)
    {
        if (mode is not (CaptureMode.FullScreen or CaptureMode.RecordFullScreen)) return;
        controller.ApplyFullScreenSelection();
        if (mode != CaptureMode.RecordFullScreen) return;
        controller.EnterRecordingMode();
        if (autoStartRecord) controller.AutoStartRecording();
    }

    private void RefocusOverlay()
    {
        var pointer = ScreenInfo.CursorGlobalPixel;
        var target = _overlayControllers.FirstOrDefault(c => c.HasSelection)
            ?? _overlayControllers.FirstOrDefault(c => c.Screen.ContainsGlobalPixel(pointer))
            ?? _overlayControllers.FirstOrDefault();
        target?.MakeKey();
    }

    private void DismissOverlays(bool refocusPreviousApp = true)
    {
        CloseCountdown();
        var session = _captureCancellation;
        _captureCancellation = null;
        session?.Cancel();
        session?.Dispose();
        _restoreLastAreaPending = false;
        _captureWindowSnapshot = null;
        _selectionOwner = null;
        _selectionGlobalRect = Rect.Empty;
        foreach (var controller in _overlayControllers) controller.Dismiss();
        _overlayControllers.Clear();
        foreach (var thumbnail in _thumbnailControllers) thumbnail.ShowWindow();
        if (refocusPreviousApp) ReturnFocusIfNeeded();
        else RestoreBackgroundWindowsNow();
        RefreshCapturePathIfIdle();
    }

    public void SaveLastSelection(Rect globalRect, ScreenInfo screen)
    {
        if (!IsUsableSelection(globalRect)) return;
        var bounds = screen.PixelBounds;
        Defaults.Set("lastSelectionRect", new[] { globalRect.X, globalRect.Y, globalRect.Width, globalRect.Height });
        Defaults.Set("lastSelectionScreenFrame", new[] { bounds.X, bounds.Y, bounds.Width, bounds.Height });
    }

    private static bool IsUsableSelection(Rect rect) => !rect.IsEmpty && rect.Width > 1 && rect.Height > 1 &&
        double.IsFinite(rect.Left) && double.IsFinite(rect.Top) && double.IsFinite(rect.Right) && double.IsFinite(rect.Bottom);

    private static Rect ReadSelectionRect(string key)
    {
        if (Defaults.Decode<double[]>(key) is [var x, var y, var width, var height] &&
            width >= 0 && height >= 0 && double.IsFinite(x) && double.IsFinite(y) &&
            double.IsFinite(width) && double.IsFinite(height))
            return new Rect(x, y, width, height);

        var value = Defaults.String(key);
        if (string.IsNullOrWhiteSpace(value)) return Rect.Empty;
        try { return Rect.Parse(value); }
        catch (Exception ex) when (ex is FormatException or InvalidOperationException or ArgumentException)
        {
            return Rect.Empty;
        }
    }

    private bool RestoreLastSelection()
    {
        var rect = ReadSelectionRect("lastSelectionRect");
        var screenFrame = ReadSelectionRect("lastSelectionScreenFrame");
        if (!IsUsableSelection(rect)) return false;
        var controller = _overlayControllers.FirstOrDefault(c =>
        {
            var bounds = c.Screen.PixelBounds;
            return screenFrame == new Rect(bounds.X, bounds.Y, bounds.Width, bounds.Height);
        });
        if (controller is null) return false;

        controller.ApplySelection(controller.Screen.GlobalPixelToLocal(rect));
        OverlayDidChangeSelection(controller, rect);
        controller.MakeKey();
        return true;
    }

    private void ShowCountdown(int seconds, ScreenInfo screen, Point center,
        Action completed, Action cancelled, bool clickThrough = false)
    {
        var countdown = new CountdownView { Remaining = seconds };
        var window = new Window
        {
            Content = countdown,
            WindowStyle = WindowStyle.None,
            ResizeMode = ResizeMode.NoResize,
            AllowsTransparency = true,
            Background = Brushes.Transparent,
            ShowInTaskbar = false,
            Topmost = true,
            Width = 140,
            Height = 140,
        };
        _countdownWindow = window;
        window.MakeToolWindow();
        window.ExcludeFromCapture();
        if (clickThrough) window.SetClickThrough(true);
        int size = (int)Math.Round(140 * screen.Scale);
        window.SetPixelBounds(new Int32Rect((int)Math.Round(center.X - size / 2.0), (int)Math.Round(center.Y - size / 2.0), size, size));
        window.PreviewKeyDown += (_, args) =>
        {
            if (args.Key != Key.Escape) return;
            args.Handled = true;
            cancelled();
        };
        window.MakeKeyAndOrderFront();
        _countdownTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        _countdownTimer.Tick += (_, _) =>
        {
            if (--seconds > 0)
            {
                countdown.Remaining = seconds;
                countdown.InvalidateVisual();
                return;
            }
            CloseCountdown();
            completed();
        };
        _countdownTimer.Start();
    }

    private void CloseCountdown()
    {
        _countdownTimer?.Stop();
        _countdownTimer = null;
        _countdownWindow?.Close();
        _countdownWindow = null;
    }
}
