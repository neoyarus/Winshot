using Microsoft.Win32;
using System.Diagnostics;

namespace Winshot;

public sealed partial class AppController
{
    private readonly ApplicationTerminationCoordinator _terminationCoordinator = new();
    private SettingsWindowController? _settingsController;
    private IDisposable? _pinFromHistoryObserver;
    private bool _launched;
    private bool _readyForOpenRequests;
    private bool _quitRequested;
    private readonly List<string> _pendingOpenArguments = [];
    private long? _pendingCaptureEntryTime;

    private void OnDidFinishLaunching()
    {
        _launched = true;
        _trayIcon?.PromoteOnFirstLaunch();
        EffectsMigration.RunIfNeeded();
        MicrophoneDeviceSelection.RepairLegacyPreference();
        ImageSaveService.OnFailure = ShowFailureToast;
        MigrateFilenameTemplateIfNeeded();
        LaunchCleanup.RunAll();
        _ = ScreenshotHistory.Shared;
        CaptureSound.Shared.WarmUp();
        // Block hardware video encoders that crashed Winshot before (driver bugs); see HardwareEncoderPolicy.
        Task.Run(HardwareEncoderPolicy.ScanForEncoderCrashes);
        _pinFromHistoryObserver = AppNotifications.Observe("macshot.pinFromHistory", value =>
        {
            if (value is BitmapSource image) MainThread.Async(() => ShowPin(image));
        });
        Defaults.Changed += SettingsChanged;
        SyncLaunchAtLogin();
        ElevatedHelper.StartIfEnabled();
        VideoMemoryTrim.Busy = () => _captureCancellation is not null || IsRecordingActive || _recordingStartPending ||
                                     _scrollCaptureController is not null ||
                                     // The editor's Add Capture shows overlays of its own.
                                     Application.Current.Windows.OfType<OverlayWindow>().Any(overlay => overlay.IsVisible);
        VideoMemoryTrim.WatchWindows();
        PrewarmCapturePath();
        ScheduleOverlayWarmup();
        ScheduleInferenceDeviceChoice();
        ScheduleUpdateChecks();

        MainThread.Async(() =>
        {
            _readyForOpenRequests = true;
            var pending = _pendingOpenArguments.ToArray();
            _pendingOpenArguments.Clear();
            HandleExternalCommand(pending);
        });
    }

    private void OnWillTerminate()
    {
        if (!_launched) return;
        _launched = false;
        ClearScrollCapture()?.CancelSession();
        _captureCancellation?.Cancel();
        _captureCancellation?.Dispose();
        _captureCancellation = null;
        CloseCountdown();
        _updateTimer?.Stop();
        Defaults.Changed -= SettingsChanged;
        _pinFromHistoryObserver?.Dispose();
        ImageSaveService.OnFailure = null;
        OverlayWindowController.RebuildOverlayPool([]);
        ElevatedHelper.Stop();
        HotkeyManager.Shared.Unregister();
    }

    internal bool ApplicationShouldTerminate(Action? terminate = null)
    {
        if (_quitRequested) return false;
        _quitRequested = true;
        if (_recordingStartPending) CancelRecordingCountdown();
        if (_scrollCaptureController is not null) ClearScrollCapture()?.CancelSession();
        if (_captureCancellation is not null) DismissOverlays();
        var decision = _terminationCoordinator.Request(
            IsRecordingActive || MediaExportCoordinator.Shared.HasActiveJobs || ScreenshotHistory.Shared.HasPendingWrites,
            async () =>
            {
                if (_recordingEngine is not null)
                {
                    var waiter = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                    _recordingTerminationWaiter = waiter;
                    StopRecording();
                    await waiter.Task;
                }

                try { await ApplicationTerminationCoordinator.DrainPendingWork(); }
                catch (Exception ex)
                {
                    _quitRequested = false;
                    Log.Error("Draining pending work failed", ex);
                    throw;
                }
            },
            terminate ?? (() => Application.Current.Shutdown()));

        if (decision == ApplicationTerminationCoordinator.TerminateReply.TerminateNow) return true;
        return false;
    }

