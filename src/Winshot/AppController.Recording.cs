using Microsoft.Win32;
using System.Collections.Specialized;

namespace Winshot;

public sealed partial class AppController
{
    public const string EditablePointerDefaultsKey = "recordEditablePointer";
    public static bool RecordsEditablePointer => Defaults.Bool(EditablePointerDefaultsKey, true);
    public bool IsRecordingActive => _recordingEngine is not null;

    private sealed record RecordingOutput(bool IsGif, string? AppName, DateTimeOffset StartDate, double BackingScale);

    private RecordingEngine? _recordingEngine;
    private RecordingHUDPanel? _recordingHUDPanel;
    private SelectionBorderOverlay? _selectionBorderOverlay;
    private MouseHighlightOverlay? _mouseHighlightOverlay;
    private KeystrokeOverlay? _keystrokeOverlay;
    private WebcamOverlay? _webcamOverlay;
    private Rect _recordingScreenRect;
    private ScreenInfo? _recordingScreen;
    private bool _recordingStartPending;
    private bool _recordingStopRequested;
    private TaskCompletionSource? _recordingTerminationWaiter;
    private readonly Dictionary<Guid, AudioMergeController> _audioMergeControllers = [];

    private void ToggleRecording(CaptureMode mode)
    {
        if (IsRecordingActive) StopRecording();
        else StartCapture(mode);
    }

    /// <param name="rect">Selection in global physical pixels.</param>
    public void OverlayDidRequestStartRecording(OverlayWindowController controller, Rect rect, ScreenInfo screen)
    {
        if (IsRecordingActive || _recordingStartPending) return;
        var captureRect = Rect.Intersect(rect, PixelBounds(screen));
        if (!IsUsableSelection(captureRect)) return;
        SaveLastSelection(rect, screen);

        var fps = controller.SessionRecordingFPS;
        var onStop = controller.SessionRecordingOnStop;
        var delay = controller.SessionRecordingDelay ?? Defaults.Integer("captureDelaySeconds");
        var hideHUD = controller.SessionHideRecordingHUD ?? Defaults.Bool("hideRecordingHUD");
        var output = new RecordingOutput(_nextRecordingIsGif, controller.ResolvedAppName(), DateTimeOffset.Now, screen.Scale);
        var webcam = controller.DetachWebcamPreview();
        var previous = _previousApp;
        _recordingStartPending = true;
        _nextRecordingIsGif = false;
        DismissOverlays();

        MainThread.Async(() =>
        {
            if (!_recordingStartPending)
            {
                CloseWebcam(webcam);
                return;
            }

            if (delay <= 0)
            {
                BeginRecording(captureRect, screen, fps, onStop, webcam, hideHUD, output);
                return;
            }

            CloseWebcam(webcam);
            ShowSelectionBorder(captureRect, screen);
            _previousApp = previous;
            ShowCountdown(delay, screen, new Point(captureRect.MidX, captureRect.MidY),
                () =>
                {
                    ReturnFocusIfNeeded();
                    MainThread.Async(() =>
                    {
                        if (_recordingStartPending)
                            BeginRecording(captureRect, screen, fps, onStop, null, hideHUD, output);
                    });
                },
                CancelRecordingCountdown, clickThrough: true);
        });
    }

    private void ShowSelectionBorder(Rect rect, ScreenInfo screen)
    {
        _selectionBorderOverlay?.Close();
        _selectionBorderOverlay = new SelectionBorderOverlay(screen);
        _selectionBorderOverlay.SetSelectionRect(rect);
        _selectionBorderOverlay.OrderFrontRegardless();
    }

    private void CancelRecordingCountdown()
    {
        _recordingStartPending = false;
        CloseCountdown();
        _selectionBorderOverlay?.Close();
        _selectionBorderOverlay = null;
        ReturnFocusIfNeeded();
        RefreshCapturePathIfIdle();
    }

    private void BeginRecording(Rect rect, ScreenInfo screen, int? fps, string? onStopOverride,
        WebcamOverlay? existingWebcam, bool hideHUD, RecordingOutput output)
    {
        _recordingStartPending = false;
        _recordingStopRequested = false;
        _recordingScreenRect = rect;
        _recordingScreen = screen;
        var engine = _recordingEngine = new RecordingEngine();
        bool mergeAudio = Defaults.Bool("recordSystemAudio") && Defaults.Bool("recordMicAudio");
        string onStop = onStopOverride ?? Defaults.String("recordingOnStop") ?? "editor";

        engine.OnProgress = seconds => OnMain(() =>
        {
            if (ReferenceEquals(_recordingEngine, engine)) UpdateRecordingHUD(seconds);
        });
        engine.OnCompletion = (url, error) => OnMain(() => RecordingCompleted(engine, url, error, mergeAudio, onStop, output));
        engine.OnPauseChanged = paused => OnMain(() =>
        {
            if (ReferenceEquals(_recordingEngine, engine)) _recordingHUDPanel?.SetPaused(paused);
        });

        try
        {
            ShowSelectionBorder(rect, screen);

            if (!hideHUD)
            {
                var hud = _recordingHUDPanel = new RecordingHUDPanel
                {
                    OnStopRecording = StopRecording,
                    OnPauseRecording = engine.PauseRecording,
                    OnResumeRecording = engine.ResumeRecording,
                };
                UpdateRecordingHUD(0);
                hud.OrderFrontRegardless();
            }

            if (Defaults.Bool("recordMouseHighlight"))
            {
                _mouseHighlightOverlay = new MouseHighlightOverlay(screen);
                _mouseHighlightOverlay.OrderFrontRegardless();
                _mouseHighlightOverlay.StartMonitoring();
            }

            if (Defaults.Bool("recordKeystroke"))
            {
                _keystrokeOverlay = new KeystrokeOverlay(screen);
                _keystrokeOverlay.SetRecordingRect(rect);
                _keystrokeOverlay.OrderFrontRegardless();
                _keystrokeOverlay.StartMonitoring();
            }

            if (Defaults.Bool("recordWebcam"))
            {
                _webcamOverlay = existingWebcam ?? new WebcamOverlay(screen);
                if (existingWebcam is null)
                {
                    if (!Enum.TryParse<WebcamShape>(Defaults.String("webcamShape"), ignoreCase: true, out var shape))
                        shape = WebcamShape.Circle;
                    _webcamOverlay.Configure(WebcamPlacement.SavedPosition, WebcamSizeExtensions.SavedPoints, shape, rect, WebcamPlacement.SavedFreeCenter);
                    _webcamOverlay.OnPreviewFailure = error => ShowFailureToast(error.Message);
                    _webcamOverlay.StartPreview(Defaults.String("selectedCameraDeviceUID"));
                }
                _webcamOverlay.SetDraggable(true);
                _webcamOverlay.OrderFrontRegardless();
            }
            else CloseWebcam(existingWebcam);

            EnterRecordingMenuBarMode();
            var exclusions = new List<IntPtr> { _selectionBorderOverlay!.Handle };
            if (_recordingHUDPanel is { } recordingHUD) exclusions.Add(recordingHUD.Handle);
            bool editable = onStop == "editor" && RecordsEditablePointer;
            IntPtr? cameraWindowID = null;
            if (editable)
            {
                if (_mouseHighlightOverlay is { } mouse) exclusions.Add(mouse.Handle);
                if (_keystrokeOverlay is { } keys) exclusions.Add(keys.Handle);
                if (_webcamOverlay is { } webcam)
                {
                    var recorder = new VideoCameraRecorder();
                    if (webcam.StartFrameTap((sample, time) => recorder.Append(sample, time)))
                    {
                        engine.CameraRecorder = recorder;
                        var frame = webcam.PixelBounds;
                        recorder.RecordPlacement(new Rect(frame.X, frame.Y, frame.Width, frame.Height), rect);
                        webcam.OnFrameChanged = frame => recorder.RecordPlacement(frame, rect);
                        engine.OnCameraFinished = () => OnMain(() =>
                        {
                            webcam.OnFrameChanged = null;
                            webcam.StopFrameTap();
                        });
                        cameraWindowID = webcam.Handle;
                        exclusions.Add(webcam.Handle);
                    }
                }

                engine.OnTelemetryStarted = telemetry => OnMain(() =>
                {
                    if (ReferenceEquals(_recordingEngine, engine) && _keystrokeOverlay is { } keyOverlay)
                        keyOverlay.OnKey = (code, modifiers, text) => telemetry.RecordKey(true, code, modifiers, text);
                });
            }

            engine.StartRecording(rect, screen, fps, exclusions, editable, cameraWindowID, output.AppName);
        }
        catch (Exception ex)
        {
            if (existingWebcam is not null && !ReferenceEquals(existingWebcam, _webcamOverlay)) CloseWebcam(existingWebcam);
            RecordingCompleted(engine, null, ex, mergeAudio, onStop, output);
        }
    }