    internal void RequestQuit(Action? beforeShutdown = null)
    {
        void Terminate()
        {
            try
            {
                beforeShutdown?.Invoke();
                Application.Current.Shutdown();
            }
            catch (Exception ex)
            {
                _quitRequested = false;
                Log.Error("Relaunch failed", ex);
            }
        }

        if (ApplicationShouldTerminate(Terminate)) Terminate();
    }

    public void OpenSettings()
    {
        if (_settingsController is null)
        {
            _settingsController = new SettingsWindowController
            {
                OnHotkeyChanged = RegisterHotkey,
            };
        }
        _settingsController.ShowWindow();
    }

    public void ReapplySettingsAfterImport()
    {
        RegisterHotkey();
        SyncLaunchAtLogin();
        SetMenuBarIconVisible(!Defaults.Bool("hideMenuBarIcon"));
        RefreshStatusBarIcon();
        ScheduleUpdateChecks();
    }

    private void RegisterHotkey()
    {
        Action CaptureShortcut(Action action) => () =>
        {
            _pendingCaptureEntryTime = Stopwatch.GetTimestamp();
            action();
            _pendingCaptureEntryTime = null;
        };

        HotkeyManager.Shared.RegisterAll(
            CaptureShortcut(() => StartCapture(CaptureMode.Area)),
            CaptureShortcut(() => StartCapture(CaptureMode.FullScreen)),
            CaptureShortcut(() => ToggleRecording(CaptureMode.RecordArea)),
            CaptureShortcut(() => StartCapture(CaptureMode.RecordFullScreen)),
            ShowHistoryOverlay,
            CaptureShortcut(() => StartCapture(CaptureMode.Ocr)),
            CaptureShortcut(() => StartCapture(CaptureMode.Quick)),
            CaptureShortcut(() => StartCapture(CaptureMode.Scroll)),
            OpenImageFromClipboard,
            CaptureShortcut(() => StartCapture(CaptureMode.LastArea)),
            PinFromClipboard,
            ClearHistorySilently,
            CaptureShortcut(() => ToggleRecording(CaptureMode.RecordGif)));
    }

    private static string? MenuShortcut(string slot)
    {
        var item = new NativeMenuItem();
        if (Enum.TryParse<HotkeyManager.HotkeySlot>(slot, true, out var hotkeySlot))
            HotkeyManager.ApplyMenuShortcut(hotkeySlot, item);
        return item.Shortcut;
    }

    private void SettingsChanged(string key)
    {
        if (key is not ("launchAtLogin" or "SUEnableAutomaticChecks")) return;
        MainThread.Async(() =>
        {
            if (key == "launchAtLogin") SyncLaunchAtLogin();
            else ScheduleUpdateChecks();
        });
    }

    /// <summary>On unless the user turns it off (macshot defaults to off): Winshot's shortcuts, including PrtScn and
    /// Win+Shift+S, only work while it runs, so it starts with Windows to replace Snipping Tool from install on.</summary>
    internal const bool LaunchAtLoginByDefault = true;

    private static void SyncLaunchAtLogin()
    {
        try
        {
            const string path = @"Software\Microsoft\Windows\CurrentVersion\Run";
            using var run = Registry.CurrentUser.CreateSubKey(path);
            if (Defaults.Bool("launchAtLogin", LaunchAtLoginByDefault))
                run.SetValue(AppInfo.Name, $"\"{AppPaths.ExecutablePath}\"");
            else
                run.DeleteValue(AppInfo.Name, throwOnMissingValue: false);
        }
        catch (Exception ex) { Log.Error("Launch at login update failed", ex); }
    }

    private static void MigrateFilenameTemplateIfNeeded()
    {
        if (Defaults.Has(FilenameFormatter.UserDefaultsKey)) return;
        Defaults.Set(FilenameFormatter.UserDefaultsKey, Defaults.Bool("useWindowTitleInFilename")
            ? "Screenshot {date} at {time} — {window}"
            : FilenameFormatter.DefaultTemplate);
        Defaults.Remove("useWindowTitleInFilename");
    }

    private static void MenuWillOpen() => ScreenCaptureManager.Prewarm();
}