    private void RecordingCompleted(RecordingEngine engine, string? path, Exception? error,
        bool mergeAudio, string onStop, RecordingOutput output)
    {
        if (!ReferenceEquals(_recordingEngine, engine)) return;
        StopRecordingUI();
        if (_recordingTerminationWaiter is { } waiter)
        {
            _recordingTerminationWaiter = null;
            waiter.TrySetResult();
        }
        if (error is not null) ShowFailureToast(LF("Recording failed: %@", error.Message));
        if (_quitRequested || path is null) return;

        void Deliver(string finalPath)
        {
            if (output.IsGif && onStop != "editor" &&
                !Path.GetExtension(finalPath).Equals(".gif", StringComparison.OrdinalIgnoreCase))
                ConvertRecordingToGIF(finalPath, output.BackingScale, gif => DeliverFinishedRecording(gif, onStop, output));
            else DeliverFinishedRecording(finalPath, onStop, output);
        }

        if (mergeAudio)
        {
            var merger = new AudioMergeController();
            var mergeId = Guid.NewGuid();
            _audioMergeControllers.Add(mergeId, merger);
            merger.Show(path, finalPath => OnMain(() =>
            {
                _audioMergeControllers.Remove(mergeId);
                if (!_quitRequested) Deliver(finalPath);
            }));
        }
        else Deliver(path);
    }

    public void OverlayDidRequestStopRecording(OverlayWindowController controller)
    {
        if (IsRecordingActive) StopRecording();
        else DismissOverlays();
    }

    private void StopRecordingFromStatusItem() => StopRecording();

    private void StopRecording()
    {
        if (_recordingEngine is not { } engine || _recordingStopRequested) return;
        _recordingStopRequested = true;
        try { engine.StopRecording(); }
        catch (Exception ex)
        {
            StopRecordingUI();
            _recordingTerminationWaiter?.TrySetResult();
            _recordingTerminationWaiter = null;
            ShowFailureToast(LF("Recording failed: %@", ex.Message));
        }
    }

    private void UpdateRecordingHUD(int seconds)
    {
        if (_recordingHUDPanel is not { } hud) return;
        hud.Update(seconds);
        if (!hud.UserHasDragged && _recordingScreen is { } screen)
            hud.PositionOnScreen(_recordingScreenRect, screen);
    }

    private void EnterRecordingMenuBarMode()
    {
        if (_trayIcon is null) return;
        _trayIcon.SetImage(RenderTrayGlyph("stop.circle.fill"));
        _trayIcon.Tooltip = L("Stop Recording");
        _trayIcon.IsVisible = true;
    }

    private void StopRecordingUI()
    {
        _recordingHUDPanel?.Close();
        _recordingHUDPanel = null;
        _selectionBorderOverlay?.Close();
        _selectionBorderOverlay = null;
        _mouseHighlightOverlay?.StopMonitoring();
        _mouseHighlightOverlay?.Close();
        _mouseHighlightOverlay = null;
        _keystrokeOverlay?.StopMonitoring();
        _keystrokeOverlay?.Close();
        _keystrokeOverlay = null;
        CloseWebcam(_webcamOverlay);
        _webcamOverlay = null;
        _recordingEngine = null;
        _recordingScreen = null;
        _recordingScreenRect = Rect.Empty;
        ApplyNormalStatusBarIcon();
        SetMenuBarIconVisible(!Defaults.Bool("hideMenuBarIcon"));
        RefreshCapturePathIfIdle();
    }

    private static void CloseWebcam(WebcamOverlay? webcam)
    {
        if (webcam is null) return;
        webcam.OnFrameChanged = null;
        webcam.OnPreviewFailure = null;
        webcam.StopFrameTap();
        webcam.StopPreview();
        webcam.Close();
    }

    private void DeliverFinishedRecording(string path, string onStop, RecordingOutput output)
    {
        switch (onStop)
        {
            case "finder": SaveFinishedRecording(path, output, reveal: true); break;
            case "clipboard": CopyRecordingToClipboard(path); break;
            case "save": SaveFinishedRecording(path, output, reveal: false); break;
            default: VideoEditorWindowController.Open(path, deleteOnClose: false, exportFormat: output.IsGif ? VideoExportSettings.Format.Gif : null); break;
        }
    }

    private void ConvertRecordingToGIF(string source, double backingScale, Action<string> completion)
    {
        var name = Path.GetFileNameWithoutExtension(source) + ".gif";
        var destination = TmpScratchDirectory.MakeURL(name);
        int savedFps = Defaults.Integer(VideoExportSettings.GifFPSKey);
        int fps = savedFps is >= 5 and <= 30 ? savedFps : 15;
        var job = MediaExportCoordinator.Shared.Start(name, L("Exporting..."),
            (cancellation, progress) => ExportRecordingGif(source, destination, fps,
                1 / Math.Max(1, backingScale), cancellation, progress),
            error =>
            {
                if (error is OperationCanceledException) return;
                if (error is null) completion(destination);
                else
                {
                    ShowFailureToast($"{L("Export failed")}: {error.Message}");
                    completion(source);
                }
            });
        MediaExportProgressController.Show(job);
    }

    private static async Task ExportRecordingGif(string source, string destination, int fps, double scale,
        MediaExportCancellation cancellation, Action<double> progress)
    {
        using var stopExport = new CancellationTokenSource();
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(50) };
        timer.Tick += (_, _) =>
        {
            if (cancellation.IsCancelled) stopExport.Cancel();
        };
        timer.Start();
        try
        {
            await Task.Run(async () =>
            {
                cancellation.Check();
                using var save = new AtomicMediaSave(destination);
                await RecordingGIFConverter.Convert(source, save.StagingURL, fps, scale, stopExport.Token, progress);
                save.Commit(beforePublish: cancellation.BeginPublication);
            });
        }
        finally { timer.Stop(); }
    }

    private void SaveFinishedRecording(string source, RecordingOutput output, bool reveal)
    {
        var directory = SaveDirectoryAccess.ResolveRecordingDirectoryIfAccessible() ?? SaveDirectoryAccess.ResolveIfAccessible();
        if (directory is null)
        {
            PromptToSaveRecording(source, reveal);
            return;
        }

        var relative = FilenameFormatter.FormatRelativePath(
            Defaults.String(FilenameFormatter.RecordingUserDefaultsKey) ?? FilenameFormatter.DefaultRecordingTemplate,
            noAppTemplate: Defaults.String(FilenameFormatter.RecordingNoAppUserDefaultsKey),
            appName: output.AppName, date: output.StartDate, fallback: FilenameFormatter.DefaultRecordingTemplate);
        var extension = Path.GetExtension(source);
        var destination = Path.Combine(directory, Path.Combine(relative.ToArray()) + (extension.Length > 0 ? extension : ".mp4"));

        SaveRecordingCopy(source, destination, avoidCollisions: true, reveal, directory, onFailure: error =>
        {
            if (reveal && !_quitRequested) PromptToSaveRecording(source, reveal: true);
            else ShowFailureToast($"{L("Save failed")}: {error.Message}");
        });
    }

    private void PromptToSaveRecording(string source, bool reveal)
    {
        var panel = new SaveFileDialog
        {
            Title = L("Save Recording"),
            FileName = Path.GetFileName(source),
            DefaultExt = Path.GetExtension(source),
        };
        if (panel.ShowDialog() != true) return;
        SaveRecordingCopy(source, panel.FileName, avoidCollisions: false, reveal, null,
            error => ShowFailureToast($"{L("Save failed")}: {error.Message}"));
    }

    private void SaveRecordingCopy(string source, string destination, bool avoidCollisions,
        bool reveal, string? folderRoot, Action<Exception> onFailure)
    {
        var published = destination;
        var job = MediaExportCoordinator.Shared.Start(Path.GetFileName(destination), L("Saving..."),
            (cancellation, progress) => Task.Run(() =>
            {
                cancellation.Check();
                ImageSaveService.CreateSubfolders(destination, folderRoot);
                if (avoidCollisions)
                {
                    for (int i = 2; i <= 1000 && File.Exists(published); i++)
                        published = Path.Combine(Path.GetDirectoryName(destination)!,
                            $"{Path.GetFileNameWithoutExtension(destination)} ({i}){Path.GetExtension(destination)}");
                }

                using var save = new AtomicMediaSave(published);
                save.CopySource(source, checkCancellation: cancellation.Check, progress: progress);
                save.Commit(overwritingExisting: !avoidCollisions, beforePublish: cancellation.BeginPublication);
            }),
            error =>
            {
                if (error is OperationCanceledException) return;
                if (error is not null) onFailure(error);
                else if (reveal) Shell.RevealInExplorer(published);
                else CopyRecordingToClipboard(published);
            });
        MediaExportProgressController.Show(job);
    }

    private async void CopyRecordingToClipboard(string path)
    {
        try
        {
            var gif = await Task.Run(() => Path.GetExtension(path).Equals(".gif", StringComparison.OrdinalIgnoreCase)
                && new FileInfo(path).Length <= 32_000_000 ? File.ReadAllBytes(path) : null);
            var files = new StringCollection { path };
            var data = new DataObject();
            data.SetFileDropList(files);
            if (gif is not null) data.SetData("GIF", new MemoryStream(gif));
            await ImageEncoder.SetClipboard(data);
            PlayCopySound();
        }
        catch (Exception ex) { ShowFailureToast(ex.Message); }
    }

    private static void OnMain(Action action)
    {
        if (MainThread.IsMain) action();
        else MainThread.Async(action);
    }
}
